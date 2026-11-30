use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use openidea_plugin::{Error, FileKind, HttpRequest, Task, host};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::settings::Settings;
use crate::types::{
    AnimeRepresentation, AudibleRepresentation, CharacterRepresentation, CustomAssetEntry,
    MemeAssetCategory, ResolvedVisualAsset, Rng, VisualAssetRepresentation,
    gender_ordinal_to_name, now_secs,
};

const API_BASE: &str = "https://amii.api.unthrottled.io/public/assets";
const CDN_BASE: &str = "https://amii.assets.unthrottled.io";
const ONE_DAY_SECS: u64 = 24 * 60 * 60;
const MAX_FETCH_TIMEOUT_MS: u32 = 12_000;
const MAX_AUDIO_TIMEOUT_MS: u32 = 8_000;
pub const MAX_CUSTOM_ASSET_BYTES: usize = 5_200_000;
pub const MAX_PAYLOAD_BUDGET_BYTES: usize = 7_200_000;

const IMAGE_EXTENSIONS: [&str; 5] = [".gif", ".webp", ".png", ".jpg", ".jpeg"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStats {
    pub visuals: usize,
    pub audibles: usize,
    pub custom: usize,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogSyncResult {
    pub stats: CatalogStats,
    pub online_ok: bool,
    pub cancelled: bool,
}

#[derive(Default)]
pub struct AssetService {
    plugin_dir: Option<String>,
    visuals: Vec<VisualAssetRepresentation>,
    audibles: HashMap<String, AudibleRepresentation>,
    characters: HashMap<String, CharacterRepresentation>,
    anime: HashMap<String, AnimeRepresentation>,
    custom_imported: Vec<CustomAssetEntry>,
    custom_folder_assets: Vec<ResolvedVisualAsset>,
    catalog_loaded: bool,
    catalog_is_fresh: bool,
}

impl AssetService {
    /// Loads cached catalog metadata and custom assets strictly from local disk (no network calls).
    pub fn ensure_loaded_from_cache(&mut self) {
        if self.plugin_dir.is_none() {
            self.plugin_dir = host::fs::plugin_dir().ok();
        }
        if !self.catalog_loaded {
            let (visuals, visuals_fresh): (Vec<VisualAssetRepresentation>, bool) =
                self.read_cached_only("catalog_visuals.json", fallback_visuals);
            let (audibles, _): (Vec<AudibleRepresentation>, bool) =
                self.read_cached_only("catalog_audible.json", Vec::new);
            let (characters, _): (Vec<CharacterRepresentation>, bool) =
                self.read_cached_only("catalog_characters.json", Vec::new);
            let (anime, _): (Vec<AnimeRepresentation>, bool) =
                self.read_cached_only("catalog_anime.json", Vec::new);

            self.apply_catalog(visuals, audibles, characters, anime);
            self.catalog_is_fresh = visuals_fresh;
            self.rescan_custom_assets();
            self.catalog_loaded = true;
        }
    }

    pub fn is_catalog_fresh(&self) -> bool {
        self.catalog_is_fresh
    }

    pub fn plugin_dir(&self) -> Option<&str> {
        self.plugin_dir.as_deref()
    }

    pub fn stats(&self) -> CatalogStats {
        CatalogStats {
            visuals: self.visuals.len(),
            audibles: self.audibles.len(),
            custom: self.custom_imported.len() + self.custom_folder_assets.len(),
        }
    }

    pub fn custom_entries(&self) -> &[CustomAssetEntry] {
        &self.custom_imported
    }

    /// Synchronizes the remote catalog under a 60s background task budget when `force` is true
    /// or the local catalog cache is missing/stale.
    #[allow(dead_code)]
    pub fn sync_catalog_with_task(&mut self, force: bool) -> CatalogStats {
        self.sync_catalog_with_task_result(force).stats
    }

    pub fn sync_catalog_with_task_result(&mut self, force: bool) -> CatalogSyncResult {
        self.ensure_loaded_from_cache();
        if !force && self.catalog_is_fresh {
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: true,
                cancelled: false,
            };
        }

        let task = host::begin_task("AMII: Synchronizing asset catalog", true);

        if task.is_cancelled() {
            drop(task);
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: false,
                cancelled: true,
            };
        }
        task.report(0, Some(4), Some("Fetching visual memes..."));
        let (visuals, visuals_ok): (Vec<VisualAssetRepresentation>, bool) =
            self.fetch_and_cache("visuals", "catalog_visuals.json", fallback_visuals);
        if !visuals_ok {
            task.report(4, Some(4), Some("Catalog sync offline"));
            drop(task);
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: false,
                cancelled: false,
            };
        }

        if task.is_cancelled() {
            drop(task);
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: false,
                cancelled: true,
            };
        }
        task.report(1, Some(4), Some("Fetching audio clips..."));
        let (audibles, audibles_ok): (Vec<AudibleRepresentation>, bool) =
            self.fetch_and_cache("audible", "catalog_audible.json", Vec::new);

        if task.is_cancelled() {
            drop(task);
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: false,
                cancelled: true,
            };
        }
        task.report(2, Some(4), Some("Fetching character metadata..."));
        let (characters, chars_ok): (Vec<CharacterRepresentation>, bool) =
            self.fetch_and_cache("characters", "catalog_characters.json", Vec::new);

        if task.is_cancelled() {
            drop(task);
            return CatalogSyncResult {
                stats: self.stats(),
                online_ok: false,
                cancelled: true,
            };
        }
        task.report(3, Some(4), Some("Fetching anime metadata..."));
        let (anime, anime_ok): (Vec<AnimeRepresentation>, bool) =
            self.fetch_and_cache("anime", "catalog_anime.json", Vec::new);

        self.apply_catalog(visuals, audibles, characters, anime);
        self.rescan_custom_assets();
        self.catalog_loaded = true;
        if visuals_ok {
            self.catalog_is_fresh = true;
        }
        task.report(4, Some(4), Some("Catalog updated"));
        drop(task);

        CatalogSyncResult {
            stats: self.stats(),
            online_ok: visuals_ok && audibles_ok && chars_ok && anime_ok,
            cancelled: false,
        }
    }

    fn apply_catalog(
        &mut self,
        visuals: Vec<VisualAssetRepresentation>,
        audibles: Vec<AudibleRepresentation>,
        characters: Vec<CharacterRepresentation>,
        anime: Vec<AnimeRepresentation>,
    ) {
        self.visuals = visuals.into_iter().filter(|v| !v.del).collect();
        self.audibles = audibles
            .into_iter()
            .filter(|a| !a.del)
            .map(|a| (a.id.clone(), a))
            .collect();
        self.characters = characters
            .into_iter()
            .filter(|c| !c.del)
            .map(|c| (c.id.clone(), c))
            .collect();
        self.anime = anime
            .into_iter()
            .filter(|a| !a.del)
            .map(|a| (a.id.clone(), a))
            .collect();
    }

    fn read_cached_only<T: DeserializeOwned>(
        &self,
        cache_name: &str,
        fallback: fn() -> T,
    ) -> (T, bool) {
        let Some(dir) = self.plugin_dir.as_deref() else {
            return (fallback(), false);
        };
        let path = join_path(dir, cache_name);
        if let Ok(raw) = host::fs::read_file(&path) {
            if let Ok(parsed) = serde_json::from_str::<T>(&raw) {
                let is_fresh = host::fs::stat(&path)
                    .ok()
                    .and_then(|s| s.modified)
                    .is_some_and(|m| now_secs().saturating_sub(m) < ONE_DAY_SECS);
                return (parsed, is_fresh);
            }
        }
        (fallback(), false)
    }

    fn fetch_and_cache<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        cache_name: &str,
        fallback: fn() -> T,
    ) -> (T, bool) {
        let cache_path = self.plugin_dir.as_deref().map(|d| join_path(d, cache_name));
        let url = format!("{API_BASE}/{endpoint}");
        let mut req = HttpRequest::get(&url);
        req.timeout_ms = Some(MAX_FETCH_TIMEOUT_MS);

        if let Ok(resp) = host::fetch(&req) {
            if (200..300).contains(&resp.status) {
                if let Ok(text) = String::from_utf8(resp.body) {
                    if let Ok(parsed) = serde_json::from_str::<T>(&text) {
                        if let Some(ref path) = cache_path {
                            let _ = host::fs::write_file(path, &text);
                        }
                        return (parsed, true);
                    }
                }
            }
        }

        let (cached, _) = self.read_cached_only(cache_name, fallback);
        (cached, false)
    }

    pub fn rescan_custom_assets(&mut self) -> usize {
        self.custom_imported.clear();
        self.custom_folder_assets.clear();

        let Some(dir) = self.plugin_dir.clone() else {
            return 0;
        };

        let index_path = join_path(&dir, "custom_index.json");
        if let Ok(raw) = host::fs::read_file(&index_path) {
            if let Ok(entries) = serde_json::from_str::<Vec<CustomAssetEntry>>(&raw) {
                self.custom_imported = entries;
            }
        }

        let custom_dir = join_path(&dir, "custom");
        let mut found = Vec::new();
        self.walk_custom_dir(&custom_dir, &[], false, 0, &mut found);
        self.custom_folder_assets = found;

        self.custom_imported.len() + self.custom_folder_assets.len()
    }

    fn walk_custom_dir(
        &self,
        dir: &str,
        inherited: &[MemeAssetCategory],
        is_suggestive: bool,
        depth: usize,
        out: &mut Vec<ResolvedVisualAsset>,
    ) {
        if depth > 6 {
            return;
        }
        let Ok(entries) = host::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let full_path = join_path(dir, &entry.name);
            match entry.kind {
                FileKind::Directory => {
                    let lower = entry.name.to_ascii_lowercase();
                    let next_suggestive =
                        is_suggestive || lower == "suggestive" || lower == "lewd";
                    let mut next_cats = inherited.to_vec();
                    if let Some(cat) = MemeAssetCategory::from_folder_name(&entry.name) {
                        if !next_cats.contains(&cat) {
                            next_cats.push(cat);
                        }
                    }
                    self.walk_custom_dir(&full_path, &next_cats, next_suggestive, depth + 1, out);
                }
                FileKind::File => {
                    let Some(ext) = extension_of(&entry.name) else {
                        continue;
                    };
                    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                        continue;
                    }
                    let categories = if inherited.is_empty() {
                        vec![
                            MemeAssetCategory::Motivation,
                            MemeAssetCategory::Celebration,
                            MemeAssetCategory::Happy,
                        ]
                    } else {
                        inherited.to_vec()
                    };
                    let alt = stem_of(&entry.name).replace(['_', '-'], " ");
                    let id = format!("custom-dir-{}", short_hash(full_path.as_bytes()));
                    out.push(ResolvedVisualAsset {
                        id,
                        source_path: full_path,
                        alt,
                        categories,
                        character_names: vec!["Custom Asset".into()],
                        anime_names: Vec::new(),
                        audio_id: None,
                        is_custom: true,
                        is_suggestive,
                    });
                }
                _ => {}
            }
        }
    }

    pub fn import_custom_asset(
        &mut self,
        file_name: &str,
        bytes: &[u8],
        categories: Vec<u8>,
        is_suggestive: bool,
    ) -> Result<CustomAssetEntry, Error> {
        if bytes.is_empty() {
            return Err(Error::Invalid("custom asset file is empty".into()));
        }
        if bytes.len() > MAX_CUSTOM_ASSET_BYTES {
            return Err(Error::Invalid(format!(
                "custom asset exceeds maximum size of {MAX_CUSTOM_ASSET_BYTES} bytes (got {} bytes)",
                bytes.len()
            )));
        }
        let dir = self
            .plugin_dir
            .as_deref()
            .ok_or_else(|| Error::Failed("plugin directory unavailable".into()))?;
        let ext = extension_of(file_name).unwrap_or_else(|| ".gif".into());
        if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            return Err(Error::Invalid(format!("unsupported image extension: {ext}")));
        }

        let id = format!("custom-{}", short_hash(bytes));
        let stored_name = format!("{id}{ext}");
        let stored_path = join_path(dir, &stored_name);
        host::fs::write_bytes(&stored_path, bytes)?;

        let alt = stem_of(file_name).replace(['_', '-'], " ");
        let cats = if categories.is_empty() {
            vec![
                MemeAssetCategory::Motivation.as_u8(),
                MemeAssetCategory::Celebration.as_u8(),
                MemeAssetCategory::Happy.as_u8(),
            ]
        } else {
            categories
        };

        let entry = CustomAssetEntry {
            id: id.clone(),
            file_name: stored_name,
            alt,
            categories: cats,
            is_suggestive,
        };

        self.custom_imported.retain(|e| e.id != id);
        self.custom_imported.push(entry.clone());
        self.save_custom_index()?;
        Ok(entry)
    }

    pub fn delete_custom_asset(&mut self, id: &str) -> Result<bool, Error> {
        let removed_files: Vec<String> = self
            .custom_imported
            .iter()
            .filter(|e| e.id == id)
            .map(|e| e.file_name.clone())
            .collect();
        if removed_files.is_empty() {
            return Ok(false);
        }
        self.custom_imported.retain(|e| e.id != id);
        if let Some(dir) = self.plugin_dir.as_deref() {
            for file_name in removed_files {
                let path = join_path(dir, &file_name);
                let _ = host::fs::write_bytes(&path, &[]);
            }
        }
        self.save_custom_index()?;
        Ok(true)
    }

    fn save_custom_index(&self) -> Result<(), Error> {
        let Some(dir) = self.plugin_dir.as_deref() else {
            return Ok(());
        };
        let index_path = join_path(dir, "custom_index.json");
        let json = serde_json::to_string(&self.custom_imported)
            .map_err(|e| Error::Failed(format!("serialize custom index: {e}")))?;
        host::fs::write_file(&index_path, &json)
    }

    pub fn pick_candidate_pool(
        &self,
        categories: Option<&[MemeAssetCategory]>,
        settings: &Settings,
    ) -> Vec<ResolvedVisualAsset> {
        let mut pool = Vec::new();

        for entry in &self.custom_imported {
            if entry.is_suggestive && !settings.allow_suggestive {
                continue;
            }
            let cats: Vec<MemeAssetCategory> = entry
                .categories
                .iter()
                .filter_map(|&c| MemeAssetCategory::from_u8(c))
                .collect();
            if let Some(wanted) = categories {
                if !wanted.is_empty() && !wanted.iter().any(|c| cats.contains(c)) {
                    continue;
                }
            }
            if let Some(ref dir) = self.plugin_dir {
                pool.push(ResolvedVisualAsset {
                    id: entry.id.clone(),
                    source_path: join_path(dir, &entry.file_name),
                    alt: entry.alt.clone(),
                    categories: cats,
                    character_names: vec!["Custom Asset".into()],
                    anime_names: Vec::new(),
                    audio_id: None,
                    is_custom: true,
                    is_suggestive: entry.is_suggestive,
                });
            }
        }

        for asset in &self.custom_folder_assets {
            if asset.is_suggestive && !settings.allow_suggestive {
                continue;
            }
            if let Some(wanted) = categories {
                if !wanted.is_empty() && !wanted.iter().any(|c| asset.categories.contains(c)) {
                    continue;
                }
            }
            pool.push(asset.clone());
        }

        if !settings.only_custom_assets {
            let blacklisted: Vec<String> = settings
                .blacklisted_characters
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            let preferred_genders: HashSet<String> = settings
                .preferred_genders
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| matches!(s.as_str(), "female" | "male" | "other"))
                .collect();

            for rep in &self.visuals {
                if rep.lewd && !settings.allow_suggestive {
                    continue;
                }
                let cats: Vec<MemeAssetCategory> = rep
                    .cat
                    .iter()
                    .filter_map(|&c| MemeAssetCategory::from_u8(c))
                    .collect();
                if let Some(wanted) = categories {
                    if !wanted.is_empty() && !wanted.iter().any(|c| cats.contains(c)) {
                        continue;
                    }
                }

                let chars: Vec<&CharacterRepresentation> = rep
                    .chars
                    .iter()
                    .filter_map(|cid| self.characters.get(cid))
                    .collect();

                if !chars.is_empty()
                    && !preferred_genders.is_empty()
                    && preferred_genders.len() < 3
                {
                    let matches_gender = chars
                        .iter()
                        .any(|c| preferred_genders.contains(gender_ordinal_to_name(c.gender)));
                    if !matches_gender {
                        continue;
                    }
                }

                if !blacklisted.is_empty()
                    && chars.iter().any(|c| {
                        let lower = c.name.to_ascii_lowercase();
                        blacklisted.iter().any(|b| lower.contains(b))
                    })
                {
                    continue;
                }

                let mut anime_names = Vec::new();
                for c in &chars {
                    if let Some(a) = self.anime.get(&c.anime_id) {
                        if !anime_names.contains(&a.name) {
                            anime_names.push(a.name.clone());
                        }
                    }
                }
                let char_names: Vec<String> = chars.iter().map(|c| c.name.clone()).collect();
                let alt = if !rep.alt.trim().is_empty() {
                    rep.alt.clone()
                } else if !char_names.is_empty() {
                    char_names.join(", ")
                } else {
                    "Anime Meme".into()
                };

                pool.push(ResolvedVisualAsset {
                    id: rep.id.clone(),
                    source_path: rep.path.trim_start_matches('/').to_owned(),
                    alt,
                    categories: cats,
                    character_names: char_names,
                    anime_names,
                    audio_id: rep.aud.clone(),
                    is_custom: false,
                    is_suggestive: rep.lewd,
                });
            }
        }

        pool
    }

    pub fn pick_random_asset(
        &self,
        categories: Option<&[MemeAssetCategory]>,
        settings: &Settings,
        recent_ids: &[String],
        excluded_ids: &HashSet<String>,
        rng: &mut Rng,
    ) -> Option<ResolvedVisualAsset> {
        let mut pool = self.pick_candidate_pool(categories, settings);
        if !excluded_ids.is_empty() {
            pool.retain(|a| !excluded_ids.contains(&a.id));
        }
        if pool.is_empty() {
            return None;
        }

        let preferred: Vec<String> = settings
            .preferred_characters
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let candidates = if !preferred.is_empty() {
            let matches: Vec<ResolvedVisualAsset> = pool
                .iter()
                .filter(|asset| {
                    asset.character_names.iter().any(|name| {
                        let lower = name.to_ascii_lowercase();
                        preferred.iter().any(|p| lower.contains(p))
                    })
                })
                .cloned()
                .collect();
            if matches.is_empty() { pool } else { matches }
        } else {
            pool
        };

        let non_recent: Vec<ResolvedVisualAsset> = candidates
            .iter()
            .filter(|c| !recent_ids.contains(&c.id))
            .cloned()
            .collect();
        let final_pool = if non_recent.is_empty() {
            candidates
        } else {
            non_recent
        };

        let idx = rng.gen_range(final_pool.len());
        final_pool.into_iter().nth(idx)
    }

    pub fn is_visual_cached(&self, asset: &ResolvedVisualAsset) -> bool {
        if asset.is_custom {
            return true;
        }
        let ext = extension_of(&asset.source_path).unwrap_or_else(|| ".gif".into());
        let cache_name = format!("vis_{}{}", safe_id(&asset.id), ext);
        let Some(path) = self.plugin_dir.as_deref().map(|d| join_path(d, &cache_name)) else {
            return false;
        };
        host::fs::stat(&path).map(|s| s.size > 0).unwrap_or(false)
    }

    pub fn is_audio_cached(&self, audio_id: Option<&str>) -> bool {
        let Some(audio_id) = audio_id else {
            return true;
        };
        let Some(rep) = self.audibles.get(audio_id) else {
            return true;
        };
        let ext = extension_of(&rep.path).unwrap_or_else(|| ".wav".into());
        let cache_name = format!("aud_{}{}", safe_id(&rep.id), ext);
        let Some(path) = self.plugin_dir.as_deref().map(|d| join_path(d, &cache_name)) else {
            return false;
        };
        host::fs::stat(&path).map(|s| s.size > 0).unwrap_or(false)
    }

    /// Loads visual bytes (from disk cache or CDN) and returns `(data_url, cached_file_name, mime_type)`.
    pub fn load_visual_data_url(
        &self,
        asset: &ResolvedVisualAsset,
        task: Option<&Task>,
    ) -> Option<(String, Option<String>, String)> {
        let ext = extension_of(&asset.source_path).unwrap_or_else(|| ".gif".into());
        let mime = mime_for_ext(&ext).to_owned();

        if asset.is_custom {
            let bytes = host::fs::read_bytes(&asset.source_path).ok()?;
            let b64 = STANDARD.encode(&bytes);
            return Some((
                format!("data:{mime};base64,{b64}"),
                Some(asset.source_path.clone()),
                mime,
            ));
        }

        let cache_name = format!("vis_{}{}", safe_id(&asset.id), ext);
        let cache_path = self.plugin_dir.as_deref().map(|d| join_path(d, &cache_name));

        if let Some(ref path) = cache_path {
            if let Ok(bytes) = host::fs::read_bytes(path) {
                if !bytes.is_empty() {
                    let b64 = STANDARD.encode(&bytes);
                    return Some((format!("data:{mime};base64,{b64}"), Some(cache_name), mime));
                }
            }
        }

        let owned_task = if task.is_none() {
            Some(host::begin_task("AMII: Downloading meme", false))
        } else {
            None
        };
        if let Some(t) = task.or(owned_task.as_ref()) {
            t.report(0, None, Some("Downloading meme image..."));
        }

        let url = format!("{CDN_BASE}/visuals/{}", asset.source_path);
        let mut req = HttpRequest::get(&url);
        req.timeout_ms = Some(MAX_FETCH_TIMEOUT_MS);
        let resp = host::fetch(&req).ok()?;
        if !(200..300).contains(&resp.status) || resp.body.is_empty() {
            return None;
        }
        if let Some(ref path) = cache_path {
            let _ = host::fs::write_bytes(path, &resp.body);
        }
        let b64 = STANDARD.encode(&resp.body);
        Some((format!("data:{mime};base64,{b64}"), Some(cache_name), mime))
    }

    /// Loads visual strictly from local cache/custom file without making network requests,
    /// returning `None` without base64-encoding if the raw file is empty or exceeds `max_raw_bytes`.
    pub fn load_cached_visual_only_bounded(
        &self,
        cached_file: Option<&str>,
        source_path: &str,
        is_custom: bool,
        mime_type: &str,
        max_raw_bytes: usize,
    ) -> Option<String> {
        let path = if is_custom {
            cached_file.unwrap_or(source_path).to_owned()
        } else if let (Some(dir), Some(file)) = (self.plugin_dir.as_deref(), cached_file) {
            if file.contains('/') || file.contains('\\') {
                file.to_owned()
            } else {
                join_path(dir, file)
            }
        } else {
            return None;
        };

        if let Ok(stat) = host::fs::stat(&path) {
            if stat.size == 0 || stat.size > max_raw_bytes as u64 {
                return None;
            }
        }

        let bytes = host::fs::read_bytes(&path).ok()?;
        if bytes.is_empty() || bytes.len() > max_raw_bytes {
            return None;
        }
        Some(format!("data:{mime_type};base64,{}", STANDARD.encode(&bytes)))
    }

    /// Loads visual strictly from local cache/custom file without making network requests.
    pub fn load_cached_visual_only(
        &self,
        cached_file: Option<&str>,
        source_path: &str,
        is_custom: bool,
        mime_type: &str,
    ) -> Option<String> {
        self.load_cached_visual_only_bounded(
            cached_file,
            source_path,
            is_custom,
            mime_type,
            usize::MAX,
        )
    }

    /// Loads cached visual by file name or remote path (for Previous Meme replay).
    pub fn load_cached_or_remote_visual(
        &self,
        cached_file: Option<&str>,
        source_path: &str,
        is_custom: bool,
        mime_type: &str,
        task: Option<&Task>,
    ) -> Option<String> {
        if let Some(cached) =
            self.load_cached_visual_only(cached_file, source_path, is_custom, mime_type)
        {
            return Some(cached);
        }
        if is_custom {
            return None;
        }

        let owned_task = if task.is_none() {
            Some(host::begin_task("AMII: Downloading meme", false))
        } else {
            None
        };
        if let Some(t) = task.or(owned_task.as_ref()) {
            t.report(0, None, Some("Downloading meme image..."));
        }

        let url = format!("{CDN_BASE}/visuals/{}", source_path.trim_start_matches('/'));
        let mut req = HttpRequest::get(&url);
        req.timeout_ms = Some(MAX_FETCH_TIMEOUT_MS);
        let resp = host::fetch(&req).ok()?;
        if !(200..300).contains(&resp.status) || resp.body.is_empty() {
            return None;
        }
        if let (Some(dir), Some(file)) = (self.plugin_dir.as_deref(), cached_file) {
            let path = if file.contains('/') || file.contains('\\') {
                file.to_owned()
            } else {
                join_path(dir, file)
            };
            let _ = host::fs::write_bytes(&path, &resp.body);
        }
        Some(format!(
            "data:{mime_type};base64,{}",
            STANDARD.encode(&resp.body)
        ))
    }

    pub fn load_audio_base64(
        &self,
        audio_id: Option<&str>,
        task: Option<&Task>,
    ) -> Option<(String, String)> {
        let audio_id = audio_id?;
        let rep = self.audibles.get(audio_id)?;
        let ext = extension_of(&rep.path).unwrap_or_else(|| ".wav".into());
        let mime = mime_for_ext(&ext).to_owned();
        let cache_name = format!("aud_{}{}", safe_id(&rep.id), ext);
        let cache_path = self.plugin_dir.as_deref().map(|d| join_path(d, &cache_name));

        if let Some(ref path) = cache_path {
            if let Ok(bytes) = host::fs::read_bytes(path) {
                if !bytes.is_empty() {
                    return Some((STANDARD.encode(&bytes), mime));
                }
            }
        }

        let owned_task = if task.is_none() {
            Some(host::begin_task("AMII: Downloading audio", false))
        } else {
            None
        };
        if let Some(t) = task.or(owned_task.as_ref()) {
            t.report(0, None, Some("Downloading meme sound..."));
        }

        let url = format!("{CDN_BASE}/audible/{}", rep.path.trim_start_matches('/'));
        let mut req = HttpRequest::get(&url);
        req.timeout_ms = Some(MAX_AUDIO_TIMEOUT_MS);
        let resp = host::fetch(&req).ok()?;
        if !(200..300).contains(&resp.status) || resp.body.is_empty() {
            return None;
        }
        if let Some(ref path) = cache_path {
            let _ = host::fs::write_bytes(path, &resp.body);
        }
        Some((STANDARD.encode(&resp.body), mime))
    }
}

pub fn fits_message_budget(image_data_url: &str, audio_base64: Option<&str>) -> (bool, bool) {
    let img_len = image_data_url.len();
    if img_len + 4096 > MAX_PAYLOAD_BUDGET_BYTES {
        return (false, false);
    }
    let aud_len = audio_base64.map_or(0, str::len);
    let include_audio = img_len + aud_len + 4096 <= MAX_PAYLOAD_BUDGET_BYTES;
    (true, include_audio)
}

fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') || dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn extension_of(path: &str) -> Option<String> {
    let file = path.rsplit(['/', '\\']).next()?;
    let dot = file.rfind('.')?;
    Some(file[dot..].to_ascii_lowercase())
}

fn stem_of(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match file.rfind('.') {
        Some(dot) => file[..dot].to_owned(),
        None => file.to_owned(),
    }
}

fn safe_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn short_hash(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".mp3" => "audio/mpeg",
        ".wav" => "audio/wav",
        ".ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

fn fallback_visuals() -> Vec<VisualAssetRepresentation> {
    vec![
        VisualAssetRepresentation {
            id: "fallback-welcome".into(),
            path: "welcome/chika_hey.gif".into(),
            alt: "Chika Greeting".into(),
            cat: vec![MemeAssetCategory::Welcoming.as_u8()],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-celebration".into(),
            path: "celebration/rem.gif".into(),
            alt: "Rem Finger Spin".into(),
            cat: vec![
                MemeAssetCategory::Celebration.as_u8(),
                MemeAssetCategory::Happy.as_u8(),
            ],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-disappointment".into(),
            path: "disappointment/miku_spin.gif".into(),
            alt: "Miku Spin".into(),
            cat: vec![
                MemeAssetCategory::Disappointment.as_u8(),
                MemeAssetCategory::Shocked.as_u8(),
            ],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-frustration".into(),
            path: "table_slam/aqua_anime-konosuba.gif".into(),
            alt: "Aqua Frustrated".into(),
            cat: vec![
                MemeAssetCategory::Frustration.as_u8(),
                MemeAssetCategory::Enraged.as_u8(),
            ],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-smug".into(),
            path: "smug/smugumin_1.gif".into(),
            alt: "Megumin Smug".into(),
            cat: vec![MemeAssetCategory::Smug.as_u8()],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-waiting".into(),
            path: "waiting/senko-waiting.gif".into(),
            alt: "Senko Waiting".into(),
            cat: vec![
                MemeAssetCategory::PatientlyWaiting.as_u8(),
                MemeAssetCategory::Waiting.as_u8(),
                MemeAssetCategory::Bored.as_u8(),
            ],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
        VisualAssetRepresentation {
            id: "fallback-tired".into(),
            path: "tired/senko-sleep.gif".into(),
            alt: "Senko Sleeping".into(),
            cat: vec![MemeAssetCategory::Tired.as_u8()],
            chars: Vec::new(),
            aud: None,
            lewd: false,
            del: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_drops_audio_or_rejects_oversized_image() {
        let small = "a".repeat(1000);
        let medium_audio = "b".repeat(4_000_000);
        assert_eq!(fits_message_budget(&small, Some(&medium_audio)), (true, true));

        let big_img = "a".repeat(6_000_000);
        assert_eq!(fits_message_budget(&big_img, Some(&medium_audio)), (true, false));

        let huge_img = "a".repeat(7_500_000);
        assert_eq!(fits_message_budget(&huge_img, None), (false, false));
    }

    #[test]
    fn offline_cache_load_uses_fallback_without_network() {
        let _mock = openidea_plugin::mock::MockHost::install();
        let mut svc = AssetService::default();
        svc.ensure_loaded_from_cache();
        assert!(!svc.is_catalog_fresh());
        assert_eq!(svc.stats().visuals, 7);
    }

    #[test]
    fn custom_asset_import_guards_and_delete_truncates() {
        let _mock = openidea_plugin::mock::MockHost::install();
        let mut svc = AssetService::default();
        svc.ensure_loaded_from_cache();
        let dir = svc.plugin_dir().unwrap().to_owned();

        assert!(svc.import_custom_asset("empty.gif", &[], vec![3], false).is_err());

        let oversized = vec![1u8; MAX_CUSTOM_ASSET_BYTES + 1];
        assert!(svc.import_custom_asset("big.gif", &oversized, vec![3], false).is_err());

        let entry = svc
            .import_custom_asset("ok.gif", b"GIF89a-test", vec![3], false)
            .expect("valid custom asset should import");
        let stored_path = join_path(&dir, &entry.file_name);
        assert_eq!(host::fs::read_bytes(&stored_path).unwrap(), b"GIF89a-test");

        assert!(svc.delete_custom_asset(&entry.id).unwrap());
        assert!(host::fs::read_bytes(&stored_path).unwrap().is_empty());
        assert!(!svc.delete_custom_asset(&entry.id).unwrap());
    }

    #[test]
    fn load_cached_visual_only_bounded_enforces_empty_and_limit() {
        let _mock = openidea_plugin::mock::MockHost::install();
        let mut svc = AssetService::default();
        svc.ensure_loaded_from_cache();
        let dir = svc.plugin_dir().unwrap().to_owned();

        let empty_path = join_path(&dir, "empty.gif");
        let small_path = join_path(&dir, "small.gif");
        let large_path = join_path(&dir, "large.gif");
        host::fs::write_bytes(&empty_path, &[]).unwrap();
        host::fs::write_bytes(&small_path, b"small-gif").unwrap();
        host::fs::write_bytes(&large_path, &[7u8; 100]).unwrap();

        assert_eq!(
            svc.load_cached_visual_only_bounded(Some(&empty_path), &empty_path, true, "image/gif", 50),
            None
        );
        assert_eq!(
            svc.load_cached_visual_only_bounded(Some("empty.gif"), "a/empty.gif", false, "image/gif", 50),
            None
        );
        assert_eq!(
            svc.load_cached_visual_only_bounded(Some(&large_path), &large_path, true, "image/gif", 50),
            None
        );
        assert_eq!(
            svc.load_cached_visual_only_bounded(Some("large.gif"), "a/large.gif", false, "image/gif", 50),
            None
        );
        assert!(svc
            .load_cached_visual_only_bounded(Some("small.gif"), "a/small.gif", false, "image/gif", 50)
            .is_some());
        assert!(svc
            .load_cached_visual_only(Some(&large_path), &large_path, true, "image/gif")
            .is_some());
    }

    #[test]
    fn offline_sync_aborts_after_first_failure_and_keeps_not_fresh() {
        let mock = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["net:amii.api.unthrottled.io"]);
        let mut svc = AssetService::default();

        let res = svc.sync_catalog_with_task_result(true);
        assert!(!res.online_ok);
        assert!(!res.cancelled);
        assert!(!svc.is_catalog_fresh());
        assert_eq!(mock.requests().len(), 1);
    }

    #[test]
    fn online_sync_marks_fresh_and_fetches_all_endpoints() {
        let mock = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["net:amii.api.unthrottled.io"]);
        mock.on_fetch(|_| {
            Ok(openidea_plugin::HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: b"[]".to_vec(),
            })
        });
        let mut svc = AssetService::default();

        let res = svc.sync_catalog_with_task_result(true);
        assert!(res.online_ok);
        assert!(!res.cancelled);
        assert!(svc.is_catalog_fresh());
        assert_eq!(mock.requests().len(), 4);

        let stats = svc.sync_catalog_with_task(false);
        assert_eq!(stats.visuals, res.stats.visuals);
        assert_eq!(mock.requests().len(), 4);
    }

    #[test]
    fn preferred_genders_lowercases_dedups_and_filters_invalid() {
        let mut svc = AssetService::default();
        svc.apply_catalog(
            vec![
                VisualAssetRepresentation {
                    id: "v-f".into(),
                    path: "f.gif".into(),
                    alt: "F".into(),
                    cat: vec![MemeAssetCategory::Happy.as_u8()],
                    chars: vec!["c-f".into()],
                    aud: None,
                    lewd: false,
                    del: false,
                },
                VisualAssetRepresentation {
                    id: "v-m".into(),
                    path: "m.gif".into(),
                    alt: "M".into(),
                    cat: vec![MemeAssetCategory::Happy.as_u8()],
                    chars: vec!["c-m".into()],
                    aud: None,
                    lewd: false,
                    del: false,
                },
                VisualAssetRepresentation {
                    id: "v-o".into(),
                    path: "o.gif".into(),
                    alt: "O".into(),
                    cat: vec![MemeAssetCategory::Happy.as_u8()],
                    chars: vec!["c-o".into()],
                    aud: None,
                    lewd: false,
                    del: false,
                },
            ],
            Vec::new(),
            vec![
                CharacterRepresentation {
                    id: "c-f".into(),
                    anime_id: String::new(),
                    name: "Girl".into(),
                    gender: 0,
                    del: false,
                },
                CharacterRepresentation {
                    id: "c-m".into(),
                    anime_id: String::new(),
                    name: "Boy".into(),
                    gender: 1,
                    del: false,
                },
                CharacterRepresentation {
                    id: "c-o".into(),
                    anime_id: String::new(),
                    name: "Other".into(),
                    gender: 2,
                    del: false,
                },
            ],
            Vec::new(),
        );

        let mut settings = Settings::default();
        settings.preferred_genders = vec!["Female".into(), "FEMALE".into(), "bogus".into()];
        let pool = svc.pick_candidate_pool(None, &settings);
        let ids: Vec<&str> = pool.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["v-f"]);

        settings.preferred_genders = vec!["female".into(), "male".into(), "invalid".into()];
        let pool = svc.pick_candidate_pool(None, &settings);
        let ids: Vec<&str> = pool.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["v-f", "v-m"]);

        settings.preferred_genders = vec!["FEMALE".into(), "Male".into(), "OTHER".into()];
        assert_eq!(svc.pick_candidate_pool(None, &settings).len(), 3);

        settings.preferred_genders = vec!["invalid".into()];
        assert_eq!(svc.pick_candidate_pool(None, &settings).len(), 3);
    }
}
