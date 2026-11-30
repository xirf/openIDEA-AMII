use openidea_plugin::host;
use serde::{Deserialize, Serialize};

use crate::types::{DismissalMode, NotificationAnchor};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub show_mood_status_bar: bool,
    pub position: NotificationAnchor,
    pub idle_position: NotificationAnchor,
    pub dismissal_mode: DismissalMode,
    pub timed_duration_seconds: u32,
    pub invulnerability_duration_seconds: u32,
    pub cap_dimensions: bool,
    pub max_width: u32,
    pub max_height: u32,
    pub info_on_click: bool,
    pub minimal_mode: bool,
    pub discreet_mode: bool,
    pub sound_enabled: bool,
    pub sound_volume: u32,
    pub allow_frustration: bool,
    pub events_before_frustration: u32,
    pub probability_of_frustration: u32,
    pub event_startup: bool,
    pub event_diagnostics: bool,
    pub diagnostics_cooldown_seconds: u32,
    pub event_vcs: bool,
    pub event_idle: bool,
    pub idle_timeout_minutes: u32,
    pub event_silence: bool,
    pub silence_timeout_minutes: u32,
    pub preferred_characters: Vec<String>,
    pub blacklisted_characters: Vec<String>,
    pub preferred_genders: Vec<String>,
    pub only_custom_assets: bool,
    pub allow_suggestive: bool,
    pub hook_enabled: bool,
    pub hook_event_whitelist: Vec<String>,
    pub hook_command_whitelist: Vec<String>,
    pub hook_cooldown_seconds: u32,
    pub hook_match_workspace: bool,
}

pub fn default_hook_command_whitelist() -> Vec<String> {
    [
        "cargo test",
        "cargo nextest",
        "pytest",
        "python -m unittest",
        "python3 -m unittest",
        "npm test",
        "npm run test",
        "pnpm test",
        "pnpm run test",
        "yarn test",
        "bun test",
        "jest",
        "vitest",
        "mocha",
        "playwright",
        "cypress",
        "go test",
        "mvn test",
        "gradle test",
        "./gradlew test",
        "dotnet test",
        "flutter test",
        "rspec",
        "phpunit",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_mood_status_bar: true,
            position: NotificationAnchor::TopRight,
            idle_position: NotificationAnchor::Center,
            dismissal_mode: DismissalMode::Timed,
            timed_duration_seconds: 4,
            invulnerability_duration_seconds: 3,
            cap_dimensions: false,
            max_width: 320,
            max_height: 320,
            info_on_click: true,
            minimal_mode: false,
            discreet_mode: false,
            sound_enabled: true,
            sound_volume: 65,
            allow_frustration: true,
            events_before_frustration: 5,
            probability_of_frustration: 75,
            event_startup: true,
            event_diagnostics: true,
            diagnostics_cooldown_seconds: 8,
            event_vcs: true,
            event_idle: true,
            idle_timeout_minutes: 5,
            event_silence: false,
            silence_timeout_minutes: 20,
            preferred_characters: Vec::new(),
            blacklisted_characters: Vec::new(),
            preferred_genders: vec!["female".into(), "male".into(), "other".into()],
            only_custom_assets: false,
            allow_suggestive: false,
            hook_enabled: true,
            hook_event_whitelist: vec!["test-pass".into()],
            hook_command_whitelist: default_hook_command_whitelist(),
            hook_cooldown_seconds: 5,
            hook_match_workspace: true,
        }
    }
}

/// Overrides changed interactively via Sidebar/Dashboard/Commands (persisted in `host::storage`
/// because `settings` WIT is read-only). Cleared per-key when `settings-changed` arrives.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimeOverrides {
    pub enabled: Option<bool>,
    pub show_mood_status_bar: Option<bool>,
    pub position: Option<NotificationAnchor>,
    pub idle_position: Option<NotificationAnchor>,
    pub dismissal_mode: Option<DismissalMode>,
    pub timed_duration_seconds: Option<u32>,
    pub invulnerability_duration_seconds: Option<u32>,
    pub cap_dimensions: Option<bool>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub info_on_click: Option<bool>,
    pub minimal_mode: Option<bool>,
    pub discreet_mode: Option<bool>,
    pub sound_enabled: Option<bool>,
    pub sound_volume: Option<u32>,
    pub allow_frustration: Option<bool>,
    pub events_before_frustration: Option<u32>,
    pub probability_of_frustration: Option<u32>,
    pub event_startup: Option<bool>,
    pub event_diagnostics: Option<bool>,
    pub diagnostics_cooldown_seconds: Option<u32>,
    pub event_vcs: Option<bool>,
    pub event_idle: Option<bool>,
    pub idle_timeout_minutes: Option<u32>,
    pub event_silence: Option<bool>,
    pub silence_timeout_minutes: Option<u32>,
    pub only_custom_assets: Option<bool>,
    pub allow_suggestive: Option<bool>,
    pub hook_enabled: Option<bool>,
    pub hook_event_whitelist: Option<Vec<String>>,
    pub hook_command_whitelist: Option<Vec<String>>,
    pub hook_cooldown_seconds: Option<u32>,
    pub hook_match_workspace: Option<bool>,
}

impl RuntimeOverrides {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Clears overrides for any keys explicitly modified in OpenIDEA's Settings dialog.
    pub fn clear_keys(&mut self, keys: &[String]) {
        for key in keys {
            match key.as_str() {
                "enabled" => self.enabled = None,
                "showMoodStatusBar" => self.show_mood_status_bar = None,
                "position" => self.position = None,
                "idlePosition" => self.idle_position = None,
                "dismissalMode" => self.dismissal_mode = None,
                "timedDurationSeconds" => self.timed_duration_seconds = None,
                "invulnerabilityDurationSeconds" => self.invulnerability_duration_seconds = None,
                "capDimensions" => self.cap_dimensions = None,
                "maxWidth" => self.max_width = None,
                "maxHeight" => self.max_height = None,
                "infoOnClick" => self.info_on_click = None,
                "minimalMode" => self.minimal_mode = None,
                "discreetMode" => self.discreet_mode = None,
                "soundEnabled" => self.sound_enabled = None,
                "soundVolume" => self.sound_volume = None,
                "allowFrustration" => self.allow_frustration = None,
                "eventsBeforeFrustration" => self.events_before_frustration = None,
                "probabilityOfFrustration" => self.probability_of_frustration = None,
                "eventStartup" => self.event_startup = None,
                "eventDiagnostics" => self.event_diagnostics = None,
                "diagnosticsCooldownSeconds" => self.diagnostics_cooldown_seconds = None,
                "eventVcs" => self.event_vcs = None,
                "eventIdle" => self.event_idle = None,
                "idleTimeoutMinutes" => self.idle_timeout_minutes = None,
                "eventSilence" => self.event_silence = None,
                "silenceTimeoutMinutes" => self.silence_timeout_minutes = None,
                "onlyCustomAssets" => self.only_custom_assets = None,
                "allowSuggestive" => self.allow_suggestive = None,
                "hookEnabled" => self.hook_enabled = None,
                "hookEventWhitelist" => self.hook_event_whitelist = None,
                "hookCommandWhitelist" => self.hook_command_whitelist = None,
                "hookCooldownSeconds" => self.hook_cooldown_seconds = None,
                "hookMatchWorkspace" => self.hook_match_workspace = None,
                _ => {}
            }
        }
    }

    pub fn set_value(&mut self, key: &str, value: &serde_json::Value) -> bool {
        match key {
            "enabled" => value.as_bool().map(|v| self.enabled = Some(v)).is_some(),
            "showMoodStatusBar" => value.as_bool().map(|v| self.show_mood_status_bar = Some(v)).is_some(),
            "position" => value.as_str().and_then(NotificationAnchor::parse).map(|v| self.position = Some(v)).is_some(),
            "idlePosition" => value.as_str().and_then(NotificationAnchor::parse).map(|v| self.idle_position = Some(v)).is_some(),
            "dismissalMode" => value.as_str().and_then(DismissalMode::parse).map(|v| self.dismissal_mode = Some(v)).is_some(),
            "timedDurationSeconds" => as_u32(value).map(|v| self.timed_duration_seconds = Some(v)).is_some(),
            "invulnerabilityDurationSeconds" => as_u32(value).map(|v| self.invulnerability_duration_seconds = Some(v)).is_some(),
            "capDimensions" => value.as_bool().map(|v| self.cap_dimensions = Some(v)).is_some(),
            "maxWidth" => as_u32(value).map(|v| self.max_width = Some(v)).is_some(),
            "maxHeight" => as_u32(value).map(|v| self.max_height = Some(v)).is_some(),
            "infoOnClick" => value.as_bool().map(|v| self.info_on_click = Some(v)).is_some(),
            "minimalMode" => value.as_bool().map(|v| self.minimal_mode = Some(v)).is_some(),
            "discreetMode" => value.as_bool().map(|v| self.discreet_mode = Some(v)).is_some(),
            "soundEnabled" => value.as_bool().map(|v| self.sound_enabled = Some(v)).is_some(),
            "soundVolume" => as_u32(value).map(|v| self.sound_volume = Some(v)).is_some(),
            "allowFrustration" => value.as_bool().map(|v| self.allow_frustration = Some(v)).is_some(),
            "eventsBeforeFrustration" => as_u32(value).map(|v| self.events_before_frustration = Some(v)).is_some(),
            "probabilityOfFrustration" => as_u32(value).map(|v| self.probability_of_frustration = Some(v)).is_some(),
            "eventStartup" => value.as_bool().map(|v| self.event_startup = Some(v)).is_some(),
            "eventDiagnostics" => value.as_bool().map(|v| self.event_diagnostics = Some(v)).is_some(),
            "diagnosticsCooldownSeconds" => as_u32(value).map(|v| self.diagnostics_cooldown_seconds = Some(v)).is_some(),
            "eventVcs" => value.as_bool().map(|v| self.event_vcs = Some(v)).is_some(),
            "eventIdle" => value.as_bool().map(|v| self.event_idle = Some(v)).is_some(),
            "idleTimeoutMinutes" => as_u32(value).map(|v| self.idle_timeout_minutes = Some(v)).is_some(),
            "eventSilence" => value.as_bool().map(|v| self.event_silence = Some(v)).is_some(),
            "silenceTimeoutMinutes" => as_u32(value).map(|v| self.silence_timeout_minutes = Some(v)).is_some(),
            "onlyCustomAssets" => value.as_bool().map(|v| self.only_custom_assets = Some(v)).is_some(),
            "allowSuggestive" => value.as_bool().map(|v| self.allow_suggestive = Some(v)).is_some(),
            "hookEnabled" => value.as_bool().map(|v| self.hook_enabled = Some(v)).is_some(),
            "hookEventWhitelist" => as_string_vec(value).map(|v| self.hook_event_whitelist = Some(v)).is_some(),
            "hookCommandWhitelist" => as_string_vec(value).map(|v| self.hook_command_whitelist = Some(v)).is_some(),
            "hookCooldownSeconds" => as_u32(value).map(|v| self.hook_cooldown_seconds = Some(v)).is_some(),
            "hookMatchWorkspace" => value.as_bool().map(|v| self.hook_match_workspace = Some(v)).is_some(),
            _ => false,
        }
    }
}

fn as_string_vec(value: &serde_json::Value) -> Option<Vec<String>> {
    let arr = value.as_array()?;
    let mut out = Vec::new();
    for item in arr {
        let s = item.as_str()?.trim();
        if !s.is_empty() {
            out.push(s.to_owned());
        }
    }
    Some(out)
}

fn as_u32(value: &serde_json::Value) -> Option<u32> {
    if let Some(u) = value.as_u64() {
        Some(u.min(u32::MAX as u64) as u32)
    } else if let Some(f) = value.as_f64() {
        if f.is_finite() && f >= 0.0 {
            Some(f.round().min(u32::MAX as f64) as u32)
        } else {
            None
        }
    } else {
        None
    }
}

fn read_string_array(key: &str) -> Option<Vec<String>> {
    let raw = host::setting(key)?;
    serde_json::from_str::<Vec<String>>(&raw).ok()
}

fn read_u32(key: &str) -> Option<u32> {
    host::setting_number(key).and_then(|v| {
        if v.is_finite() && v >= 0.0 {
            Some(v.round().min(u32::MAX as f64) as u32)
        } else {
            None
        }
    })
}

impl Settings {
    pub fn load(overrides: &RuntimeOverrides) -> Self {
        let mut s = Self::default();

        if let Some(v) = host::setting_bool("enabled") { s.enabled = v; }
        if let Some(v) = host::setting_bool("showMoodStatusBar") { s.show_mood_status_bar = v; }
        if let Some(v) = host::setting_string("position").and_then(|x| NotificationAnchor::parse(&x)) {
            s.position = v;
        }
        if let Some(v) = host::setting_string("idlePosition").and_then(|x| NotificationAnchor::parse(&x)) {
            s.idle_position = v;
        }
        if let Some(v) = host::setting_string("dismissalMode").and_then(|x| DismissalMode::parse(&x)) {
            s.dismissal_mode = v;
        }
        if let Some(v) = read_u32("timedDurationSeconds") { s.timed_duration_seconds = v; }
        if let Some(v) = read_u32("invulnerabilityDurationSeconds") { s.invulnerability_duration_seconds = v; }
        if let Some(v) = host::setting_bool("capDimensions") { s.cap_dimensions = v; }
        if let Some(v) = read_u32("maxWidth") { s.max_width = v; }
        if let Some(v) = read_u32("maxHeight") { s.max_height = v; }
        if let Some(v) = host::setting_bool("infoOnClick") { s.info_on_click = v; }
        if let Some(v) = host::setting_bool("minimalMode") { s.minimal_mode = v; }
        if let Some(v) = host::setting_bool("discreetMode") { s.discreet_mode = v; }
        if let Some(v) = host::setting_bool("soundEnabled") { s.sound_enabled = v; }
        if let Some(v) = read_u32("soundVolume") { s.sound_volume = v; }
        if let Some(v) = host::setting_bool("allowFrustration") { s.allow_frustration = v; }
        if let Some(v) = read_u32("eventsBeforeFrustration") { s.events_before_frustration = v; }
        if let Some(v) = read_u32("probabilityOfFrustration") { s.probability_of_frustration = v; }
        if let Some(v) = host::setting_bool("eventStartup") { s.event_startup = v; }
        if let Some(v) = host::setting_bool("eventDiagnostics") { s.event_diagnostics = v; }
        if let Some(v) = read_u32("diagnosticsCooldownSeconds") { s.diagnostics_cooldown_seconds = v; }
        if let Some(v) = host::setting_bool("eventVcs") { s.event_vcs = v; }
        if let Some(v) = host::setting_bool("eventIdle") { s.event_idle = v; }
        if let Some(v) = read_u32("idleTimeoutMinutes") { s.idle_timeout_minutes = v; }
        if let Some(v) = host::setting_bool("eventSilence") { s.event_silence = v; }
        if let Some(v) = read_u32("silenceTimeoutMinutes") { s.silence_timeout_minutes = v; }
        if let Some(v) = read_string_array("preferredCharacters") { s.preferred_characters = v; }
        if let Some(v) = read_string_array("blacklistedCharacters") { s.blacklisted_characters = v; }
        if let Some(v) = read_string_array("preferredGenders") { s.preferred_genders = v; }
        if let Some(v) = host::setting_bool("onlyCustomAssets") { s.only_custom_assets = v; }
        if let Some(v) = host::setting_bool("allowSuggestive") { s.allow_suggestive = v; }
        if let Some(v) = host::setting_bool("hookEnabled") { s.hook_enabled = v; }
        if let Some(v) = read_string_array("hookEventWhitelist") { s.hook_event_whitelist = v; }
        if let Some(v) = read_string_array("hookCommandWhitelist") { s.hook_command_whitelist = v; }
        if let Some(v) = read_u32("hookCooldownSeconds") { s.hook_cooldown_seconds = v; }
        if let Some(v) = host::setting_bool("hookMatchWorkspace") { s.hook_match_workspace = v; }

        s.apply_overrides(overrides);
        s.clamp();
        s
    }

    pub fn apply_overrides(&mut self, overrides: &RuntimeOverrides) {
        if let Some(v) = overrides.enabled { self.enabled = v; }
        if let Some(v) = overrides.show_mood_status_bar { self.show_mood_status_bar = v; }
        if let Some(v) = overrides.position { self.position = v; }
        if let Some(v) = overrides.idle_position { self.idle_position = v; }
        if let Some(v) = overrides.dismissal_mode { self.dismissal_mode = v; }
        if let Some(v) = overrides.timed_duration_seconds { self.timed_duration_seconds = v; }
        if let Some(v) = overrides.invulnerability_duration_seconds { self.invulnerability_duration_seconds = v; }
        if let Some(v) = overrides.cap_dimensions { self.cap_dimensions = v; }
        if let Some(v) = overrides.max_width { self.max_width = v; }
        if let Some(v) = overrides.max_height { self.max_height = v; }
        if let Some(v) = overrides.info_on_click { self.info_on_click = v; }
        if let Some(v) = overrides.minimal_mode { self.minimal_mode = v; }
        if let Some(v) = overrides.discreet_mode { self.discreet_mode = v; }
        if let Some(v) = overrides.sound_enabled { self.sound_enabled = v; }
        if let Some(v) = overrides.sound_volume { self.sound_volume = v; }
        if let Some(v) = overrides.allow_frustration { self.allow_frustration = v; }
        if let Some(v) = overrides.events_before_frustration { self.events_before_frustration = v; }
        if let Some(v) = overrides.probability_of_frustration { self.probability_of_frustration = v; }
        if let Some(v) = overrides.event_startup { self.event_startup = v; }
        if let Some(v) = overrides.event_diagnostics { self.event_diagnostics = v; }
        if let Some(v) = overrides.diagnostics_cooldown_seconds { self.diagnostics_cooldown_seconds = v; }
        if let Some(v) = overrides.event_vcs { self.event_vcs = v; }
        if let Some(v) = overrides.event_idle { self.event_idle = v; }
        if let Some(v) = overrides.idle_timeout_minutes { self.idle_timeout_minutes = v; }
        if let Some(v) = overrides.event_silence { self.event_silence = v; }
        if let Some(v) = overrides.silence_timeout_minutes { self.silence_timeout_minutes = v; }
        if let Some(v) = overrides.only_custom_assets { self.only_custom_assets = v; }
        if let Some(v) = overrides.allow_suggestive { self.allow_suggestive = v; }
        if let Some(v) = overrides.hook_enabled { self.hook_enabled = v; }
        if let Some(ref v) = overrides.hook_event_whitelist { self.hook_event_whitelist = v.clone(); }
        if let Some(ref v) = overrides.hook_command_whitelist { self.hook_command_whitelist = v.clone(); }
        if let Some(v) = overrides.hook_cooldown_seconds { self.hook_cooldown_seconds = v; }
        if let Some(v) = overrides.hook_match_workspace { self.hook_match_workspace = v; }
    }

    pub fn clamp(&mut self) {
        self.timed_duration_seconds = self.timed_duration_seconds.clamp(1, 60);
        self.invulnerability_duration_seconds = self.invulnerability_duration_seconds.clamp(0, 30);
        self.max_width = self.max_width.clamp(40, 800);
        self.max_height = self.max_height.clamp(40, 800);
        self.sound_volume = self.sound_volume.clamp(0, 100);
        self.events_before_frustration = self.events_before_frustration.clamp(1, 50);
        self.probability_of_frustration = self.probability_of_frustration.clamp(0, 100);
        self.diagnostics_cooldown_seconds = self.diagnostics_cooldown_seconds.clamp(1, 300);
        // OpenIDEA reclaims idle WASM sessions after 5 minutes, so clamp below 5 is unreachable.
        self.idle_timeout_minutes = self.idle_timeout_minutes.clamp(5, 120);
        self.silence_timeout_minutes = self.silence_timeout_minutes.clamp(1, 240);
        self.hook_cooldown_seconds = self.hook_cooldown_seconds.clamp(0, 300);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamping_and_override_clearing_work() {
        let mut ov = RuntimeOverrides {
            position: Some(NotificationAnchor::BottomLeft),
            max_width: Some(9999),
            sound_volume: Some(250),
            discreet_mode: Some(true),
            ..Default::default()
        };
        let mut s = Settings::default();
        s.apply_overrides(&ov);
        s.clamp();
        assert_eq!(s.position, NotificationAnchor::BottomLeft);
        assert_eq!(s.max_width, 800);
        assert_eq!(s.sound_volume, 100);
        assert!(s.discreet_mode);

        ov.clear_keys(&["position".into(), "discreetMode".into()]);
        assert_eq!(ov.position, None);
        assert_eq!(ov.discreet_mode, None);
        assert_eq!(ov.max_width, Some(9999));
        assert!(!ov.is_empty());

        ov.clear();
        assert!(ov.is_empty());
    }

    #[test]
    fn idle_timeout_clamped_to_five_minute_floor() {
        let mut s = Settings::default();
        s.idle_timeout_minutes = 1;
        s.clamp();
        assert_eq!(s.idle_timeout_minutes, 5);

        s.idle_timeout_minutes = 200;
        s.clamp();
        assert_eq!(s.idle_timeout_minutes, 120);
    }
}
