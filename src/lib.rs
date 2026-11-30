//! AMII (Anime Meme IDE Integration) for OpenIDEA.
//!
//! Ported from `ani-memes/AMII` (Apache-2.0, Unthrottled) and `xirf/amii-vscode` (MIT).
//! Uses OpenIDEA API 1.18 `[[contributes.overlays]]` for native floating memes,
//! `[[contributes.views]]` for the MIKU sidebar, and `[[contributes.dialogs]]` for
//! the full Control Center.

mod assets;
mod emotion;
mod hooks;
mod miku;
mod settings;
mod state;
mod types;

use std::collections::HashSet;

use openidea_plugin::views::{Body, View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    Context, ContextValue, Error, Event, EventKind, Invocation, NotificationLevel, PickItem,
    Plugin, Severity, host, register_plugin,
};

use crate::miku::{
    DASHBOARD_DIALOG_ID, DisplayOverrides, MikuController, OVERLAY_VIEW_ID, SIDEBAR_VIEW_ID,
};
use crate::settings::Settings;
use crate::state::Store;
use crate::types::{
    MemeAssetCategory, Rng, UserEvent, UserEventCategory, UserEventType, now_secs,
};

const SELF_PREFIX: &str = "plugin.xirf.amii.";
const STARTUP_GREETING_COOLDOWN_SECS: u64 = 1800;
const COOLDOWN_INTERVAL_SECS: u64 = 300;
const VCS_COOLDOWN_SECS: u64 = 10;

#[derive(Default)]
pub struct AmiiPlugin {
    miku: MikuController,
    watched_projects: HashSet<String>,
}

impl Plugin for AmiiPlugin {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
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

        let mut store = Store::load();
        let settings = Settings::load(&store.overrides);

        // Never make network calls in `activate()`: OpenIDEA enforces a strict 5s limit
        // without an active Task handle. Load only local disk cache here and defer any
        // startup greeting (and initial catalog sync) to the first event/interaction.
        self.miku.assets.ensure_loaded_from_cache();
        self.miku.refresh_status_bar(&store, &settings);

        if store.active_meme_id.is_none() {
            let _ = host::set_context("showing", ContextValue::Flag(false));
        }

        let now = now_secs();
        let should_greet = settings.enabled
            && settings.event_startup
            && (store.last_greeting_secs == 0
                || now.saturating_sub(store.last_greeting_secs) >= STARTUP_GREETING_COOLDOWN_SECS);

        if should_greet {
            store.pending_startup_greeting = true;
        }
        let _ = store.save();

        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        let mut store = Store::load();
        let mut settings = Settings::load(&store.overrides);

        self.ensure_hook_watch(&settings, ctx);
        self.maybe_run_pending_startup(&mut store, &settings);

        for event in events {
            match event {
                Event::Other { kind, data } if kind == "settings-changed" => {
                    if let Ok(keys) = serde_json::from_str::<Vec<String>>(data) {
                        store.overrides.clear_keys(&keys);
                    }
                    settings = Settings::load(&store.overrides);
                    self.ensure_hook_watch(&settings, ctx);
                    if settings.discreet_mode {
                        self.miku.clear_memes(&mut store);
                    }
                    let _ = store.save();
                    self.miku.refresh_status_bar(&store, &settings);
                    self.miku.push_ui_state(&store, &settings, None);
                }
                Event::ProjectClosed(root) => {
                    self.watched_projects.remove(root);
                }
                Event::WatchedFilesChanged(batch) => {
                    self.handle_watched_files(&mut store, &settings, batch, ctx);
                }
                Event::Other { kind, .. } if kind == "problems-changed" => {
                    self.handle_problems_changed(&mut store, &settings);
                }
                Event::VcsChanged(_) => {
                    self.miku.notify_user_activity(&mut store, &settings);
                    let now = now_secs();
                    if settings.enabled
                        && settings.event_vcs
                        && now.saturating_sub(store.last_vcs_event_secs) >= VCS_COOLDOWN_SECS
                    {
                        store.last_vcs_event_secs = now;
                        self.miku.process_event(
                            &mut store,
                            &settings,
                            UserEvent {
                                event_type: UserEventType::Vcs,
                                category: UserEventCategory::Positive,
                                name: "VCS State Changed".into(),
                                detail: None,
                            },
                        );
                    }
                }
                Event::FileOpened(_) | Event::FileSaved(_) | Event::EditorFocused(_) => {
                    self.miku.notify_user_activity(&mut store, &settings);
                }
                Event::Other { kind, .. } if kind == "caret-moved" => {
                    self.miku.notify_user_activity(&mut store, &settings);
                }
                Event::ActionPerformed(action) => {
                    if !action.action.starts_with(SELF_PREFIX) {
                        self.miku.notify_user_activity(&mut store, &settings);
                    }
                }
                Event::Scheduled => {
                    self.handle_scheduled(&mut store, &settings);
                }
                _ => {}
            }
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let mut store = Store::load();
        let mut settings = Settings::load(&store.overrides);
        self.ensure_hook_watch(&settings, ctx);

        match id {
            "open-sidebar" => {
                self.maybe_run_pending_startup(&mut store, &settings);
                host::reveal_view(SIDEBAR_VIEW_ID)?;
                Ok(None)
            }
            "open-dashboard" => {
                host::reveal_view(DASHBOARD_DIALOG_ID)?;
                Ok(None)
            }
            "show-random" => {
                let ok = self.miku.show_random_meme(
                    &mut store,
                    &settings,
                    DisplayOverrides {
                        force_show: true,
                        ..Default::default()
                    },
                );
                if !ok {
                    host::notify(
                        NotificationLevel::Warning,
                        "AMII",
                        "No matching meme found. Try syncing assets or adjusting filters.",
                    );
                }
                Ok(None)
            }
            "show-previous" => {
                self.miku.show_previous_meme(&mut store, &settings);
                Ok(None)
            }
            "clear-memes" => {
                self.miku.clear_memes(&mut store);
                Ok(None)
            }
            "relax-miku" => {
                self.miku.relax(&mut store, &settings);
                Ok(None)
            }
            "toggle-discreet" => {
                let next = !settings.discreet_mode;
                store.overrides.discreet_mode = Some(next);
                settings = Settings::load(&store.overrides);
                if next {
                    self.miku.clear_memes(&mut store);
                }
                let _ = store.save();
                self.miku.refresh_status_bar(&store, &settings);
                self.miku.push_ui_state(&store, &settings, None);
                let msg = format!(
                    "Discreet Mode {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "toggle-minimal" => {
                let next = !settings.minimal_mode;
                store.overrides.minimal_mode = Some(next);
                settings = Settings::load(&store.overrides);
                let _ = store.save();
                self.miku.refresh_status_bar(&store, &settings);
                self.miku.push_ui_state(&store, &settings, None);
                let msg = format!(
                    "Minimal Mode {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "toggle-suggestive" => {
                let next = !settings.allow_suggestive;
                store.overrides.allow_suggestive = Some(next);
                settings = Settings::load(&store.overrides);
                let _ = store.save();
                self.miku.refresh_status_bar(&store, &settings);
                self.miku.push_ui_state(&store, &settings, None);
                let msg = format!(
                    "Suggestive Content {}.",
                    if next { "Enabled" } else { "Disabled" }
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "sync-assets" => {
                let stats = self.miku.assets.sync_catalog_with_task(true);
                self.miku.push_ui_state(&store, &settings, None);
                let msg = format!(
                    "Synced {} visuals, {} sounds, and {} custom assets.",
                    stats.visuals, stats.audibles, stats.custom
                );
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
            "rescan-custom" => {
                self.miku.assets.ensure_loaded_from_cache();
                let count = self.miku.assets.rescan_custom_assets();
                self.miku.push_ui_state(&store, &settings, None);
                let msg = format!("Found {count} custom asset(s).");
                host::notify(NotificationLevel::Info, "AMII", &msg);
                Ok(Some(msg))
            }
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
                    self.miku
                        .show_category_preview(&mut store, &settings, cat, None);
                }
                Ok(None)
            }
            "test-hook" => {
                let payload = hooks::HookEventPayload {
                    id: Some(format!("test-{}", now_secs())),
                    source: Some("cli".into()),
                    event: Some("command".into()),
                    command: Some("cargo test".into()),
                    passed: Some(true),
                    title: Some("Test Hook Celebration".into()),
                    ..Default::default()
                };
                if let Some(action) = hooks::evaluate_hook_event(&payload, &settings, None) {
                    self.miku.trigger_hook_action(&mut store, &settings, action);
                    Ok(Some("Triggered whitelisted test-pass hook celebration.".into()))
                } else {
                    host::notify(
                        NotificationLevel::Info,
                        "AMII",
                        "Hooks or test-pass are disabled in AMII settings.",
                    );
                    Ok(None)
                }
            }
            "about" => {
                host::notify(
                    NotificationLevel::Info,
                    "AMII — Anime Meme IDE Integration",
                    "Ported from ani-memes/AMII (Unthrottled) and xirf/amii-vscode to OpenIDEA API 1.18 native overlays.",
                );
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("unknown command: {id}"))),
        }
    }
}

impl AmiiPlugin {
    fn ensure_hook_watch(&mut self, settings: &Settings, ctx: &Invocation) {
        let Some(project) = ctx.project() else {
            return;
        };
        let Ok(root) = project.root() else {
            return;
        };

        if !settings.hook_enabled || !settings.enabled {
            if self.watched_projects.remove(&root) {
                let _ = host::watch_paths(&[]);
            }
            return;
        }

        if self.watched_projects.contains(&root) {
            return;
        }

        self.miku.assets.ensure_loaded_from_cache();
        let Some(dir) = self.miku.assets.plugin_dir() else {
            return;
        };
        let Some(hook_file) = hooks::ensure_hook_files(dir) else {
            return;
        };
        if host::watch_paths(&[hook_file.as_str()]).is_ok() {
            self.watched_projects.insert(root);
        }
    }

    fn handle_watched_files(
        &mut self,
        store: &mut Store,
        settings: &Settings,
        batch: &openidea_plugin::FilesChanged,
        ctx: &Invocation,
    ) {
        if !settings.enabled || !settings.hook_enabled {
            return;
        }
        self.miku.assets.ensure_loaded_from_cache();
        let Some(dir) = self.miku.assets.plugin_dir() else {
            return;
        };
        let target_file = hooks::hook_file_path(dir);
        let touches_hook = batch
            .created
            .iter()
            .chain(batch.modified.iter())
            .any(|p| p == &target_file || p.ends_with("/hook_event.json") || p.ends_with("\\hook_event.json"));
        if !touches_hook {
            return;
        }

        let Some(payload) = hooks::read_hook_payload(dir) else {
            return;
        };
        if let Some(ref id) = payload.id {
            if store.last_hook_id.as_deref() == Some(id.as_str()) {
                return;
            }
        }

        let now = now_secs();
        let cooldown = u64::from(settings.hook_cooldown_seconds);
        if cooldown > 0 && now.saturating_sub(store.last_hook_event_secs) < cooldown {
            return;
        }

        let project_root = batch
            .project
            .clone()
            .or_else(|| ctx.project().and_then(|p| p.root().ok()));

        let Some(action) = hooks::evaluate_hook_event(&payload, settings, project_root.as_deref())
        else {
            return;
        };

        if let Some(id) = payload.id {
            store.last_hook_id = Some(id);
        }
        store.last_hook_event_secs = now;
        let _ = store.save();

        self.miku.trigger_hook_action(store, settings, action);
    }

    fn maybe_run_pending_startup(&mut self, store: &mut Store, settings: &Settings) {
        if !store.pending_startup_greeting {
            return;
        }
        store.pending_startup_greeting = false;
        if !settings.enabled || !settings.event_startup {
            let _ = store.save();
            return;
        }
        store.last_greeting_secs = now_secs();
        let _ = store.save();
        self.miku.process_event(
            store,
            settings,
            UserEvent {
                event_type: UserEventType::Startup,
                category: UserEventCategory::Neutral,
                name: "Startup Greeting".into(),
                detail: None,
            },
        );
    }

    fn handle_problems_changed(&mut self, store: &mut Store, settings: &Settings) {
        if !settings.enabled || !settings.event_diagnostics {
            return;
        }
        let Ok(files) = host::problems(None) else {
            return;
        };

        let error_count: u32 = files
            .iter()
            .flat_map(|f| f.diagnostics.iter())
            .filter(|d| d.severity == Severity::Error)
            .count() as u32;

        let prev = store.last_error_count;
        store.last_error_count = error_count;

        let now = now_secs();
        let cooldown = u64::from(settings.diagnostics_cooldown_seconds);
        let ready = now.saturating_sub(store.last_diag_event_secs) >= cooldown;

        if error_count > prev && ready {
            store.last_diag_event_secs = now;
            self.miku.process_event(
                store,
                settings,
                UserEvent {
                    event_type: UserEventType::Diagnostics,
                    category: UserEventCategory::Negative,
                    name: "Project Errors Detected".into(),
                    detail: Some(format!("{error_count} error(s)")),
                },
            );
        } else if prev > 0 && error_count == 0 && ready {
            store.last_diag_event_secs = now;
            self.miku.process_event(
                store,
                settings,
                UserEvent {
                    event_type: UserEventType::Diagnostics,
                    category: UserEventCategory::Positive,
                    name: "Errors Cleared".into(),
                    detail: Some("0 errors".into()),
                },
            );
        } else {
            let _ = store.save();
        }
    }

    fn handle_scheduled(&mut self, store: &mut Store, settings: &Settings) {
        let now = now_secs();

        if now.saturating_sub(store.last_cooldown_secs) >= COOLDOWN_INTERVAL_SECS {
            store.last_cooldown_secs = now;
            let mut rng = Rng::from_clock();
            if emotion::cool_down(&mut store.emotional_state, settings, &mut rng) {
                self.miku.refresh_status_bar(store, settings);
                self.miku.push_ui_state(store, settings, None);
            }
            let _ = store.save();
        }

        if !settings.enabled {
            return;
        }

        if settings.event_idle {
            let idle_secs = u64::from(settings.idle_timeout_minutes).saturating_mul(60);
            if now.saturating_sub(store.last_activity_secs) >= idle_secs {
                store.is_idle = true;
                store.last_activity_secs = now;
                self.miku.process_event(
                    store,
                    settings,
                    UserEvent {
                        event_type: UserEventType::Idle,
                        category: UserEventCategory::Neutral,
                        name: "Idle".into(),
                        detail: None,
                    },
                );
                return;
            }
        }

        if settings.event_silence {
            let silence_secs = u64::from(settings.silence_timeout_minutes).saturating_mul(60);
            if now.saturating_sub(store.last_meme_secs) >= silence_secs {
                self.miku.process_event(
                    store,
                    settings,
                    UserEvent {
                        event_type: UserEventType::Silence,
                        category: UserEventCategory::Neutral,
                        name: "Silence Breaker".into(),
                        detail: None,
                    },
                );
            }
        }
    }
}

impl Views for AmiiPlugin {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        Ok(View::new(Body::Message("AMII".into())))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view == DASHBOARD_DIALOG_ID && event.closed() {
            return Ok(());
        }

        if let ViewEvent::Message(raw) = event {
            let mut store = Store::load();
            let mut settings = Settings::load(&store.overrides);
            self.ensure_hook_watch(&settings, ctx);
            if view == OVERLAY_VIEW_ID {
                self.miku.handle_overlay_message(&mut store, &raw);
            } else if view == SIDEBAR_VIEW_ID || view == DASHBOARD_DIALOG_ID {
                self.miku
                    .handle_panel_message(view, &mut store, &mut settings, &raw);
                self.ensure_hook_watch(&settings, ctx);
            }
        }

        Ok(())
    }
}

register_plugin!(AmiiPlugin, views);
