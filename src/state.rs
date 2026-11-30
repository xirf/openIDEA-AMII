use openidea_plugin::{Error, host};
use serde::{Deserialize, Serialize};

use crate::emotion::EmotionalState;
use crate::settings::RuntimeOverrides;
use crate::types::{MemeSummary, now_secs};

const STATE_KEY: &str = "amii.state.v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub emotional_state: EmotionalState,
    pub overrides: RuntimeOverrides,
    pub last_activity_secs: u64,
    pub last_meme_secs: u64,
    pub last_cooldown_secs: u64,
    pub last_greeting_secs: u64,
    pub last_diag_event_secs: u64,
    pub last_vcs_event_secs: u64,
    pub is_idle: bool,
    pub last_error_count: u32,
    pub recent_ids: Vec<String>,
    pub last_meme: Option<MemeSummary>,
    pub active_meme_id: Option<String>,
    pub active_focus_loss: bool,
    pub active_invulnerable_until_secs: u64,
    pub pending_startup_greeting: bool,
    pub last_hook_id: Option<String>,
    pub last_hook_event_secs: u64,
}

impl Default for Store {
    fn default() -> Self {
        let now = now_secs();
        Self {
            emotional_state: EmotionalState::default(),
            overrides: RuntimeOverrides::default(),
            last_activity_secs: now,
            last_meme_secs: now,
            last_cooldown_secs: now,
            last_greeting_secs: 0,
            last_diag_event_secs: 0,
            last_vcs_event_secs: 0,
            is_idle: false,
            last_error_count: 0,
            recent_ids: Vec::new(),
            last_meme: None,
            active_meme_id: None,
            active_focus_loss: false,
            active_invulnerable_until_secs: 0,
            pending_startup_greeting: false,
            last_hook_id: None,
            last_hook_event_secs: 0,
        }
    }
}

impl Store {
    pub fn load() -> Self {
        match host::storage::get(STATE_KEY) {
            Ok(Some(raw)) => serde_json::from_str(&raw).unwrap_or_default(),
            _ => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), Error> {
        let json = serde_json::to_string(self)
            .map_err(|e| Error::Failed(format!("serialize store: {e}")))?;
        host::storage::set(STATE_KEY, &json)
    }

    pub fn push_recent(&mut self, asset_id: &str) {
        self.recent_ids.push(asset_id.to_owned());
        if self.recent_ids.len() > 15 {
            let drain = self.recent_ids.len() - 15;
            self.recent_ids.drain(0..drain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_store_does_not_enable_pending_startup_greeting() {
        let store = Store::default();
        assert!(!store.pending_startup_greeting);
    }
}
