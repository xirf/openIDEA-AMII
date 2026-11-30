use std::collections::HashSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use openidea_plugin::{
    ContextValue, NotificationLevel, StatusItem, StatusMenuEntry, Task, host,
};
use serde::{Deserialize, Serialize};

use crate::assets::{AssetService, CatalogStats, fits_message_budget};
use crate::emotion;
use crate::hooks::{self, ResolvedHookAction};
use crate::settings::Settings;
use crate::state::Store;
use crate::types::{
    CustomAssetEntry, DismissalMode, MemeAssetCategory, MemeSummary, Mood, NotificationAnchor,
    OverlayShowPayload, ResolvedVisualAsset, Rng, UserEvent, UserEventType, next_meme_id,
    now_secs,
};

pub const OVERLAY_VIEW_ID: &str = "stage";
pub const SIDEBAR_VIEW_ID: &str = "sidebar";
pub const DASHBOARD_DIALOG_ID: &str = "dashboard";
pub const STATUS_ITEM_ID: &str = "mood";

#[derive(Clone, Debug, Default)]
pub struct DisplayOverrides {
    pub anchor: Option<NotificationAnchor>,
    pub dismissal_mode: Option<DismissalMode>,
    pub force_show: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MoodStateDto {
    key: Mood,
    emoji: &'static str,
    label: &'static str,
    positive_count: u32,
    negative_count: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LastMemePreviewDto {
    asset_id: String,
    alt: String,
    characters: Vec<String>,
    anime: Vec<String>,
    category_label: String,
    mood: Mood,
    image_data_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UiStatePayload<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    config: &'a Settings,
    stats: CatalogStats,
    mood: MoodStateDto,
    custom_assets: &'a [CustomAssetEntry],
    plugin_dir: Option<&'a str>,
    hook_file_path: Option<String>,
    hook_script_path: Option<String>,
    last_meme: Option<LastMemePreviewDto>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum OverlayIncoming {
    Ready,
    Dismissed {
        #[serde(rename = "memeId")]
        meme_id: String,
    },
    Pinned {
        #[serde(rename = "memeId")]
        meme_id: String,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PanelIncoming {
    Ready,
    SetPosition {
        anchor: String,
    },
    SetIdlePosition {
        anchor: String,
    },
    UpdateSetting {
        key: String,
        value: serde_json::Value,
    },
    RandomMeme,
    PreviousMeme,
    ClearMeme,
    RelaxMiku,
    SyncAssets,
    RescanCustom,
    OpenDashboard,
    TestMeme {
        category: Option<u8>,
        anchor: Option<String>,
    },
    ImportCustom {
        #[serde(rename = "fileName")]
        file_name: String,
        #[serde(rename = "dataBase64")]
        data_base64: String,
        category: Option<u8>,
        #[serde(rename = "isSuggestive", default)]
        is_suggestive: bool,
    },
    DeleteCustom {
        id: String,
    },
    TestHook,
}

#[derive(Default)]
pub struct MikuController {
    pub assets: AssetService,
    pending_overlay_json: Option<String>,
    pending_overlay_meme_id: Option<String>,
}

impl MikuController {
    pub fn refresh_status_bar(&self, store: &Store, settings: &Settings) {
        if !settings.enabled || !settings.show_mood_status_bar {
            host::remove_status_item(STATUS_ITEM_ID);
            return;
        }

        let mood = store.emotional_state.mood;
        let mut flags = Vec::new();
        if settings.discreet_mode {
            flags.push("Discreet");
        }
        if settings.minimal_mode {
            flags.push("Minimal");
        }
        let suffix = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join("/"))
        };

        let item = StatusItem {
            text: format!("{} MIKU: {}{}", mood.emoji(), mood.label(), suffix),
            tooltip: Some(format!(
                "AMII — MIKU is feeling {}. Click for quick actions.",
                mood.label()
            )),
            command: Some("open-sidebar".into()),
        };

        let discreet_label = if settings.discreet_mode {
            "Discreet Mode: ON"
        } else {
            "Discreet Mode: OFF"
        };
        let minimal_label = if settings.minimal_mode {
            "Minimal Mode: ON"
        } else {
            "Minimal Mode: OFF"
        };
        let suggestive_label = if settings.allow_suggestive {
            "Suggestive Content: ON"
        } else {
            "Suggestive Content: OFF"
        };

        let menu = vec![
            StatusMenuEntry::action("Show Random Ani-Meme", "show-random"),
            StatusMenuEntry::action("Show Previous Meme", "show-previous"),
            StatusMenuEntry::action("Clear Active Meme", "clear-memes"),
            StatusMenuEntry::action("Relax MIKU (Reset Mood)", "relax-miku"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action("Open MIKU Control Sidebar", "open-sidebar"),
            StatusMenuEntry::action("Open Control Center & Position Grid", "open-dashboard"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action(discreet_label, "toggle-discreet"),
            StatusMenuEntry::action(minimal_label, "toggle-minimal"),
            StatusMenuEntry::action(suggestive_label, "toggle-suggestive"),
            StatusMenuEntry::action("Synchronize Asset Catalog", "sync-assets"),
        ];

        let _ = host::set_status_item_menu(STATUS_ITEM_ID, &item, &menu);
    }

    pub fn process_event(&mut self, store: &mut Store, settings: &Settings, event: UserEvent) {
        if !settings.enabled {
            return;
        }

        let mut rng = Rng::from_clock();
        let event_type = event.event_type;
        emotion::derive_emotion(&mut store.emotional_state, event.clone(), settings, &mut rng);
        let mood = store.emotional_state.mood;
        self.refresh_status_bar(store, settings);

        if event_type == UserEventType::Return {
            let _ = store.save();
            self.push_ui_state(store, settings, None);
            return;
        }

        let categories = emotion::resolve_categories(&event, mood, &mut rng);
        if categories.is_empty() {
            let _ = store.save();
            self.push_ui_state(store, settings, None);
            return;
        }

        let is_idle = event_type == UserEventType::Idle;
        let is_startup = event_type == UserEventType::Startup;

        let overrides = DisplayOverrides {
            anchor: Some(if is_idle {
                settings.idle_position
            } else {
                settings.position
            }),
            dismissal_mode: Some(if is_idle {
                DismissalMode::FocusLoss
            } else if is_startup {
                DismissalMode::Timed
            } else {
                settings.dismissal_mode
            }),
            force_show: false,
        };

        self.show_from_categories(store, settings, Some(&categories), mood, overrides);
    }

    pub fn trigger_hook_action(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        action: ResolvedHookAction,
    ) {
        if !settings.enabled {
            return;
        }
        if let Some(cat) = action.explicit_category {
            let mut rng = Rng::from_clock();
            emotion::derive_emotion(
                &mut store.emotional_state,
                action.user_event,
                settings,
                &mut rng,
            );
            let mood = store.emotional_state.mood;
            self.refresh_status_bar(store, settings);
            self.show_from_categories(
                store,
                settings,
                Some(&[cat]),
                mood,
                DisplayOverrides {
                    anchor: Some(settings.position),
                    dismissal_mode: Some(settings.dismissal_mode),
                    force_show: false,
                },
            );
        } else {
            self.process_event(store, settings, action.user_event);
        }
    }

    pub fn show_random_meme(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        overrides: DisplayOverrides,
    ) -> bool {
        let mood = store.emotional_state.mood;
        self.show_from_categories(store, settings, None, mood, overrides)
    }

    pub fn show_category_preview(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        category: MemeAssetCategory,
        anchor: Option<NotificationAnchor>,
    ) -> bool {
        let mood = store.emotional_state.mood;
        self.show_from_categories(
            store,
            settings,
            Some(&[category]),
            mood,
            DisplayOverrides {
                anchor,
                dismissal_mode: None,
                force_show: true,
            },
        )
    }

    pub fn show_previous_meme(&mut self, store: &mut Store, settings: &Settings) -> bool {
        let Some(summary) = store.last_meme.clone() else {
            host::notify(
                NotificationLevel::Info,
                "AMII",
                "No previous meme to replay yet.",
            );
            return false;
        };

        if settings.discreet_mode {
            return false;
        }

        self.assets.ensure_loaded_from_cache();
        let cached_preview = self.assets.load_cached_visual_only(
            summary.cached_file.as_deref(),
            &summary.source_path,
            summary.is_custom,
            &summary.mime_type,
        );
        let need_audio_fetch =
            settings.sound_enabled && !self.assets.is_audio_cached(summary.audio_id.as_deref());
        let task = if cached_preview.is_none() || need_audio_fetch {
            Some(host::begin_task("AMII: Loading meme", false))
        } else {
            None
        };

        let Some(image_data_url) = cached_preview.or_else(|| {
            self.assets.load_cached_or_remote_visual(
                summary.cached_file.as_deref(),
                &summary.source_path,
                summary.is_custom,
                &summary.mime_type,
                task.as_ref(),
            )
        }) else {
            drop(task);
            host::notify(
                NotificationLevel::Warning,
                "AMII",
                "Could not load the previous meme asset.",
            );
            return false;
        };

        let audio = if settings.sound_enabled {
            self.assets
                .load_audio_base64(summary.audio_id.as_deref(), task.as_ref())
        } else {
            None
        };
        drop(task);

        let (fits, include_audio) =
            fits_message_budget(&image_data_url, audio.as_ref().map(|a| a.0.as_str()));
        if !fits {
            return false;
        }

        let (audio_base64, audio_mime_type) = match (include_audio, audio) {
            (true, Some((b64, mime))) => (Some(b64), Some(mime)),
            _ => (None, None),
        };

        let meme_id = next_meme_id();
        let payload = OverlayShowPayload {
            kind: "show".into(),
            meme_id: meme_id.clone(),
            image_data_url,
            alt: summary.alt.clone(),
            characters: summary.characters.clone(),
            anime: summary.anime.clone(),
            category_label: summary.category_label.clone(),
            mood: summary.mood,
            anchor: settings.position,
            dismissal_mode: settings.dismissal_mode,
            timed_duration_ms: settings.timed_duration_seconds * 1000,
            invulnerability_ms: settings.invulnerability_duration_seconds * 1000,
            cap_dimensions: settings.cap_dimensions,
            max_width: settings.max_width,
            max_height: settings.max_height,
            info_on_click: settings.info_on_click,
            audio_base64,
            audio_mime_type,
            volume: settings.sound_volume,
        };

        self.dispatch_payload(store, settings, payload);
        true
    }

    pub fn clear_memes(&mut self, store: &mut Store) {
        self.pending_overlay_json = None;
        self.pending_overlay_meme_id = None;
        store.active_meme_id = None;
        store.active_focus_loss = false;
        let _ = store.save();
        let _ = host::post_view_message(OVERLAY_VIEW_ID, r#"{"type":"clear"}"#);
        let _ = host::set_context("showing", ContextValue::Flag(false));
    }

    pub fn relax(&mut self, store: &mut Store, settings: &Settings) {
        emotion::reset(&mut store.emotional_state);
        let _ = store.save();
        self.refresh_status_bar(store, settings);
        self.push_ui_state(store, settings, None);
        host::notify(
            NotificationLevel::Info,
            "AMII",
            "😌 MIKU took a chill pill and is feeling calm again.",
        );
    }

    pub fn notify_user_activity(&mut self, store: &mut Store, settings: &Settings) {
        let now = now_secs();
        store.last_activity_secs = now;

        let mut changed = false;
        if store.is_idle {
            store.is_idle = false;
            let mut rng = Rng::from_clock();
            emotion::derive_emotion(
                &mut store.emotional_state,
                UserEvent {
                    event_type: UserEventType::Return,
                    category: crate::types::UserEventCategory::Neutral,
                    name: "Returned to IDE".into(),
                    detail: None,
                },
                settings,
                &mut rng,
            );
            self.refresh_status_bar(store, settings);
            changed = true;
        }

        if store.active_focus_loss && now >= store.active_invulnerable_until_secs {
            let _ = host::post_view_message(OVERLAY_VIEW_ID, r#"{"type":"activity"}"#);
        }

        if changed {
            let _ = store.save();
            self.push_ui_state(store, settings, None);
        }
    }

    pub fn handle_overlay_message(&mut self, store: &mut Store, raw: &str) {
        let Ok(msg) = serde_json::from_str::<OverlayIncoming>(raw) else {
            return;
        };
        match msg {
            OverlayIncoming::Ready => {
                if let Some(ref json) = self.pending_overlay_json {
                    let _ = host::post_view_message(OVERLAY_VIEW_ID, json);
                }
            }
            OverlayIncoming::Pinned { meme_id } => {
                if store.active_meme_id.as_deref() == Some(meme_id.as_str()) {
                    store.active_focus_loss = true;
                    store.active_invulnerable_until_secs = now_secs().saturating_add(1);
                    let _ = store.save();
                }
            }
            OverlayIncoming::Dismissed { meme_id } => {
                let matches_active = store.active_meme_id.is_none()
                    || store.active_meme_id.as_deref() == Some(meme_id.as_str());
                if matches_active {
                    if self.pending_overlay_meme_id.as_deref() == Some(meme_id.as_str()) {
                        self.pending_overlay_json = None;
                        self.pending_overlay_meme_id = None;
                    }
                    store.active_meme_id = None;
                    store.active_focus_loss = false;
                    let _ = store.save();
                    let _ = host::set_context("showing", ContextValue::Flag(false));
                }
            }
        }
    }

    pub fn handle_panel_message(
        &mut self,
        view_id: &str,
        store: &mut Store,
        settings: &mut Settings,
        raw: &str,
    ) {
        let Ok(msg) = serde_json::from_str::<PanelIncoming>(raw) else {
            return;
        };
        self.assets.ensure_loaded_from_cache();

        match msg {
            PanelIncoming::Ready => {
                if store.pending_startup_greeting {
                    store.pending_startup_greeting = false;
                    store.last_greeting_secs = now_secs();
                    let _ = store.save();
                    self.process_event(
                        store,
                        settings,
                        UserEvent {
                            event_type: UserEventType::Startup,
                            category: crate::types::UserEventCategory::Neutral,
                            name: "Startup Greeting".into(),
                            detail: None,
                        },
                    );
                } else {
                    self.push_ui_state(store, settings, Some(view_id));
                }
            }
            PanelIncoming::SetPosition { anchor } => {
                if let Some(parsed) = NotificationAnchor::parse(&anchor) {
                    store.overrides.position = Some(parsed);
                    *settings = Settings::load(&store.overrides);
                    let _ = store.save();
                    self.push_ui_state(store, settings, None);
                }
            }
            PanelIncoming::SetIdlePosition { anchor } => {
                if let Some(parsed) = NotificationAnchor::parse(&anchor) {
                    store.overrides.idle_position = Some(parsed);
                    *settings = Settings::load(&store.overrides);
                    let _ = store.save();
                    self.push_ui_state(store, settings, None);
                }
            }
            PanelIncoming::UpdateSetting { key, value } => {
                if store.overrides.set_value(&key, &value) {
                    *settings = Settings::load(&store.overrides);
                    if key == "discreetMode" && settings.discreet_mode {
                        self.clear_memes(store);
                    }
                    let _ = store.save();
                    self.refresh_status_bar(store, settings);
                    self.push_ui_state(store, settings, None);
                }
            }
            PanelIncoming::RandomMeme => {
                self.show_random_meme(
                    store,
                    settings,
                    DisplayOverrides {
                        force_show: true,
                        ..Default::default()
                    },
                );
            }
            PanelIncoming::PreviousMeme => {
                self.show_previous_meme(store, settings);
            }
            PanelIncoming::ClearMeme => {
                self.clear_memes(store);
            }
            PanelIncoming::RelaxMiku => {
                self.relax(store, settings);
            }
            PanelIncoming::SyncAssets => {
                let stats = self.assets.sync_catalog_with_task(true);
                self.push_ui_state(store, settings, None);
                host::notify(
                    NotificationLevel::Info,
                    "AMII",
                    &format!(
                        "Synced {} visuals, {} sounds, and {} custom assets.",
                        stats.visuals, stats.audibles, stats.custom
                    ),
                );
            }
            PanelIncoming::RescanCustom => {
                let count = self.assets.rescan_custom_assets();
                self.push_ui_state(store, settings, None);
                host::notify(
                    NotificationLevel::Info,
                    "AMII",
                    &format!("Found {count} custom asset(s)."),
                );
            }
            PanelIncoming::OpenDashboard => {
                let _ = host::reveal_view(DASHBOARD_DIALOG_ID);
            }
            PanelIncoming::TestMeme { category, anchor } => {
                let parsed_anchor = anchor.as_deref().and_then(NotificationAnchor::parse);
                if let Some(cat) = category.and_then(MemeAssetCategory::from_u8) {
                    self.show_category_preview(store, settings, cat, parsed_anchor);
                } else {
                    self.show_random_meme(
                        store,
                        settings,
                        DisplayOverrides {
                            anchor: parsed_anchor,
                            force_show: true,
                            ..Default::default()
                        },
                    );
                }
            }
            PanelIncoming::ImportCustom {
                file_name,
                data_base64,
                category,
                is_suggestive,
            } => {
                let Ok(bytes) = STANDARD.decode(data_base64.as_bytes()) else {
                    host::notify(
                        NotificationLevel::Warning,
                        "AMII",
                        "Could not decode imported file data.",
                    );
                    return;
                };
                let cats = category.map(|c| vec![c]).unwrap_or_default();
                match self
                    .assets
                    .import_custom_asset(&file_name, &bytes, cats, is_suggestive)
                {
                    Ok(entry) => {
                        self.push_ui_state(store, settings, None);
                        host::notify(
                            NotificationLevel::Info,
                            "AMII",
                            &format!("Imported custom asset: {}", entry.alt),
                        );
                    }
                    Err(err) => {
                        host::notify(
                            NotificationLevel::Error,
                            "AMII",
                            &format!("Failed to import custom asset: {err}"),
                        );
                    }
                }
            }
            PanelIncoming::DeleteCustom { id } => {
                if self.assets.delete_custom_asset(&id).unwrap_or(false) {
                    self.push_ui_state(store, settings, None);
                }
            }
            PanelIncoming::TestHook => {
                let mut rng = Rng::from_clock();
                let ev = UserEvent {
                    event_type: UserEventType::Hook,
                    category: crate::types::UserEventCategory::Positive,
                    name: "Hook Test Celebration".into(),
                    detail: Some("test-pass".into()),
                };
                emotion::derive_emotion(&mut store.emotional_state, ev, settings, &mut rng);
                let mood = store.emotional_state.mood;
                self.refresh_status_bar(store, settings);
                self.show_from_categories(
                    store,
                    settings,
                    Some(&[MemeAssetCategory::Celebration, MemeAssetCategory::Happy]),
                    mood,
                    DisplayOverrides {
                        force_show: true,
                        ..Default::default()
                    },
                );
            }
        }
    }

    fn show_from_categories(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        categories: Option<&[MemeAssetCategory]>,
        mood: Mood,
        overrides: DisplayOverrides,
    ) -> bool {
        if settings.discreet_mode && !overrides.force_show {
            return false;
        }

        if settings.minimal_mode && !overrides.force_show {
            store.last_meme_secs = now_secs();
            let _ = store.save();
            host::notify(
                NotificationLevel::Info,
                "AMII",
                &format!("{} MIKU reacted ({})", mood.emoji(), mood.label()),
            );
            self.push_ui_state(store, settings, None);
            return true;
        }

        self.assets.ensure_loaded_from_cache();
        if !self.assets.is_catalog_fresh() && !settings.only_custom_assets {
            self.assets.sync_catalog_with_task(false);
        }

        let mut rng = Rng::from_clock();
        let mut excluded = HashSet::new();
        let mut task: Option<Task> = None;

        for _attempt in 0..5 {
            let Some(asset) = self.assets.pick_random_asset(
                categories,
                settings,
                &store.recent_ids,
                &excluded,
                &mut rng,
            ) else {
                break;
            };

            let need_visual = !self.assets.is_visual_cached(&asset);
            let need_audio =
                settings.sound_enabled && !self.assets.is_audio_cached(asset.audio_id.as_deref());
            if (need_visual || need_audio) && task.is_none() {
                task = Some(host::begin_task("AMII: Loading meme", false));
            }

            let Some((image_data_url, cached_file, mime_type)) =
                self.assets.load_visual_data_url(&asset, task.as_ref())
            else {
                excluded.insert(asset.id);
                continue;
            };

            let audio = if settings.sound_enabled {
                self.assets
                    .load_audio_base64(asset.audio_id.as_deref(), task.as_ref())
            } else {
                None
            };

            let (fits, include_audio) =
                fits_message_budget(&image_data_url, audio.as_ref().map(|a| a.0.as_str()));
            if !fits {
                excluded.insert(asset.id);
                continue;
            }

            let (audio_base64, audio_mime_type) = match (include_audio, audio) {
                (true, Some((b64, mime))) => (Some(b64), Some(mime)),
                _ => (None, None),
            };

            let category_label = pick_category_label(categories, &asset);
            let meme_id = next_meme_id();
            store.push_recent(&asset.id);
            store.last_meme = Some(MemeSummary {
                asset_id: asset.id.clone(),
                source_path: asset.source_path.clone(),
                alt: asset.alt.clone(),
                characters: asset.character_names.clone(),
                anime: asset.anime_names.clone(),
                category_label: category_label.clone(),
                mood,
                is_custom: asset.is_custom,
                audio_id: asset.audio_id.clone(),
                cached_file,
                mime_type,
            });

            let anchor = overrides.anchor.unwrap_or(settings.position);
            let dismissal_mode = overrides.dismissal_mode.unwrap_or(settings.dismissal_mode);

            let payload = OverlayShowPayload {
                kind: "show".into(),
                meme_id,
                image_data_url,
                alt: asset.alt,
                characters: asset.character_names,
                anime: asset.anime_names,
                category_label,
                mood,
                anchor,
                dismissal_mode,
                timed_duration_ms: settings.timed_duration_seconds * 1000,
                invulnerability_ms: settings.invulnerability_duration_seconds * 1000,
                cap_dimensions: settings.cap_dimensions,
                max_width: settings.max_width,
                max_height: settings.max_height,
                info_on_click: settings.info_on_click,
                audio_base64,
                audio_mime_type,
                volume: settings.sound_volume,
            };

            drop(task);
            self.dispatch_payload(store, settings, payload);
            return true;
        }

        drop(task);
        false
    }

    fn dispatch_payload(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        payload: OverlayShowPayload,
    ) {
        let now = now_secs();
        store.last_meme_secs = now;
        store.active_meme_id = Some(payload.meme_id.clone());
        store.active_focus_loss = payload.dismissal_mode == DismissalMode::FocusLoss;
        store.active_invulnerable_until_secs =
            now.saturating_add(u64::from(settings.invulnerability_duration_seconds));
        let _ = store.save();

        let Ok(json) = serde_json::to_string(&payload) else {
            return;
        };
        self.pending_overlay_meme_id = Some(payload.meme_id);
        self.pending_overlay_json = Some(json.clone());

        let _ = host::set_context("showing", ContextValue::Flag(true));
        let _ = host::post_view_message(OVERLAY_VIEW_ID, &json);
        self.push_ui_state(store, settings, None);
    }

    pub fn push_ui_state(&mut self, store: &Store, settings: &Settings, target_view: Option<&str>) {
        self.assets.ensure_loaded_from_cache();
        let last_meme = store.last_meme.as_ref().map(|m| {
            let preview_url = self.assets.load_cached_visual_only(
                m.cached_file.as_deref(),
                &m.source_path,
                m.is_custom,
                &m.mime_type,
            );
            LastMemePreviewDto {
                asset_id: m.asset_id.clone(),
                alt: m.alt.clone(),
                characters: m.characters.clone(),
                anime: m.anime.clone(),
                category_label: m.category_label.clone(),
                mood: m.mood,
                image_data_url: preview_url,
            }
        });

        let plugin_dir = self.assets.plugin_dir();
        if settings.hook_enabled {
            if let Some(dir) = plugin_dir {
                let _ = hooks::ensure_hook_files(dir);
            }
        }
        let hook_file_path = plugin_dir.map(hooks::hook_file_path);
        let hook_script_path = plugin_dir.map(hooks::hook_script_path);

        let payload = UiStatePayload {
            kind: "state",
            config: settings,
            stats: self.assets.stats(),
            mood: MoodStateDto {
                key: store.emotional_state.mood,
                emoji: store.emotional_state.mood.emoji(),
                label: store.emotional_state.mood.label(),
                positive_count: store.emotional_state.observed_positive_events,
                negative_count: store.emotional_state.observed_negative_events,
            },
            custom_assets: self.assets.custom_entries(),
            plugin_dir,
            hook_file_path,
            hook_script_path,
            last_meme,
        };

        let Ok(json) = serde_json::to_string(&payload) else {
            return;
        };

        match target_view {
            Some(view) => {
                let _ = host::post_view_message(view, &json);
            }
            None => {
                let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
                let _ = host::post_view_message(DASHBOARD_DIALOG_ID, &json);
            }
        }
    }
}

fn pick_category_label(
    requested: Option<&[MemeAssetCategory]>,
    asset: &ResolvedVisualAsset,
) -> String {
    let cat = requested
        .and_then(|c| c.first().copied())
        .or_else(|| asset.categories.first().copied())
        .unwrap_or(MemeAssetCategory::Motivation);
    cat.label().to_owned()
}
