//! Single-turn stateful coordinator for AMII (`Session`).
//!
//! Owns persisted state (`amii.state.v1`), settings overrides, MIKU mood transitions,
//! meme/overlay dispatch, hook watch lifecycle, and view/command routing behind one
//! transactional load-handle-save seam.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use openidea_plugin::views::ViewEvent;
use openidea_plugin::{
    ContextValue, Error, Event, EventKind, Invocation, NotificationLevel, PickItem, Severity,
    StatusItem, StatusMenuEntry, Task, host,
};
use serde::{Deserialize, Serialize};

use crate::assets::{
    AssetService, CatalogStats, MAX_PAYLOAD_BUDGET_BYTES, fits_message_budget,
};
use crate::emotion::{self, EmotionalState};
use crate::hooks::{self, HookEventPayload};
use crate::settings::{RuntimeOverrides, Settings};
use crate::types::{
    CustomAssetEntry, DismissalMode, MemeAssetCategory, MemeSummary, Mood, NotificationAnchor,
    OverlayShowPayload, ResolvedVisualAsset, Rng, UserEvent, UserEventCategory, UserEventType,
    next_meme_id, now_secs,
};

const STATE_KEY: &str = "amii.state.v1";
const SELF_PREFIX: &str = "plugin.xirf.amii.";

pub const OVERLAY_VIEW_ID: &str = "stage";
pub const SIDEBAR_VIEW_ID: &str = "sidebar";
pub const DASHBOARD_DIALOG_ID: &str = "dashboard";
pub const STATUS_ITEM_ID: &str = "mood";

const STARTUP_GREETING_COOLDOWN_SECS: u64 = 1800;
const COOLDOWN_INTERVAL_SECS: u64 = 300;
const VCS_COOLDOWN_SECS: u64 = 10;
const ACTIVITY_SAVE_THROTTLE_SECS: u64 = 15;
const WALL_CLOCK_CHECK_THROTTLE_SECS: u64 = 15;
const CATALOG_SYNC_RETRY_BACKOFF_SECS: u64 = 60;
const MAX_SEEN_HOOK_IDS: usize = 32;
const MAX_PREVIEW_RAW_BYTES: usize = 2_000_000;
const MAX_UI_JSON_BYTES: usize = 7_500_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PersistedState {
    emotional_state: EmotionalState,
    overrides: RuntimeOverrides,
    last_activity_secs: u64,
    #[serde(default)]
    last_persisted_activity_secs: u64,
    last_meme_secs: u64,
    last_cooldown_secs: u64,
    last_greeting_secs: u64,
    last_diag_event_secs: u64,
    last_vcs_event_secs: u64,
    is_idle: bool,
    #[serde(default)]
    last_error_counts: HashMap<String, u32>,
    recent_ids: Vec<String>,
    last_meme: Option<MemeSummary>,
    active_meme_id: Option<String>,
    active_focus_loss: bool,
    active_invulnerable_until_secs: u64,
    pending_startup_greeting: bool,
    last_hook_id: Option<String>,
    #[serde(default)]
    seen_hook_ids: Vec<String>,
    last_hook_event_secs: u64,
    #[serde(default)]
    watched_project_roots: Vec<String>,
}

impl Default for PersistedState {
    fn default() -> Self {
        let now = now_secs();
        Self {
            emotional_state: EmotionalState::default(),
            overrides: RuntimeOverrides::default(),
            last_activity_secs: now,
            last_persisted_activity_secs: now,
            last_meme_secs: now,
            last_cooldown_secs: now,
            last_greeting_secs: 0,
            last_diag_event_secs: 0,
            last_vcs_event_secs: 0,
            is_idle: false,
            last_error_counts: HashMap::new(),
            recent_ids: Vec::new(),
            last_meme: None,
            active_meme_id: None,
            active_focus_loss: false,
            active_invulnerable_until_secs: 0,
            pending_startup_greeting: false,
            last_hook_id: None,
            seen_hook_ids: Vec::new(),
            last_hook_event_secs: 0,
            watched_project_roots: Vec::new(),
        }
    }
}

impl PersistedState {
    fn load() -> (Self, bool) {
        match host::storage::get(STATE_KEY) {
            Ok(Some(raw)) => match serde_json::from_str::<Self>(&raw) {
                Ok(mut state) => {
                    if let Some(legacy_id) = state.last_hook_id.clone() {
                        state.push_seen_hook_id(legacy_id);
                    }
                    (state, true)
                }
                Err(_) => (Self::default(), false),
            },
            _ => (Self::default(), false),
        }
    }

    fn save(&self) -> Result<(), Error> {
        let json = serde_json::to_string(self)
            .map_err(|e| Error::Failed(format!("serialize session state: {e}")))?;
        host::storage::set(STATE_KEY, &json)
    }

    fn push_recent(&mut self, asset_id: &str) {
        self.recent_ids.push(asset_id.to_owned());
        if self.recent_ids.len() > 15 {
            let drain = self.recent_ids.len() - 15;
            self.recent_ids.drain(0..drain);
        }
    }

    fn is_hook_id_seen(&self, id: &str) -> bool {
        self.seen_hook_ids.iter().any(|seen| seen == id)
            || self.last_hook_id.as_deref() == Some(id)
    }

    fn record_seen_hook_id(&mut self, id: String) {
        self.last_hook_id = Some(id.clone());
        self.push_seen_hook_id(id);
    }

    fn push_seen_hook_id(&mut self, id: String) {
        if !self.seen_hook_ids.iter().any(|seen| seen == &id) {
            self.seen_hook_ids.push(id);
            if self.seen_hook_ids.len() > MAX_SEEN_HOOK_IDS {
                let drain = self.seen_hook_ids.len() - MAX_SEEN_HOOK_IDS;
                self.seen_hook_ids.drain(0..drain);
            }
        }
    }
}

struct Turn {
    state: PersistedState,
    state_existed: bool,
    project_root: Option<String>,
    settings: Settings,
    dirty: bool,
    activity_touched: bool,
    status_dirty: bool,
    ui_dirty: bool,
    ui_target: Option<&'static str>,
    watch_dirty: bool,
}

impl Turn {
    fn mark_ui(&mut self, target: Option<&'static str>) {
        if !self.ui_dirty {
            self.ui_dirty = true;
            self.ui_target = target;
        } else if self.ui_target != target {
            // Multiple targets requested in one turn -> broadcast to both views.
            self.ui_target = None;
        }
    }
}

#[derive(Clone, Debug, Default)]
struct DisplayOverrides {
    anchor: Option<NotificationAnchor>,
    dismissal_mode: Option<DismissalMode>,
    force_show: bool,
}

enum MediaSource<'a> {
    Categories {
        categories: Option<&'a [MemeAssetCategory]>,
        mood: Mood,
    },
    Replay(&'a MemeSummary),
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
enum OverlayIncoming {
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
enum PanelIncoming {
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
    #[serde(rename = "resetOverrides")]
    ResetOverrides,
}

#[derive(Default)]
pub struct Session {
    assets: AssetService,
    watched_projects: HashSet<String>,
    pending_overlay_json: Option<String>,
    pending_overlay_meme_id: Option<String>,
    cached_settings: Option<(Option<String>, RuntimeOverrides, Settings)>,
    last_wall_clock_check_secs: u64,
    last_catalog_sync_attempt_secs: u64,
}

impl Session {
    fn invalidate_settings_cache(&mut self) {
        self.cached_settings = None;
    }

    fn load_settings(
        &mut self,
        overrides: &RuntimeOverrides,
        project_root: Option<&str>,
    ) -> Settings {
        if let Some((cached_root, cached_overrides, cached_settings)) = &self.cached_settings {
            if cached_root.as_deref() == project_root && cached_overrides == overrides {
                return cached_settings.clone();
            }
        }
        let loaded = Settings::load(overrides);
        self.cached_settings = Some((
            project_root.map(str::to_owned),
            overrides.clone(),
            loaded.clone(),
        ));
        loaded
    }

    fn reload_settings(&mut self, turn: &mut Turn) {
        self.invalidate_settings_cache();
        turn.settings = self.load_settings(&turn.state.overrides, turn.project_root.as_deref());
    }

    /// Initializes event subscriptions and restores local cache without making network requests.
    pub fn activate(&mut self) -> Result<(), Error> {
        for kind in [
            EventKind::SettingsChanged,
            EventKind::ProblemsChanged,
            EventKind::VcsChanged,
            EventKind::FileSaved,
            EventKind::FileOpened,
            EventKind::EditorFocused,
            EventKind::CaretMoved,
            EventKind::Scheduled,
            EventKind::ProjectClosed,
            EventKind::WatchedFilesChanged,
            EventKind::ActionPerformed,
        ] {
            if let Err(err) = host::subscribe(kind)
                && !matches!(err, Error::Denied(_))
            {
                return Err(err);
            }
        }

        self.invalidate_settings_cache();
        self.pending_overlay_json = None;
        self.pending_overlay_meme_id = None;
        self.assets.ensure_loaded_from_cache();

        self.run_turn(None, |session, turn| {
            turn.status_dirty = true;

            if !turn.state_existed {
                turn.dirty = true;
            }

            if turn.state.active_meme_id.is_some()
                || turn.state.active_focus_loss
                || turn.state.active_invulnerable_until_secs != 0
            {
                turn.state.active_meme_id = None;
                turn.state.active_focus_loss = false;
                turn.state.active_invulnerable_until_secs = 0;
                turn.dirty = true;
            }
            host::remove_context("showing");

            if turn.settings.enabled && turn.settings.hook_enabled {
                session.assets.ensure_loaded_from_cache();
                if let Some(dir) = session
                    .assets
                    .plugin_dir()
                    .map(str::to_owned)
                    .or_else(|| host::fs::plugin_dir().ok())
                {
                    let _ = hooks::ensure_hook_files(&dir);
                }
            }

            let now = now_secs();
            let should_greet = turn.settings.enabled
                && turn.settings.event_startup
                && (turn.state.last_greeting_secs == 0
                    || now.saturating_sub(turn.state.last_greeting_secs)
                        >= STARTUP_GREETING_COOLDOWN_SECS);

            if should_greet && !turn.state.pending_startup_greeting {
                turn.state.pending_startup_greeting = true;
                turn.dirty = true;
            } else if turn.state.last_persisted_activity_secs == 0 {
                turn.state.last_persisted_activity_secs = turn.state.last_activity_secs;
                turn.dirty = true;
            }
        });

        Ok(())
    }

    pub fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        self.run_turn(Some(ctx), |session, turn| {
            session.maybe_run_pending_startup(turn);

            for event in events {
                match event {
                    Event::Other { kind, data } if kind == "settings-changed" => {
                        if let Ok(keys) = serde_json::from_str::<Vec<String>>(data) {
                            turn.state.overrides.clear_keys(&keys);
                        }
                        session.reload_settings(turn);
                        turn.dirty = true;
                        turn.status_dirty = true;
                        turn.watch_dirty = true;
                        turn.mark_ui(None);
                        if turn.settings.discreet_mode {
                            session.action_clear_memes(turn);
                        }
                    }
                    Event::ProjectClosed(root) => {
                        session.watched_projects.remove(root);
                        if turn.state.watched_project_roots.iter().any(|r| r == root) {
                            turn.state.watched_project_roots.retain(|r| r != root);
                            turn.dirty = true;
                        }
                        if turn.state.last_error_counts.remove(root).is_some() {
                            turn.dirty = true;
                        }
                    }
                    Event::WatchedFilesChanged(batch) => {
                        session.handle_watched_files(turn, batch, ctx);
                    }
                    Event::Other { kind, .. } if kind == "problems-changed" => {
                        session.handle_problems_changed(turn, ctx);
                    }
                    Event::VcsChanged(_) => {
                        let now = now_secs();
                        let mut triggered_vcs = false;
                        session.touch_activity(turn, now);
                        if turn.settings.enabled
                            && turn.settings.event_vcs
                            && now.saturating_sub(turn.state.last_vcs_event_secs)
                                >= VCS_COOLDOWN_SECS
                        {
                            turn.state.last_vcs_event_secs = now;
                            turn.dirty = true;
                            triggered_vcs = true;
                            session.trigger_event(
                                turn,
                                UserEvent {
                                    event_type: UserEventType::Vcs,
                                    category: UserEventCategory::Positive,
                                    name: "VCS State Changed".into(),
                                    detail: None,
                                },
                                None,
                                false,
                            );
                        }
                        if !triggered_vcs {
                            session.maybe_run_throttled_wall_clock(turn, now);
                        }
                    }
                    Event::FileOpened(_) | Event::FileSaved(_) | Event::EditorFocused(_) => {
                        session.record_activity(turn);
                    }
                    Event::Other { kind, .. } if kind == "caret-moved" => {
                        session.record_activity(turn);
                    }
                    Event::ActionPerformed(action) => {
                        if !action.action.starts_with(SELF_PREFIX) {
                            session.record_activity(turn);
                        }
                    }
                    Event::Scheduled => {
                        session.handle_scheduled(turn);
                    }
                    _ => {}
                }
            }
        });
    }

    pub fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.run_turn(Some(ctx), |session, turn| match id {
            "open-sidebar" => {
                session.maybe_run_pending_startup(turn);
                host::reveal_view(SIDEBAR_VIEW_ID)?;
                Ok(None)
            }
            "open-dashboard" => {
                host::reveal_view(DASHBOARD_DIALOG_ID)?;
                Ok(None)
            }
            "show-random" => {
                if !session.action_show_random(turn, None) {
                    host::notify(
                        NotificationLevel::Warning,
                        "AMII",
                        "No matching meme found. Try syncing assets or adjusting filters.",
                    );
                }
                Ok(None)
            }
            "show-previous" => {
                session.action_show_previous(turn);
                Ok(None)
            }
            "clear-memes" => {
                session.action_clear_memes(turn);
                Ok(None)
            }
            "relax-miku" => {
                session.action_relax(turn);
                Ok(None)
            }
            "toggle-discreet" => {
                let next = !turn.settings.discreet_mode;
                session.action_update_setting(
                    turn,
                    "discreetMode",
                    serde_json::Value::Bool(next),
                    None,
                );
                let msg = format!(
                    "Discreet Mode {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "toggle-minimal" => {
                let next = !turn.settings.minimal_mode;
                session.action_update_setting(
                    turn,
                    "minimalMode",
                    serde_json::Value::Bool(next),
                    None,
                );
                let msg = format!(
                    "Minimal Mode {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "toggle-suggestive" => {
                let next = !turn.settings.allow_suggestive;
                session.action_update_setting(
                    turn,
                    "allowSuggestive",
                    serde_json::Value::Bool(next),
                    None,
                );
                let msg = format!(
                    "Suggestive Content {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "sync-assets" => Ok(Some(session.action_sync_assets(turn))),
            "rescan-custom" => Ok(Some(session.action_rescan_custom(turn))),
            "preview-category" => {
                let chosen = if let Some(raw) = arg {
                    raw.parse::<u8>().ok().and_then(MemeAssetCategory::from_u8)
                } else {
                    let items: Vec<PickItem> = MemeAssetCategory::ALL
                        .iter()
                        .map(|c| PickItem::new(&c.as_u8().to_string(), c.label()))
                        .collect();
                    host::pick("Preview AMII Meme Category", &items)?
                        .and_then(|k| k.parse::<u8>().ok())
                        .and_then(MemeAssetCategory::from_u8)
                };
                if let Some(cat) = chosen {
                    session.action_preview_category(turn, cat, None);
                }
                Ok(None)
            }
            "test-hook" => Ok(session.action_test_hook(turn)),
            "about" => {
                host::notify(
                    NotificationLevel::Info,
                    "AMII — Anime Meme IDE Integration",
                    "Ported from ani-memes/AMII (Unthrottled) and xirf/amii-vscode to OpenIDEA API 1.18 native overlays.",
                );
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("unknown command: {id}"))),
        })
    }

    pub fn handle_view_event(
        &mut self,
        view: &str,
        event: ViewEvent,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        if view == DASHBOARD_DIALOG_ID && event.closed() {
            return Ok(());
        }

        if let ViewEvent::Message(raw) = event {
            self.run_turn(Some(ctx), |session, turn| {
                if view == OVERLAY_VIEW_ID {
                    session.handle_overlay_message(turn, &raw);
                } else if view == SIDEBAR_VIEW_ID || view == DASHBOARD_DIALOG_ID {
                    let target = if view == SIDEBAR_VIEW_ID {
                        SIDEBAR_VIEW_ID
                    } else {
                        DASHBOARD_DIALOG_ID
                    };
                    session.handle_panel_message(target, turn, &raw);
                }
            });
        }

        Ok(())
    }

    fn run_turn<R>(
        &mut self,
        ctx: Option<&Invocation>,
        f: impl FnOnce(&mut Self, &mut Turn) -> R,
    ) -> R {
        let (state, state_existed) = PersistedState::load();
        let project_root = ctx.and_then(|c| c.project()).and_then(|p| p.root().ok());
        let settings = self.load_settings(&state.overrides, project_root.as_deref());
        let mut turn = Turn {
            state,
            state_existed,
            project_root,
            settings,
            dirty: false,
            activity_touched: false,
            status_dirty: false,
            ui_dirty: false,
            ui_target: None,
            watch_dirty: false,
        };

        let result = f(self, &mut turn);

        if let Some(inv) = ctx {
            self.ensure_hook_watch(&mut turn, inv);
        }

        if turn.activity_touched
            && turn
                .state
                .last_activity_secs
                .saturating_sub(turn.state.last_persisted_activity_secs)
                >= ACTIVITY_SAVE_THROTTLE_SECS
        {
            turn.dirty = true;
        }

        if turn.dirty {
            turn.state.last_persisted_activity_secs = turn.state.last_activity_secs;
            let _ = turn.state.save();
        }

        if turn.status_dirty {
            self.refresh_status_bar(&turn.state, &turn.settings);
        }

        if turn.ui_dirty {
            self.push_ui_state(&turn.state, &turn.settings, turn.ui_target);
        }

        result
    }

    fn ensure_hook_watch(&mut self, turn: &mut Turn, ctx: &Invocation) {
        let Some(project) = ctx.project() else {
            return;
        };
        let Ok(root) = project.root() else {
            return;
        };

        if !turn.settings.hook_enabled || !turn.settings.enabled {
            let removed_mem = self.watched_projects.remove(&root);
            let removed_state = turn.state.watched_project_roots.iter().any(|r| r == &root);
            if removed_state {
                turn.state.watched_project_roots.retain(|r| r != &root);
                turn.dirty = true;
            }
            if removed_mem || removed_state || turn.watch_dirty {
                let _ = host::watch_paths(&[]);
            }
            return;
        }

        let already_watched = self.watched_projects.contains(&root)
            || turn.state.watched_project_roots.iter().any(|r| r == &root);
        if !turn.watch_dirty && already_watched {
            self.watched_projects.insert(root.clone());
            if !turn.state.watched_project_roots.iter().any(|r| r == &root) {
                turn.state.watched_project_roots.push(root);
                turn.dirty = true;
            }
            return;
        }

        self.assets.ensure_loaded_from_cache();
        let Some(dir) = self.assets.plugin_dir() else {
            return;
        };
        let Some(hook_file) = hooks::ensure_hook_files(dir) else {
            return;
        };
        if host::watch_paths(&[hook_file.as_str()]).is_ok() {
            self.watched_projects.insert(root.clone());
            if !turn.state.watched_project_roots.iter().any(|r| r == &root) {
                turn.state.watched_project_roots.push(root);
                turn.dirty = true;
            }
        }
    }

    fn maybe_run_pending_startup(&mut self, turn: &mut Turn) {
        if !turn.state.pending_startup_greeting {
            return;
        }
        turn.state.pending_startup_greeting = false;
        turn.dirty = true;
        if !turn.settings.enabled || !turn.settings.event_startup {
            return;
        }
        turn.state.last_greeting_secs = now_secs();
        self.trigger_event(
            turn,
            UserEvent {
                event_type: UserEventType::Startup,
                category: UserEventCategory::Neutral,
                name: "Startup Greeting".into(),
                detail: None,
            },
            None,
            false,
        );
    }

    fn touch_activity(&mut self, turn: &mut Turn, now: u64) {
        turn.state.last_activity_secs = now;
        turn.activity_touched = true;

        if turn.state.is_idle {
            turn.state.is_idle = false;
            turn.dirty = true;
            let mut rng = Rng::from_clock();
            emotion::derive_emotion(
                &mut turn.state.emotional_state,
                UserEvent {
                    event_type: UserEventType::Return,
                    category: UserEventCategory::Neutral,
                    name: "Returned to IDE".into(),
                    detail: None,
                },
                &turn.settings,
                &mut rng,
            );
            turn.status_dirty = true;
            turn.mark_ui(None);
        }

        if turn.state.active_focus_loss && now >= turn.state.active_invulnerable_until_secs {
            let _ = host::post_view_message(OVERLAY_VIEW_ID, r#"{"type":"activity"}"#);
        }
    }

    fn maybe_run_throttled_wall_clock(&mut self, turn: &mut Turn, now: u64) {
        if now.saturating_sub(self.last_wall_clock_check_secs) >= WALL_CLOCK_CHECK_THROTTLE_SECS {
            self.last_wall_clock_check_secs = now;
            self.maybe_run_wall_clock_ticks(turn, now);
        }
    }

    fn record_activity(&mut self, turn: &mut Turn) {
        let now = now_secs();
        self.touch_activity(turn, now);
        self.maybe_run_throttled_wall_clock(turn, now);
    }

    fn handle_problems_changed(&mut self, turn: &mut Turn, ctx: &Invocation) {
        if !turn.settings.enabled || !turn.settings.event_diagnostics {
            return;
        }
        let Ok(files) = host::problems(None) else {
            return;
        };

        let project_root = ctx
            .project()
            .and_then(|p| p.root().ok())
            .or_else(|| turn.project_root.clone());

        let error_count: u32 = files
            .iter()
            .filter(|f| match project_root.as_deref() {
                Some(root) => path_is_under(&f.path, root),
                None => true,
            })
            .flat_map(|f| f.diagnostics.iter())
            .filter(|d| d.severity == Severity::Error)
            .count() as u32;

        let root_key = project_root.unwrap_or_else(|| "__global__".into());
        let Some(prev) = turn.state.last_error_counts.get(&root_key).copied() else {
            // Baseline first observation for this root without firing an initial alert.
            turn.state.last_error_counts.insert(root_key, error_count);
            turn.dirty = true;
            return;
        };

        if error_count != prev {
            turn.state.last_error_counts.insert(root_key, error_count);
            turn.dirty = true;
        }

        let now = now_secs();
        let cooldown = u64::from(turn.settings.diagnostics_cooldown_seconds);
        let ready = now.saturating_sub(turn.state.last_diag_event_secs) >= cooldown;

        if error_count > prev && ready {
            turn.state.last_diag_event_secs = now;
            turn.dirty = true;
            self.trigger_event(
                turn,
                UserEvent {
                    event_type: UserEventType::Diagnostics,
                    category: UserEventCategory::Negative,
                    name: "Project Errors Detected".into(),
                    detail: Some(format!("{error_count} error(s)")),
                },
                None,
                false,
            );
        } else if prev > 0 && error_count == 0 && ready {
            turn.state.last_diag_event_secs = now;
            turn.dirty = true;
            self.trigger_event(
                turn,
                UserEvent {
                    event_type: UserEventType::Diagnostics,
                    category: UserEventCategory::Positive,
                    name: "Errors Cleared".into(),
                    detail: Some("0 errors".into()),
                },
                None,
                false,
            );
        }
    }

    fn handle_watched_files(
        &mut self,
        turn: &mut Turn,
        batch: &openidea_plugin::FilesChanged,
        ctx: &Invocation,
    ) {
        if !turn.settings.enabled || !turn.settings.hook_enabled {
            return;
        }
        self.assets.ensure_loaded_from_cache();
        let Some(dir) = self.assets.plugin_dir() else {
            return;
        };
        let target_file = hooks::hook_file_path(dir);
        let touches_hook = batch.created.iter().chain(batch.modified.iter()).any(|p| {
            p == &target_file
                || p.ends_with("/hook_event.json")
                || p.ends_with("\\hook_event.json")
        });
        if !touches_hook {
            return;
        }

        let payloads = hooks::read_hook_payloads(dir);
        if payloads.is_empty() {
            return;
        }

        let project_root = batch
            .project
            .clone()
            .or_else(|| ctx.project().and_then(|p| p.root().ok()));

        let now = now_secs();
        let cooldown = u64::from(turn.settings.hook_cooldown_seconds);

        for payload in payloads {
            if let Some(ref id) = payload.id {
                if turn.state.is_hook_id_seen(id) {
                    continue;
                }
            }

            if turn.settings.hook_match_workspace
                && !hooks::workspace_matches(payload.cwd.as_deref(), project_root.as_deref())
            {
                // Leave ID unseen so the owning window can claim it.
                continue;
            }

            if let Some(id) = payload.id.clone() {
                turn.state.record_seen_hook_id(id);
                turn.dirty = true;
            }

            let Some(action) =
                hooks::evaluate_hook_event(&payload, &turn.settings, project_root.as_deref())
            else {
                continue;
            };

            if cooldown > 0 && now.saturating_sub(turn.state.last_hook_event_secs) < cooldown {
                break;
            }

            turn.state.last_hook_event_secs = now;
            turn.dirty = true;
            self.trigger_event(turn, action.user_event, action.explicit_category, false);
            break;
        }
    }

    fn maybe_run_wall_clock_ticks(&mut self, turn: &mut Turn, now: u64) {
        if now.saturating_sub(turn.state.last_cooldown_secs) >= COOLDOWN_INTERVAL_SECS {
            turn.state.last_cooldown_secs = now;
            turn.dirty = true;
            let mut rng = Rng::from_clock();
            if emotion::cool_down(&mut turn.state.emotional_state, &turn.settings, &mut rng) {
                turn.status_dirty = true;
                turn.mark_ui(None);
            }
        }

        if !turn.settings.enabled {
            return;
        }

        if turn.settings.event_silence && !turn.state.is_idle {
            let silence_secs = u64::from(turn.settings.silence_timeout_minutes).saturating_mul(60);
            if now.saturating_sub(turn.state.last_meme_secs) >= silence_secs {
                // Advance last_meme_secs before trigger_event so Discreet Mode or fetch failure
                // never retries every 60s tick.
                turn.state.last_meme_secs = now;
                turn.dirty = true;
                self.trigger_event(
                    turn,
                    UserEvent {
                        event_type: UserEventType::Silence,
                        category: UserEventCategory::Neutral,
                        name: "Silence Breaker".into(),
                        detail: None,
                    },
                    None,
                    false,
                );
            }
        }
    }

    fn handle_scheduled(&mut self, turn: &mut Turn) {
        let now = now_secs();

        if turn.settings.enabled && turn.settings.event_idle {
            let idle_secs = u64::from(turn.settings.idle_timeout_minutes).saturating_mul(60);
            if !turn.state.is_idle && now.saturating_sub(turn.state.last_activity_secs) >= idle_secs
            {
                turn.state.is_idle = true;
                turn.state.last_activity_secs = now;
                turn.dirty = true;
                // Run cooldown check while skipping Silence Breaker (is_idle is now true).
                self.maybe_run_wall_clock_ticks(turn, now);
                self.trigger_event(
                    turn,
                    UserEvent {
                        event_type: UserEventType::Idle,
                        category: UserEventCategory::Neutral,
                        name: "Idle".into(),
                        detail: None,
                    },
                    None,
                    false,
                );
                return;
            }
        }

        self.maybe_run_wall_clock_ticks(turn, now);
    }

    fn trigger_event(
        &mut self,
        turn: &mut Turn,
        event: UserEvent,
        explicit_category: Option<MemeAssetCategory>,
        force_show: bool,
    ) {
        if !turn.settings.enabled && !force_show {
            return;
        }

        let mut rng = Rng::from_clock();
        let event_type = event.event_type;
        emotion::derive_emotion(
            &mut turn.state.emotional_state,
            event.clone(),
            &turn.settings,
            &mut rng,
        );
        let mood = turn.state.emotional_state.mood;
        turn.dirty = true;
        turn.status_dirty = true;
        turn.mark_ui(None);

        if event_type == UserEventType::Return {
            return;
        }

        let categories = match explicit_category {
            Some(cat) => vec![cat],
            None => emotion::resolve_categories(&event, mood, &mut rng),
        };
        if categories.is_empty() {
            return;
        }

        let is_idle = event_type == UserEventType::Idle;
        let is_startup = event_type == UserEventType::Startup;
        let overrides = DisplayOverrides {
            anchor: Some(if is_idle {
                turn.settings.idle_position
            } else {
                turn.settings.position
            }),
            dismissal_mode: Some(if is_idle {
                DismissalMode::FocusLoss
            } else if is_startup {
                DismissalMode::Timed
            } else {
                turn.settings.dismissal_mode
            }),
            force_show,
        };

        self.show_from_categories(turn, Some(&categories), mood, overrides);
    }

    fn action_show_random(&mut self, turn: &mut Turn, anchor: Option<NotificationAnchor>) -> bool {
        let mood = turn.state.emotional_state.mood;
        self.show_from_categories(
            turn,
            None,
            mood,
            DisplayOverrides {
                anchor,
                dismissal_mode: None,
                force_show: true,
            },
        )
    }

    fn action_preview_category(
        &mut self,
        turn: &mut Turn,
        category: MemeAssetCategory,
        anchor: Option<NotificationAnchor>,
    ) -> bool {
        let mood = turn.state.emotional_state.mood;
        self.show_from_categories(
            turn,
            Some(&[category]),
            mood,
            DisplayOverrides {
                anchor,
                dismissal_mode: None,
                force_show: true,
            },
        )
    }

    fn action_show_previous(&mut self, turn: &mut Turn) -> bool {
        let Some(summary) = turn.state.last_meme.clone() else {
            host::notify(
                NotificationLevel::Info,
                "AMII",
                "No previous meme to replay yet.",
            );
            return false;
        };

        let mood = summary.mood;
        if self.load_and_dispatch_media(
            turn,
            MediaSource::Replay(&summary),
            mood,
            DisplayOverrides {
                force_show: true,
                ..Default::default()
            },
        ) {
            true
        } else {
            host::notify(
                NotificationLevel::Warning,
                "AMII",
                "Could not load the previous meme asset.",
            );
            false
        }
    }

    fn action_clear_memes(&mut self, turn: &mut Turn) {
        self.pending_overlay_json = None;
        self.pending_overlay_meme_id = None;
        turn.state.active_meme_id = None;
        turn.state.active_focus_loss = false;
        turn.state.active_invulnerable_until_secs = 0;
        turn.dirty = true;
        let _ = host::post_view_message(OVERLAY_VIEW_ID, r#"{"type":"clear"}"#);
        host::remove_context("showing");
    }

    fn action_relax(&mut self, turn: &mut Turn) {
        emotion::reset(&mut turn.state.emotional_state);
        turn.dirty = true;
        turn.status_dirty = true;
        turn.mark_ui(None);
        host::notify(
            NotificationLevel::Info,
            "AMII",
            "😌 MIKU took a chill pill and is feeling calm again.",
        );
    }

    fn action_sync_assets(&mut self, turn: &mut Turn) -> String {
        self.last_catalog_sync_attempt_secs = now_secs();
        let res = self.assets.sync_catalog_with_task_result(true);
        turn.mark_ui(None);
        if res.cancelled {
            let msg = "Asset catalog sync cancelled.".to_owned();
            host::notify(NotificationLevel::Info, "AMII", &msg);
            return msg;
        }
        if !res.online_ok {
            let msg = format!(
                "Could not reach AMII server; using {} cached visuals, {} sounds, and {} custom assets.",
                res.stats.visuals, res.stats.audibles, res.stats.custom
            );
            host::notify(NotificationLevel::Warning, "AMII", &msg);
            return msg;
        }
        let msg = format!(
            "Synced {} visuals, {} sounds, and {} custom assets.",
            res.stats.visuals, res.stats.audibles, res.stats.custom
        );
        host::notify(NotificationLevel::Info, "AMII", &msg);
        msg
    }

    fn action_rescan_custom(&mut self, turn: &mut Turn) -> String {
        self.assets.ensure_loaded_from_cache();
        let count = self.assets.rescan_custom_assets();
        turn.mark_ui(None);
        let msg = format!("Found {count} custom asset(s).");
        host::notify(NotificationLevel::Info, "AMII", &msg);
        msg
    }

    fn action_update_setting(
        &mut self,
        turn: &mut Turn,
        key: &str,
        value: serde_json::Value,
        view_id: Option<&'static str>,
    ) -> bool {
        if !turn.state.overrides.set_value(key, &value) {
            turn.mark_ui(view_id);
            return false;
        }
        self.reload_settings(turn);
        turn.dirty = true;
        turn.status_dirty = true;
        turn.mark_ui(None);
        if matches!(key, "enabled" | "hookEnabled") {
            turn.watch_dirty = true;
            if turn.settings.hook_enabled && (key == "hookEnabled" || turn.settings.enabled) {
                self.assets.ensure_loaded_from_cache();
                if let Some(dir) = self
                    .assets
                    .plugin_dir()
                    .map(str::to_owned)
                    .or_else(|| host::fs::plugin_dir().ok())
                {
                    let _ = hooks::ensure_hook_files(&dir);
                }
            }
        }
        if key == "discreetMode" && turn.settings.discreet_mode {
            self.action_clear_memes(turn);
        }
        true
    }

    fn action_reset_overrides(&mut self, turn: &mut Turn) {
        if !turn.state.overrides.is_empty() {
            turn.state.overrides.clear();
            turn.dirty = true;
        }
        self.reload_settings(turn);
        turn.status_dirty = true;
        turn.watch_dirty = true;
        turn.mark_ui(None);
        if turn.settings.discreet_mode {
            self.action_clear_memes(turn);
        }
    }

    fn action_test_hook(&mut self, turn: &mut Turn) -> Option<String> {
        let test_command = turn
            .settings
            .hook_command_whitelist
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("cargo test")
            .to_owned();
        let payload = HookEventPayload {
            id: Some(format!("test-{}", now_secs())),
            source: Some("cli".into()),
            event: Some("command".into()),
            command: Some(test_command),
            passed: Some(true),
            title: Some("Test Hook Celebration".into()),
            ..Default::default()
        };
        if let Some(action) = hooks::evaluate_hook_event(&payload, &turn.settings, None) {
            self.trigger_event(turn, action.user_event, action.explicit_category, true);
            Some("Triggered whitelisted test-pass hook celebration.".into())
        } else {
            host::notify(
                NotificationLevel::Info,
                "AMII",
                "Hooks or test-pass are disabled in AMII settings.",
            );
            None
        }
    }

    fn handle_overlay_message(&mut self, turn: &mut Turn, raw: &str) {
        let Ok(msg) = serde_json::from_str::<OverlayIncoming>(raw) else {
            return;
        };
        match msg {
            OverlayIncoming::Ready => {
                if let Some(ref json) = self.pending_overlay_json {
                    let _ = host::post_view_message(OVERLAY_VIEW_ID, json);
                } else if let Some(active_id) = turn.state.active_meme_id.clone() {
                    self.assets.ensure_loaded_from_cache();
                    let reconstructed = turn.state.last_meme.as_ref().and_then(|summary| {
                        let image_data_url = self.assets.load_cached_visual_only_bounded(
                            summary.cached_file.as_deref(),
                            &summary.source_path,
                            summary.is_custom,
                            &summary.mime_type,
                            MAX_PAYLOAD_BUDGET_BYTES,
                        )?;
                        let (fits, _) = fits_message_budget(&image_data_url, None);
                        if !fits {
                            return None;
                        }
                        let mut payload = build_overlay_payload(
                            &turn.settings,
                            image_data_url,
                            summary.alt.clone(),
                            summary.characters.clone(),
                            summary.anime.clone(),
                            summary.category_label.clone(),
                            summary.mood,
                            None,
                            None,
                            DisplayOverrides {
                                dismissal_mode: Some(if turn.state.active_focus_loss {
                                    DismissalMode::FocusLoss
                                } else {
                                    turn.settings.dismissal_mode
                                }),
                                ..Default::default()
                            },
                        );
                        payload.meme_id = active_id.clone();
                        serde_json::to_string(&payload).ok()
                    });

                    if let Some(json) = reconstructed {
                        self.pending_overlay_meme_id = Some(active_id);
                        self.pending_overlay_json = Some(json.clone());
                        let _ = host::set_context("showing", ContextValue::Flag(true));
                        let _ = host::post_view_message(OVERLAY_VIEW_ID, &json);
                    } else {
                        turn.state.active_meme_id = None;
                        turn.state.active_focus_loss = false;
                        turn.state.active_invulnerable_until_secs = 0;
                        turn.dirty = true;
                        host::remove_context("showing");
                    }
                } else {
                    turn.state.active_meme_id = None;
                    turn.state.active_focus_loss = false;
                    turn.state.active_invulnerable_until_secs = 0;
                    turn.dirty = true;
                    host::remove_context("showing");
                }
            }
            OverlayIncoming::Pinned { meme_id } => {
                if turn.state.active_meme_id.as_deref() == Some(meme_id.as_str()) {
                    turn.state.active_focus_loss = true;
                    turn.state.active_invulnerable_until_secs = now_secs().saturating_add(1);
                    turn.dirty = true;
                }
            }
            OverlayIncoming::Dismissed { meme_id } => {
                let matches_active = turn.state.active_meme_id.is_none()
                    || turn.state.active_meme_id.as_deref() == Some(meme_id.as_str());
                if matches_active {
                    if self.pending_overlay_meme_id.as_deref() == Some(meme_id.as_str()) {
                        self.pending_overlay_json = None;
                        self.pending_overlay_meme_id = None;
                    }
                    turn.state.active_meme_id = None;
                    turn.state.active_focus_loss = false;
                    turn.state.active_invulnerable_until_secs = 0;
                    turn.dirty = true;
                    host::remove_context("showing");
                }
            }
        }
    }

    fn handle_panel_message(&mut self, view_id: &'static str, turn: &mut Turn, raw: &str) {
        let Ok(msg) = serde_json::from_str::<PanelIncoming>(raw) else {
            return;
        };
        self.assets.ensure_loaded_from_cache();

        match msg {
            PanelIncoming::Ready => {
                if turn.settings.hook_enabled {
                    if let Some(dir) = self.assets.plugin_dir() {
                        let _ = hooks::ensure_hook_files(dir);
                    }
                }
                turn.mark_ui(Some(view_id));
                self.maybe_run_pending_startup(turn);
            }
            PanelIncoming::SetPosition { anchor } => {
                self.action_update_setting(
                    turn,
                    "position",
                    serde_json::Value::String(anchor),
                    Some(view_id),
                );
            }
            PanelIncoming::SetIdlePosition { anchor } => {
                self.action_update_setting(
                    turn,
                    "idlePosition",
                    serde_json::Value::String(anchor),
                    Some(view_id),
                );
            }
            PanelIncoming::UpdateSetting { key, value } => {
                self.action_update_setting(turn, &key, value, Some(view_id));
            }
            PanelIncoming::RandomMeme => {
                if !self.action_show_random(turn, None) {
                    host::notify(
                        NotificationLevel::Warning,
                        "AMII",
                        "No matching meme found. Try syncing assets or adjusting filters.",
                    );
                }
            }
            PanelIncoming::PreviousMeme => {
                self.action_show_previous(turn);
            }
            PanelIncoming::ClearMeme => {
                self.action_clear_memes(turn);
            }
            PanelIncoming::RelaxMiku => {
                self.action_relax(turn);
            }
            PanelIncoming::SyncAssets => {
                self.action_sync_assets(turn);
            }
            PanelIncoming::RescanCustom => {
                self.action_rescan_custom(turn);
            }
            PanelIncoming::OpenDashboard => {
                let _ = host::reveal_view(DASHBOARD_DIALOG_ID);
            }
            PanelIncoming::TestMeme { category, anchor } => {
                let parsed_anchor = anchor.as_deref().and_then(NotificationAnchor::parse);
                if let Some(cat) = category.and_then(MemeAssetCategory::from_u8) {
                    self.action_preview_category(turn, cat, parsed_anchor);
                } else {
                    self.action_show_random(turn, parsed_anchor);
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
                        turn.mark_ui(None);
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
                    if turn
                        .state
                        .last_meme
                        .as_ref()
                        .is_some_and(|m| m.asset_id == id)
                    {
                        turn.state.last_meme = None;
                        turn.dirty = true;
                    }
                    turn.mark_ui(None);
                }
            }
            PanelIncoming::TestHook => {
                self.action_test_hook(turn);
            }
            PanelIncoming::ResetOverrides => {
                self.action_reset_overrides(turn);
            }
        }
    }

    fn show_from_categories(
        &mut self,
        turn: &mut Turn,
        categories: Option<&[MemeAssetCategory]>,
        mood: Mood,
        overrides: DisplayOverrides,
    ) -> bool {
        if turn.settings.discreet_mode && !overrides.force_show {
            return false;
        }

        if turn.settings.minimal_mode && !overrides.force_show {
            turn.state.last_meme_secs = now_secs();
            turn.dirty = true;
            turn.mark_ui(None);
            host::notify(
                NotificationLevel::Info,
                "AMII",
                &format!("{} MIKU reacted ({})", mood.emoji(), mood.label()),
            );
            return true;
        }

        self.load_and_dispatch_media(
            turn,
            MediaSource::Categories { categories, mood },
            mood,
            overrides,
        )
    }

    fn load_and_dispatch_media(
        &mut self,
        turn: &mut Turn,
        source: MediaSource<'_>,
        mood: Mood,
        overrides: DisplayOverrides,
    ) -> bool {
        self.assets.ensure_loaded_from_cache();

        match source {
            MediaSource::Replay(summary) => {
                let cached_preview = self.assets.load_cached_visual_only(
                    summary.cached_file.as_deref(),
                    &summary.source_path,
                    summary.is_custom,
                    &summary.mime_type,
                );
                let need_audio_fetch = turn.settings.sound_enabled
                    && !self.assets.is_audio_cached(summary.audio_id.as_deref());
                let task = if cached_preview.is_none() || need_audio_fetch {
                    Some(host::begin_task("AMII: Loading meme", true))
                } else {
                    None
                };

                if task.as_ref().is_some_and(Task::is_cancelled) {
                    drop(task);
                    return false;
                }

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
                    return false;
                };

                if task.as_ref().is_some_and(Task::is_cancelled) {
                    drop(task);
                    return false;
                }

                let audio = if turn.settings.sound_enabled {
                    self.assets
                        .load_audio_base64(summary.audio_id.as_deref(), task.as_ref())
                } else {
                    None
                };
                if task.as_ref().is_some_and(Task::is_cancelled) {
                    drop(task);
                    return false;
                }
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

                let payload = build_overlay_payload(
                    &turn.settings,
                    image_data_url,
                    summary.alt.clone(),
                    summary.characters.clone(),
                    summary.anime.clone(),
                    summary.category_label.clone(),
                    mood,
                    audio_base64,
                    audio_mime_type,
                    overrides,
                );
                self.dispatch_payload(turn, payload);
                true
            }
            MediaSource::Categories { categories, mood } => {
                if !self.assets.is_catalog_fresh() && !turn.settings.only_custom_assets {
                    let now = now_secs();
                    if now.saturating_sub(self.last_catalog_sync_attempt_secs)
                        >= CATALOG_SYNC_RETRY_BACKOFF_SECS
                    {
                        self.last_catalog_sync_attempt_secs = now;
                        let res = self.assets.sync_catalog_with_task_result(false);
                        if res.cancelled {
                            return false;
                        }
                    }
                }

                let mut rng = Rng::from_clock();
                let mut excluded = HashSet::new();
                let mut task: Option<Task> = None;

                for _attempt in 0..5 {
                    if task.as_ref().is_some_and(Task::is_cancelled) {
                        break;
                    }

                    let Some(asset) = self.assets.pick_random_asset(
                        categories,
                        &turn.settings,
                        &turn.state.recent_ids,
                        &excluded,
                        &mut rng,
                    ) else {
                        break;
                    };

                    let need_visual = !self.assets.is_visual_cached(&asset);
                    let need_audio = turn.settings.sound_enabled
                        && !self.assets.is_audio_cached(asset.audio_id.as_deref());
                    if (need_visual || need_audio) && task.is_none() {
                        task = Some(host::begin_task("AMII: Loading meme", true));
                    }

                    if task.as_ref().is_some_and(Task::is_cancelled) {
                        break;
                    }

                    let Some((image_data_url, cached_file, mime_type)) =
                        self.assets.load_visual_data_url(&asset, task.as_ref())
                    else {
                        if need_visual || task.as_ref().is_some_and(Task::is_cancelled) {
                            break;
                        }
                        excluded.insert(asset.id);
                        continue;
                    };

                    if task.as_ref().is_some_and(Task::is_cancelled) {
                        break;
                    }

                    let audio = if turn.settings.sound_enabled {
                        self.assets
                            .load_audio_base64(asset.audio_id.as_deref(), task.as_ref())
                    } else {
                        None
                    };

                    if task.as_ref().is_some_and(Task::is_cancelled) {
                        break;
                    }

                    let (fits, include_audio) = fits_message_budget(
                        &image_data_url,
                        audio.as_ref().map(|a| a.0.as_str()),
                    );
                    if !fits {
                        excluded.insert(asset.id);
                        continue;
                    }

                    let (audio_base64, audio_mime_type) = match (include_audio, audio) {
                        (true, Some((b64, mime))) => (Some(b64), Some(mime)),
                        _ => (None, None),
                    };

                    let category_label = pick_category_label(categories, &asset);
                    turn.state.push_recent(&asset.id);
                    turn.state.last_meme = Some(MemeSummary {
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

                    let payload = build_overlay_payload(
                        &turn.settings,
                        image_data_url,
                        asset.alt,
                        asset.character_names,
                        asset.anime_names,
                        category_label,
                        mood,
                        audio_base64,
                        audio_mime_type,
                        overrides,
                    );
                    drop(task);
                    self.dispatch_payload(turn, payload);
                    return true;
                }

                drop(task);
                false
            }
        }
    }

    fn dispatch_payload(&mut self, turn: &mut Turn, payload: OverlayShowPayload) {
        let now = now_secs();
        turn.state.last_meme_secs = now;
        turn.state.active_meme_id = Some(payload.meme_id.clone());
        turn.state.active_focus_loss = payload.dismissal_mode == DismissalMode::FocusLoss;
        turn.state.active_invulnerable_until_secs =
            now.saturating_add(u64::from(turn.settings.invulnerability_duration_seconds));
        turn.dirty = true;
        turn.mark_ui(None);

        let Ok(json) = serde_json::to_string(&payload) else {
            return;
        };
        self.pending_overlay_meme_id = Some(payload.meme_id);
        self.pending_overlay_json = Some(json.clone());

        let _ = host::set_context("showing", ContextValue::Flag(true));
        let _ = host::post_view_message(OVERLAY_VIEW_ID, &json);
    }

    fn refresh_status_bar(&self, state: &PersistedState, settings: &Settings) {
        if !settings.enabled || !settings.show_mood_status_bar {
            host::remove_status_item(STATUS_ITEM_ID);
            return;
        }

        let mood = state.emotional_state.mood;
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

    fn push_ui_state(
        &mut self,
        state: &PersistedState,
        settings: &Settings,
        target_view: Option<&str>,
    ) {
        self.assets.ensure_loaded_from_cache();
        let last_meme = state.last_meme.as_ref().map(|m| {
            let preview_url = self.assets.load_cached_visual_only_bounded(
                m.cached_file.as_deref(),
                &m.source_path,
                m.is_custom,
                &m.mime_type,
                MAX_PREVIEW_RAW_BYTES,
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
        let hook_file_path = plugin_dir.map(hooks::hook_file_path);
        let hook_script_path = plugin_dir.map(hooks::hook_script_path);

        let mut payload = UiStatePayload {
            kind: "state",
            config: settings,
            stats: self.assets.stats(),
            mood: MoodStateDto {
                key: state.emotional_state.mood,
                emoji: state.emotional_state.mood.emoji(),
                label: state.emotional_state.mood.label(),
                positive_count: state.emotional_state.observed_positive_events,
                negative_count: state.emotional_state.observed_negative_events,
            },
            custom_assets: self.assets.custom_entries(),
            plugin_dir,
            hook_file_path,
            hook_script_path,
            last_meme,
        };

        let Ok(mut json) = serde_json::to_string(&payload) else {
            return;
        };
        if json.len() > MAX_UI_JSON_BYTES {
            if let Some(ref mut last) = payload.last_meme {
                last.image_data_url = None;
            }
            let Ok(re_json) = serde_json::to_string(&payload) else {
                return;
            };
            json = re_json;
        }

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

fn path_is_under(path: &str, root: &str) -> bool {
    !path.trim().is_empty()
        && !root.trim().is_empty()
        && hooks::workspace_matches(Some(path), Some(root))
}

#[allow(clippy::too_many_arguments)]
fn build_overlay_payload(
    settings: &Settings,
    image_data_url: String,
    alt: String,
    characters: Vec<String>,
    anime: Vec<String>,
    category_label: String,
    mood: Mood,
    audio_base64: Option<String>,
    audio_mime_type: Option<String>,
    overrides: DisplayOverrides,
) -> OverlayShowPayload {
    OverlayShowPayload {
        kind: "show".into(),
        meme_id: next_meme_id(),
        image_data_url,
        alt,
        characters,
        anime,
        category_label,
        mood,
        anchor: overrides.anchor.unwrap_or(settings.position),
        dismissal_mode: overrides.dismissal_mode.unwrap_or(settings.dismissal_mode),
        timed_duration_ms: settings.timed_duration_seconds * 1000,
        invulnerability_ms: settings.invulnerability_duration_seconds * 1000,
        cap_dimensions: settings.cap_dimensions,
        max_width: settings.max_width,
        max_height: settings.max_height,
        info_on_click: settings.info_on_click,
        audio_base64,
        audio_mime_type,
        volume: settings.sound_volume,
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

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{HttpResponse, mock::MockHost};

    fn install_mock_with_media() -> MockHost {
        let mock = MockHost::install().with_capabilities(&[
            "storage",
            "events",
            "events.input",
            "project.read",
            "net:amii.api.unthrottled.io",
            "net:amii.assets.unthrottled.io",
        ]);
        mock.on_fetch(|req| {
            if req.url.ends_with("/visuals") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: serde_json::to_vec(&vec![serde_json::json!({
                        "id": "v1",
                        "path": "celebration/rem.gif",
                        "alt": "Rem Spin",
                        "cat": [3, 4],
                        "char": []
                    })])
                    .unwrap(),
                });
            }
            if req.url.ends_with("/audible")
                || req.url.ends_with("/characters")
                || req.url.ends_with("/anime")
            {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"[]".to_vec(),
                });
            }
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: b"GIF89a-fake-gif-bytes".to_vec(),
            })
        });
        mock
    }

    fn load_persisted(mock: &MockHost) -> PersistedState {
        let raw = mock.storage().get(STATE_KEY).expect("state saved").clone();
        serde_json::from_str(&raw).expect("valid persisted state")
    }

    #[test]
    fn activate_is_offline_and_queues_startup_greeting() {
        let mock = install_mock_with_media();
        let mut session = Session::default();

        session.activate().unwrap();

        assert_eq!(mock.fetches(), 0);
        assert!(mock.subscriptions().contains(&EventKind::WatchedFilesChanged));
        assert!(mock.status_items().contains_key(STATUS_ITEM_ID));
        assert_eq!(mock.context_keys().get("showing"), None);
        assert!(load_persisted(&mock).pending_startup_greeting);
    }

    #[test]
    fn activity_timestamp_persists_with_throttle() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();

        // Seed an old timestamp (>15s ago) to verify normal activity persists.
        let mut seeded = load_persisted(&mock);
        let old = now_secs().saturating_sub(60);
        seeded.last_activity_secs = old;
        seeded.last_persisted_activity_secs = old;
        seeded.pending_startup_greeting = false;
        seeded.save().unwrap();

        session.handle_events(&[Event::FileSaved("a.rs".into())], &mock.invocation());
        let after_first = load_persisted(&mock);
        assert!(after_first.last_activity_secs > old);
        assert_eq!(
            after_first.last_persisted_activity_secs,
            after_first.last_activity_secs
        );

        // Next rapid event within throttle window keeps last_persisted_activity_secs unchanged.
        let mut pinned = after_first.clone();
        pinned.last_persisted_activity_secs = now_secs();
        pinned.save().unwrap();
        let before_writes = mock.storage().get(STATE_KEY).unwrap().clone();
        session.handle_events(&[Event::FileSaved("b.rs".into())], &mock.invocation());
        assert_eq!(mock.storage().get(STATE_KEY).unwrap(), &before_writes);
    }

    #[test]
    fn discreet_mode_tracks_and_persists_mood_without_showing_overlay() {
        let mock = install_mock_with_media();
        mock.set_setting("discreetMode", "true");
        mock.set_setting("eventStartup", "false");

        let mut session = Session::default();
        session.activate().unwrap();

        let dir = host::fs::plugin_dir().unwrap();
        let hook_path = hooks::hook_file_path(&dir);
        let payload = serde_json::json!({
            "id": "hook-discreet-1",
            "source": "claude",
            "event": "command",
            "command": "cargo test",
            "passed": true,
            "cwd": "/project"
        });
        host::fs::write_file(&hook_path, &payload.to_string()).unwrap();

        session.handle_events(
            &[Event::WatchedFilesChanged(openidea_plugin::FilesChanged {
                project: Some("/project".into()),
                generation: None,
                created: Vec::new(),
                modified: vec![hook_path],
                removed: Vec::new(),
            })],
            &mock.invocation(),
        );

        let state = load_persisted(&mock);
        assert_eq!(state.emotional_state.observed_positive_events, 1);
        assert!(matches!(
            state.emotional_state.mood,
            Mood::Excited | Mood::Happy
        ));
        assert_eq!(mock.context_keys().get("showing"), None);
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));
    }

    #[test]
    fn show_previous_overrides_discreet_mode() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();

        session
            .run_command("show-random", &mock.invocation(), None)
            .unwrap();
        assert!(mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));

        session
            .run_command("toggle-discreet", &mock.invocation(), None)
            .unwrap();
        let before_count = mock
            .view_messages()
            .iter()
            .filter(|(v, m)| v == OVERLAY_VIEW_ID && m.contains("\"show\""))
            .count();

        session
            .run_command("show-previous", &mock.invocation(), None)
            .unwrap();
        let after_count = mock
            .view_messages()
            .iter()
            .filter(|(v, m)| v == OVERLAY_VIEW_ID && m.contains("\"show\""))
            .count();
        assert_eq!(after_count, before_count + 1);
    }

    #[test]
    fn test_hook_is_consistent_across_command_and_panel() {
        let mock = install_mock_with_media();
        mock.set_setting("hookEnabled", "false");

        let mut session = Session::default();
        session.activate().unwrap();

        let res = session
            .run_command("test-hook", &mock.invocation(), None)
            .unwrap();
        assert!(res.is_none());
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));

        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(r#"{"type":"testHook"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));

        // Now enable hooks while discreetMode is true: manual test-hook should force-show.
        mock.set_setting("hookEnabled", "true");
        mock.set_setting("discreetMode", "true");
        session.handle_events(
            &[Event::Other {
                kind: "settings-changed".into(),
                data: r#"["hookEnabled","discreetMode"]"#.into(),
            }],
            &mock.invocation(),
        );
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(r#"{"type":"testHook"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();
        assert!(mock
            .view_messages()
            .iter()
            .any(|(v, m)| v == OVERLAY_VIEW_ID && m.contains("\"show\"")));
    }

    #[test]
    fn panel_ready_respects_disabled_startup_and_pushes_state() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();
        assert!(load_persisted(&mock).pending_startup_greeting);

        // User turns off startup greeting in settings before opening sidebar.
        mock.set_setting("eventStartup", "false");
        session.handle_events(
            &[Event::Other {
                kind: "settings-changed".into(),
                data: r#"["eventStartup"]"#.into(),
            }],
            &mock.invocation(),
        );
        session
            .handle_view_event(
                SIDEBAR_VIEW_ID,
                ViewEvent::Message(r#"{"type":"ready"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();

        assert!(!load_persisted(&mock).pending_startup_greeting);
        assert!(mock
            .view_messages()
            .iter()
            .any(|(v, m)| v == SIDEBAR_VIEW_ID && m.contains("\"type\":\"state\"")));
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));
    }

    #[test]
    fn overlay_lifecycle_ready_pinned_dismissed() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();

        session
            .run_command("show-random", &mock.invocation(), None)
            .unwrap();
        assert_eq!(
            mock.context_keys().get("showing"),
            Some(&ContextValue::Flag(true))
        );

        let meme_id = load_persisted(&mock).active_meme_id.expect("active meme id");

        // Mounting ready replays the pending payload.
        session
            .handle_view_event(
                OVERLAY_VIEW_ID,
                ViewEvent::Message(r#"{"type":"ready"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();
        let shows: usize = mock
            .view_messages()
            .iter()
            .filter(|(v, m)| v == OVERLAY_VIEW_ID && m.contains(&meme_id))
            .count();
        assert_eq!(shows, 2);

        // Pin converts active meme to focus-loss.
        let pin_msg = serde_json::json!({ "type": "pinned", "memeId": meme_id }).to_string();
        session
            .handle_view_event(
                OVERLAY_VIEW_ID,
                ViewEvent::Message(pin_msg),
                &mock.invocation(),
            )
            .unwrap();
        assert!(load_persisted(&mock).active_focus_loss);

        // Dismiss clears active state and removes `showing`.
        let dismiss_msg =
            serde_json::json!({ "type": "dismissed", "memeId": meme_id }).to_string();
        session
            .handle_view_event(
                OVERLAY_VIEW_ID,
                ViewEvent::Message(dismiss_msg),
                &mock.invocation(),
            )
            .unwrap();
        assert!(load_persisted(&mock).active_meme_id.is_none());
        assert_eq!(mock.context_keys().get("showing"), None);
    }

    #[test]
    fn fresh_install_with_startup_disabled_persists_initial_timestamps() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        mock.set_setting("hookEnabled", "true");

        let mut session = Session::default();
        session.activate().unwrap();

        let state = load_persisted(&mock);
        assert!(!state.pending_startup_greeting);
        assert!(state.last_activity_secs > 0);
        assert!(state.last_meme_secs > 0);
        assert!(state.last_cooldown_secs > 0);
        assert_eq!(state.last_persisted_activity_secs, state.last_activity_secs);

        let dir = host::fs::plugin_dir().unwrap();
        assert!(host::fs::stat(&hooks::hook_file_path(&dir)).is_ok());
        assert!(host::fs::stat(&hooks::hook_script_path(&dir)).is_ok());
    }

    #[test]
    fn enabling_hook_without_project_creates_hook_files() {
        let mock = install_mock_with_media();
        mock.set_project_root(None);
        mock.set_setting("hookEnabled", "false");
        mock.set_setting("eventStartup", "false");

        let mut session = Session::default();
        session.activate().unwrap();

        let dir = host::fs::plugin_dir().unwrap();
        assert!(host::fs::stat(&hooks::hook_file_path(&dir)).is_err());

        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(
                    r#"{"type":"updateSetting","key":"hookEnabled","value":true}"#.into(),
                ),
                &mock.invocation(),
            )
            .unwrap();

        assert!(host::fs::stat(&hooks::hook_file_path(&dir)).is_ok());
        assert!(host::fs::stat(&hooks::hook_script_path(&dir)).is_ok());
    }

    #[test]
    fn activate_clears_stale_overlay_state_and_removes_showing() {
        let mock = install_mock_with_media();
        host::set_context("showing", ContextValue::Flag(true)).unwrap();
        let mut stale = PersistedState::default();
        stale.active_meme_id = Some("meme-stale".into());
        stale.active_focus_loss = true;
        stale.active_invulnerable_until_secs = now_secs() + 500;
        stale.save().unwrap();

        let mut session = Session::default();
        session.activate().unwrap();

        let state = load_persisted(&mock);
        assert!(state.active_meme_id.is_none());
        assert!(!state.active_focus_loss);
        assert_eq!(state.active_invulnerable_until_secs, 0);
        assert_eq!(mock.context_keys().get("showing"), None);
    }

    #[test]
    fn overlay_ready_with_lost_pending_reconstructs_or_clears() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();

        session
            .run_command("show-random", &mock.invocation(), None)
            .unwrap();
        let active_id = load_persisted(&mock).active_meme_id.expect("active id");

        // Simulate 5-min idle reclaim dropping in-memory pending_overlay_json while state keeps active_meme_id.
        let mut reclaimed = Session::default();
        reclaimed
            .handle_view_event(
                OVERLAY_VIEW_ID,
                ViewEvent::Message(r#"{"type":"ready"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();

        let reconstructed_msgs: Vec<_> = mock
            .view_messages()
            .into_iter()
            .filter(|(v, m)| v == OVERLAY_VIEW_ID && m.contains(&active_id))
            .collect();
        assert_eq!(reconstructed_msgs.len(), 2);
        assert!(!reconstructed_msgs[1].1.contains("\"audioBase64\""));
        assert_eq!(
            mock.context_keys().get("showing"),
            Some(&ContextValue::Flag(true))
        );

        // When last_meme is absent (cannot reconstruct), Ready clears active state and removes `showing`.
        let mut broken = load_persisted(&mock);
        broken.last_meme = None;
        broken.active_focus_loss = true;
        broken.save().unwrap();

        let mut reclaimed_broken = Session::default();
        reclaimed_broken
            .handle_view_event(
                OVERLAY_VIEW_ID,
                ViewEvent::Message(r#"{"type":"ready"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();

        let after = load_persisted(&mock);
        assert!(after.active_meme_id.is_none());
        assert!(!after.active_focus_loss);
        assert_eq!(mock.context_keys().get("showing"), None);
    }

    #[test]
    fn silence_breaker_in_discreet_mode_advances_timestamp_without_looping() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        mock.set_setting("eventSilence", "true");
        mock.set_setting("silenceTimeoutMinutes", "5");
        mock.set_setting("discreetMode", "true");

        let mut session = Session::default();
        session.activate().unwrap();

        let mut seeded = load_persisted(&mock);
        let old = now_secs().saturating_sub(600);
        seeded.last_meme_secs = old;
        seeded.save().unwrap();

        session.handle_events(&[Event::Scheduled], &mock.invocation());
        let after_first = load_persisted(&mock);
        assert!(after_first.last_meme_secs > old);
        assert_eq!(after_first.emotional_state.previous_events.len(), 1);
        assert_eq!(
            after_first.emotional_state.previous_events[0].event_type,
            UserEventType::Silence
        );
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));

        // Second tick must not loop Silence Breaker again.
        session.handle_events(&[Event::Scheduled], &mock.invocation());
        let after_second = load_persisted(&mock);
        assert_eq!(after_second.emotional_state.previous_events.len(), 1);
    }

    #[test]
    fn wall_clock_cooldown_runs_during_active_coding() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");

        let mut session = Session::default();
        session.activate().unwrap();

        let mut seeded = load_persisted(&mock);
        seeded.emotional_state.mood = Mood::Shocked;
        seeded.emotional_state.observed_negative_events = 1;
        seeded.last_cooldown_secs = now_secs().saturating_sub(COOLDOWN_INTERVAL_SECS + 30);
        seeded.save().unwrap();

        session.handle_events(&[Event::FileSaved("main.rs".into())], &mock.invocation());

        let after = load_persisted(&mock);
        assert_eq!(after.emotional_state.observed_negative_events, 0);
        assert_eq!(after.emotional_state.mood, Mood::Calm);
        assert!(after.last_cooldown_secs > seeded.last_cooldown_secs);
    }

    #[test]
    fn push_ui_state_strips_preview_when_payload_exceeds_budget() {
        let mock = install_mock_with_media();
        let mut session = Session::default();
        session.activate().unwrap();

        // Import a 1.2 MB custom asset (under 2 MB raw preview cap) and pad whitelist over 7.5 MB.
        let dir = host::fs::plugin_dir().unwrap();
        let custom_path = format!("{dir}/custom_big.png");
        host::fs::write_bytes(&custom_path, &vec![b'A'; 1_200_000]).unwrap();

        let mut seeded = load_persisted(&mock);
        seeded.last_meme = Some(MemeSummary {
            asset_id: "custom-big".into(),
            source_path: custom_path,
            alt: "Big".into(),
            characters: Vec::new(),
            anime: Vec::new(),
            category_label: "Happy".into(),
            mood: Mood::Happy,
            is_custom: true,
            audio_id: None,
            cached_file: None,
            mime_type: "image/png".into(),
        });
        let filler = "x".repeat(60_000);
        seeded.overrides.hook_command_whitelist = Some(vec![filler; 110]);
        seeded.save().unwrap();

        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(r#"{"type":"ready"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();

        let (_, msg) = mock
            .view_messages()
            .into_iter()
            .rfind(|(v, _)| v == DASHBOARD_DIALOG_ID)
            .expect("dashboard state message");
        assert!(msg.len() <= MAX_UI_JSON_BYTES);
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert!(parsed["lastMeme"]["imageDataUrl"].is_null());
    }

    #[test]
    fn per_project_error_counts_baseline_and_project_closed_pruning() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        mock.set_setting("diagnosticsCooldownSeconds", "0");
        mock.set_setting("discreetMode", "true");
        mock.set_project_root(Some("/projA"));

        let mut session = Session::default();
        session.activate().unwrap();

        // Initial problems snapshot sets baseline without firing an error reaction.
        host::publish_diagnostics(
            "/projA/src/lib.rs",
            &[
                openidea_plugin::Diagnostic::new(
                    openidea_plugin::Range::default(),
                    Severity::Error,
                    "e1",
                ),
                openidea_plugin::Diagnostic::new(
                    openidea_plugin::Range::default(),
                    Severity::Error,
                    "e2",
                ),
            ],
        )
        .unwrap();
        // Unrelated project file should be filtered out for /projA.
        host::publish_diagnostics(
            "/projB/src/lib.rs",
            &[openidea_plugin::Diagnostic::new(
                openidea_plugin::Range::default(),
                Severity::Error,
                "other",
            )],
        )
        .unwrap();

        session.handle_events(
            &[Event::Other {
                kind: "problems-changed".into(),
                data: String::new(),
            }],
            &mock.invocation(),
        );
        let baseline = load_persisted(&mock);
        assert_eq!(baseline.last_error_counts.get("/projA"), Some(&2));
        assert_eq!(baseline.emotional_state.observed_negative_events, 0);

        // Increase /projA errors to 3 -> triggers negative diagnostics reaction.
        host::publish_diagnostics(
            "/projA/src/main.rs",
            &[openidea_plugin::Diagnostic::new(
                openidea_plugin::Range::default(),
                Severity::Error,
                "e3",
            )],
        )
        .unwrap();
        session.handle_events(
            &[Event::Other {
                kind: "problems-changed".into(),
                data: String::new(),
            }],
            &mock.invocation(),
        );
        let after_inc = load_persisted(&mock);
        assert_eq!(after_inc.last_error_counts.get("/projA"), Some(&3));
        assert_eq!(after_inc.emotional_state.observed_negative_events, 1);

        // ProjectClosed prunes /projA state.
        session.handle_events(&[Event::ProjectClosed("/projA".into())], &mock.invocation());
        let after_close = load_persisted(&mock);
        assert!(!after_close.last_error_counts.contains_key("/projA"));
    }

    #[test]
    fn hook_ring_buffer_claims_matching_workspace_and_preserves_other_window_ids() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        mock.set_setting("discreetMode", "true");
        mock.set_setting("hookCooldownSeconds", "0");
        mock.set_project_root(Some("/proj-a"));

        let mut session = Session::default();
        session.activate().unwrap();

        let dir = host::fs::plugin_dir().unwrap();
        let hook_path = hooks::hook_file_path(&dir);
        let batch_json = serde_json::json!([
            {
                "id": "hook-b-1",
                "source": "claude",
                "event": "command",
                "command": "cargo test",
                "passed": true,
                "cwd": "/proj-b"
            },
            {
                "id": "hook-a-1",
                "source": "claude",
                "event": "command",
                "command": "cargo test",
                "passed": true,
                "cwd": "/proj-a"
            }
        ]);
        host::fs::write_file(&hook_path, &batch_json.to_string()).unwrap();

        session.handle_events(
            &[Event::WatchedFilesChanged(openidea_plugin::FilesChanged {
                project: Some("/proj-a".into()),
                generation: None,
                created: Vec::new(),
                modified: vec![hook_path.clone()],
                removed: Vec::new(),
            })],
            &mock.invocation(),
        );

        let after_a = load_persisted(&mock);
        assert!(after_a.seen_hook_ids.contains(&"hook-a-1".to_owned()));
        assert!(!after_a.seen_hook_ids.contains(&"hook-b-1".to_owned()));
        assert_eq!(after_a.emotional_state.observed_positive_events, 1);

        // Now /proj-b window receives the watched event and claims hook-b-1.
        mock.set_project_root(Some("/proj-b"));
        session.handle_events(
            &[Event::WatchedFilesChanged(openidea_plugin::FilesChanged {
                project: Some("/proj-b".into()),
                generation: None,
                created: Vec::new(),
                modified: vec![hook_path],
                removed: Vec::new(),
            })],
            &mock.invocation(),
        );

        let after_b = load_persisted(&mock);
        assert!(after_b.seen_hook_ids.contains(&"hook-b-1".to_owned()));
        assert_eq!(after_b.emotional_state.observed_positive_events, 2);
    }

    #[test]
    fn reset_overrides_and_invalid_numeric_snapback() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        let mut session = Session::default();
        session.activate().unwrap();

        // Set a valid override first.
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(
                    r#"{"type":"updateSetting","key":"timedDurationSeconds","value":9}"#.into(),
                ),
                &mock.invocation(),
            )
            .unwrap();
        assert_eq!(
            load_persisted(&mock).overrides.timed_duration_seconds,
            Some(9)
        );

        let before_msgs = mock.view_messages().len();
        // Invalid numeric value must still post UI state back to DASHBOARD_DIALOG_ID to snap back.
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(
                    r#"{"type":"updateSetting","key":"timedDurationSeconds","value":"bad"}"#.into(),
                ),
                &mock.invocation(),
            )
            .unwrap();
        let snapback_msgs: Vec<_> = mock
            .view_messages()
            .into_iter()
            .skip(before_msgs)
            .filter(|(v, m)| v == DASHBOARD_DIALOG_ID && m.contains("\"timedDurationSeconds\":9"))
            .collect();
        assert_eq!(snapback_msgs.len(), 1);

        // ResetOverrides clears overrides and restores host default (4).
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(r#"{"type":"resetOverrides"}"#.into()),
                &mock.invocation(),
            )
            .unwrap();
        let after_reset = load_persisted(&mock);
        assert!(after_reset.overrides.is_empty());
        let (_, last_msg) = mock
            .view_messages()
            .into_iter()
            .rfind(|(v, _)| v == DASHBOARD_DIALOG_ID)
            .unwrap();
        assert!(last_msg.contains("\"timedDurationSeconds\":4"));
    }

    #[test]
    fn action_test_hook_uses_first_custom_whitelist_command() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        let mut session = Session::default();
        session.activate().unwrap();

        // Customize whitelist without "cargo test".
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(
                    r#"{"type":"updateSetting","key":"hookCommandWhitelist","value":["pytest","vitest"]}"#
                        .into(),
                ),
                &mock.invocation(),
            )
            .unwrap();

        let res = session
            .run_command("test-hook", &mock.invocation(), None)
            .unwrap();
        assert!(res.is_some());
        assert!(mock
            .view_messages()
            .iter()
            .any(|(v, m)| v == OVERLAY_VIEW_ID && m.contains("\"show\"")));
    }

    #[test]
    fn delete_custom_asset_clears_matching_last_meme() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        let mut session = Session::default();
        session.activate().unwrap();

        let b64 = STANDARD.encode(b"GIF89a-custom-bytes");
        let import_msg = serde_json::json!({
            "type": "importCustom",
            "fileName": "my_meme.gif",
            "dataBase64": b64,
            "category": 3,
            "isSuggestive": false
        })
        .to_string();
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(import_msg),
                &mock.invocation(),
            )
            .unwrap();

        let custom_id = session.assets.custom_entries()[0].id.clone();
        let mut seeded = load_persisted(&mock);
        seeded.last_meme = Some(MemeSummary {
            asset_id: custom_id.clone(),
            source_path: "my_meme.gif".into(),
            alt: "my meme".into(),
            characters: Vec::new(),
            anime: Vec::new(),
            category_label: "Celebration".into(),
            mood: Mood::Happy,
            is_custom: true,
            audio_id: None,
            cached_file: None,
            mime_type: "image/gif".into(),
        });
        seeded.save().unwrap();

        let del_msg = serde_json::json!({ "type": "deleteCustom", "id": custom_id }).to_string();
        session
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(del_msg),
                &mock.invocation(),
            )
            .unwrap();

        assert!(load_persisted(&mock).last_meme.is_none());
    }

    #[test]
    fn watched_project_roots_avoids_rewatch_after_reclaim_and_clears_on_disable() {
        let mock = install_mock_with_media();
        mock.set_setting("eventStartup", "false");
        mock.set_project_root(Some("/proj-watch"));

        let mut session = Session::default();
        session.activate().unwrap();
        session.handle_events(&[Event::FileSaved("a.rs".into())], &mock.invocation());

        let state = load_persisted(&mock);
        assert!(state.watched_project_roots.contains(&"/proj-watch".to_owned()));
        assert!(!mock.watched_paths().is_empty());

        // Simulate 5-min idle reclaim: new Session instance + activate(), clear mock watch spy
        // without touching persisted state, then confirm FileSaved does not re-call watch_paths.
        host::watch_paths(&[]).unwrap();
        assert!(mock.watched_paths().is_empty());
        let mut reclaimed = Session::default();
        reclaimed.activate().unwrap();
        reclaimed.handle_events(&[Event::FileSaved("b.rs".into())], &mock.invocation());
        assert!(mock.watched_paths().is_empty());

        // Seed a second watched project root and verify multi-window disable unwatching.
        let mut multi = load_persisted(&mock);
        multi.watched_project_roots.push("/proj-other".into());
        multi.save().unwrap();

        // Disabling hookEnabled clears watched_project_roots for current root and unwatches.
        reclaimed
            .handle_view_event(
                DASHBOARD_DIALOG_ID,
                ViewEvent::Message(
                    r#"{"type":"updateSetting","key":"hookEnabled","value":false}"#.into(),
                ),
                &mock.invocation(),
            )
            .unwrap();

        let after_disable = load_persisted(&mock);
        assert!(!after_disable
            .watched_project_roots
            .contains(&"/proj-watch".to_owned()));
        assert!(after_disable
            .watched_project_roots
            .contains(&"/proj-other".to_owned()));
        assert!(mock.watched_paths().is_empty());

        // Other window sees !hook_enabled and cleans up its root too.
        mock.set_project_root(Some("/proj-other"));
        reclaimed.handle_events(&[Event::FileSaved("c.rs".into())], &mock.invocation());
        let after_other = load_persisted(&mock);
        assert!(!after_other
            .watched_project_roots
            .contains(&"/proj-other".to_owned()));
    }

    #[test]
    fn seen_hook_ids_migrates_legacy_id_and_caps_at_32() {
        let _mock = install_mock_with_media();
        let mut legacy = PersistedState::default();
        legacy.last_hook_id = Some("legacy-hook-1".into());
        legacy.save().unwrap();

        let (loaded, existed) = PersistedState::load();
        assert!(existed);
        assert!(loaded.is_hook_id_seen("legacy-hook-1"));
        assert!(loaded.seen_hook_ids.contains(&"legacy-hook-1".to_owned()));

        let mut capped = loaded;
        for i in 0..40 {
            capped.record_seen_hook_id(format!("hook-{i}"));
        }
        assert_eq!(capped.seen_hook_ids.len(), MAX_SEEN_HOOK_IDS);
        assert!(!capped.is_hook_id_seen("legacy-hook-1"));
        assert!(capped.is_hook_id_seen("hook-39"));
    }

    #[test]
    fn offline_sync_warns_and_backs_off_retries() {
        let mock = MockHost::install().with_capabilities(&[
            "storage",
            "events",
            "project.read",
            "net:amii.api.unthrottled.io",
            "net:amii.assets.unthrottled.io",
        ]);
        mock.set_setting("eventStartup", "false");
        mock.on_fetch(|_| Err(Error::Failed("offline".into())));

        let mut session = Session::default();
        session.activate().unwrap();

        let msg = session
            .run_command("sync-assets", &mock.invocation(), None)
            .unwrap()
            .unwrap();
        assert!(msg.contains("Could not reach"));
        assert!(mock
            .notifications()
            .iter()
            .any(|n| n.level == NotificationLevel::Warning));

        let reqs_after_sync = mock.requests().len();
        assert_eq!(reqs_after_sync, 1);

        // Immediate show-random within 60s backoff must not re-attempt catalog sync.
        let _ = session.run_command("show-random", &mock.invocation(), None);
        // Only the 1 visual CDN attempt (which also fails offline and breaks immediately).
        assert_eq!(mock.requests().len(), reqs_after_sync + 1);
    }

    #[test]
    fn media_task_stops_immediately_on_transport_failure() {
        let mock = MockHost::install().with_capabilities(&[
            "storage",
            "events",
            "project.read",
            "net:amii.api.unthrottled.io",
            "net:amii.assets.unthrottled.io",
        ]);
        mock.set_setting("eventStartup", "false");
        mock.on_fetch(|req| {
            if req.url.ends_with("/visuals") {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: serde_json::to_vec(&vec![
                        serde_json::json!({"id": "v1", "path": "a/1.gif", "alt": "1", "cat": [3]}),
                        serde_json::json!({"id": "v2", "path": "a/2.gif", "alt": "2", "cat": [3]}),
                    ])
                    .unwrap(),
                });
            }
            if req.url.ends_with("/audible")
                || req.url.ends_with("/characters")
                || req.url.ends_with("/anime")
            {
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"[]".to_vec(),
                });
            }
            Err(Error::Failed("network down".into()))
        });

        let mut session = Session::default();
        session.activate().unwrap();
        session
            .run_command("show-random", &mock.invocation(), None)
            .unwrap();

        // 4 catalog fetches + 1 media fetch (stopped immediately on failure without retrying v2).
        assert_eq!(mock.requests().len(), 5);
        assert!(!mock.view_messages().iter().any(|(v, _)| v == OVERLAY_VIEW_ID));
    }
}
