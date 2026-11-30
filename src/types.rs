use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// AMII asset category IDs matching `https://amii.api.unthrottled.io/public/assets/visuals`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MemeAssetCategory {
    Acknowledgement = 0,
    Frustration = 1,
    Enraged = 2,
    Celebration = 3,
    Happy = 4,
    Smug = 5,
    Waiting = 6,
    Motivation = 7,
    Welcoming = 8,
    Departure = 9,
    Encouragement = 10,
    Mocking = 11,
    Shocked = 12,
    Disappointment = 13,
    Alert = 14,
    Bored = 15,
    Tired = 16,
    PatientlyWaiting = 17,
    Pouting = 18,
}

impl MemeAssetCategory {
    pub const ALL: [Self; 19] = [
        Self::Acknowledgement,
        Self::Frustration,
        Self::Enraged,
        Self::Celebration,
        Self::Happy,
        Self::Smug,
        Self::Waiting,
        Self::Motivation,
        Self::Welcoming,
        Self::Departure,
        Self::Encouragement,
        Self::Mocking,
        Self::Shocked,
        Self::Disappointment,
        Self::Alert,
        Self::Bored,
        Self::Tired,
        Self::PatientlyWaiting,
        Self::Pouting,
    ];

    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::Acknowledgement),
            1 => Some(Self::Frustration),
            2 => Some(Self::Enraged),
            3 => Some(Self::Celebration),
            4 => Some(Self::Happy),
            5 => Some(Self::Smug),
            6 => Some(Self::Waiting),
            7 => Some(Self::Motivation),
            8 => Some(Self::Welcoming),
            9 => Some(Self::Departure),
            10 => Some(Self::Encouragement),
            11 => Some(Self::Mocking),
            12 => Some(Self::Shocked),
            13 => Some(Self::Disappointment),
            14 => Some(Self::Alert),
            15 => Some(Self::Bored),
            16 => Some(Self::Tired),
            17 => Some(Self::PatientlyWaiting),
            18 => Some(Self::Pouting),
            _ => None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Acknowledgement => "acknowledgement",
            Self::Frustration => "frustration",
            Self::Enraged => "enraged",
            Self::Celebration => "celebration",
            Self::Happy => "happy",
            Self::Smug => "smug",
            Self::Waiting => "waiting",
            Self::Motivation => "motivation",
            Self::Welcoming => "welcoming",
            Self::Departure => "departure",
            Self::Encouragement => "encouragement",
            Self::Mocking => "mocking",
            Self::Shocked => "shocked",
            Self::Disappointment => "disappointment",
            Self::Alert => "alert",
            Self::Bored => "bored",
            Self::Tired => "tired",
            Self::PatientlyWaiting => "patiently_waiting",
            Self::Pouting => "pouting",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Acknowledgement => "Acknowledgement",
            Self::Frustration => "Frustration",
            Self::Enraged => "Enraged",
            Self::Celebration => "Celebration",
            Self::Happy => "Happy",
            Self::Smug => "Smug",
            Self::Waiting => "Waiting",
            Self::Motivation => "Motivation",
            Self::Welcoming => "Welcoming",
            Self::Departure => "Departure",
            Self::Encouragement => "Encouragement",
            Self::Mocking => "Mocking",
            Self::Shocked => "Shocked",
            Self::Disappointment => "Disappointment",
            Self::Alert => "Alert",
            Self::Bored => "Bored",
            Self::Tired => "Tired",
            Self::PatientlyWaiting => "Patiently Waiting",
            Self::Pouting => "Pouting",
        }
    }

    /// Maps a custom asset subfolder name (case-insensitive, `-` / `_` / space tolerant) to a category.
    pub fn from_folder_name(folder: &str) -> Option<Self> {
        let normalized = folder.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        Self::ALL.into_iter().find(|c| c.name() == normalized)
    }
}

/// All 14 MIKU emotional states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mood {
    #[default]
    Calm,
    Attentive,
    Happy,
    Excited,
    Relieved,
    Smug,
    Shocked,
    MildlyDisappointed,
    Disappointed,
    Frustrated,
    Enraged,
    Patient,
    Bored,
    Tired,
}

impl Mood {
    pub fn emoji(self) -> &'static str {
        match self {
            Self::Calm => "😌",
            Self::Attentive => "👀",
            Self::Happy => "😊",
            Self::Excited => "🤩",
            Self::Relieved => "😮‍💨",
            Self::Smug => "😏",
            Self::Shocked => "😱",
            Self::MildlyDisappointed => "😤",
            Self::Disappointed => "😞",
            Self::Frustrated => "😠",
            Self::Enraged => "🤬",
            Self::Patient => "⏳",
            Self::Bored => "🥱",
            Self::Tired => "😴",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Calm => "Calm",
            Self::Attentive => "Attentive",
            Self::Happy => "Happy",
            Self::Excited => "Excited",
            Self::Relieved => "Relieved",
            Self::Smug => "Smug",
            Self::Shocked => "Shocked",
            Self::MildlyDisappointed => "Pouting",
            Self::Disappointed => "Disappointed",
            Self::Frustrated => "Frustrated",
            Self::Enraged => "Enraged",
            Self::Patient => "Waiting",
            Self::Bored => "Bored",
            Self::Tired => "Tired",
        }
    }
}

/// Nine screen anchor positions supported by OpenIDEA `[[contributes.overlays]]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationAnchor {
    TopLeft,
    TopCenter,
    #[default]
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl NotificationAnchor {
    pub const ALL: [Self; 9] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::MiddleLeft,
        Self::Center,
        Self::MiddleRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopCenter => "top-center",
            Self::TopRight => "top-right",
            Self::MiddleLeft => "middle-left",
            Self::Center => "center",
            Self::MiddleRight => "middle-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomCenter => "bottom-center",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DismissalMode {
    #[default]
    Timed,
    FocusLoss,
}

impl DismissalMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "timed" => Some(Self::Timed),
            "focus-loss" => Some(Self::FocusLoss),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UserEventType {
    Startup,
    Diagnostics,
    Vcs,
    Hook,
    Idle,
    Return,
    Silence,
    OnDemand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UserEventCategory {
    Positive,
    Negative,
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserEvent {
    #[serde(rename = "type")]
    pub event_type: UserEventType,
    pub category: UserEventCategory,
    pub name: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisualAssetRepresentation {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub alt: String,
    #[serde(default)]
    pub cat: Vec<u8>,
    #[serde(default, rename = "char")]
    pub chars: Vec<String>,
    #[serde(default)]
    pub aud: Option<String>,
    #[serde(default)]
    pub lewd: bool,
    #[serde(default)]
    pub del: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudibleRepresentation {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub del: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterRepresentation {
    pub id: String,
    pub anime_id: String,
    pub name: String,
    #[serde(default)]
    pub gender: u8,
    #[serde(default)]
    pub del: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnimeRepresentation {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub del: bool,
}

#[derive(Clone, Debug)]
pub struct ResolvedVisualAsset {
    pub id: String,
    /// Relative path under CDN (`visuals/...`) for remote assets, or full path / file name for custom assets.
    pub source_path: String,
    pub alt: String,
    pub categories: Vec<MemeAssetCategory>,
    pub character_names: Vec<String>,
    pub anime_names: Vec<String>,
    pub audio_id: Option<String>,
    pub is_custom: bool,
    pub is_suggestive: bool,
}

/// Custom meme imported via `openidea.openFile` and stored inside `plugin_dir`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAssetEntry {
    pub id: String,
    pub file_name: String,
    pub alt: String,
    pub categories: Vec<u8>,
    pub is_suggestive: bool,
}

/// Lightweight summary of the last meme shown, persisted in `host::storage` (never stores huge base64).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemeSummary {
    pub asset_id: String,
    pub source_path: String,
    pub alt: String,
    pub characters: Vec<String>,
    pub anime: Vec<String>,
    pub category_label: String,
    pub mood: Mood,
    pub is_custom: bool,
    pub audio_id: Option<String>,
    pub cached_file: Option<String>,
    pub mime_type: String,
}

/// Payload sent to the `stage` overlay iframe.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayShowPayload {
    #[serde(rename = "type")]
    pub kind: String,
    pub meme_id: String,
    pub image_data_url: String,
    pub alt: String,
    pub characters: Vec<String>,
    pub anime: Vec<String>,
    pub category_label: String,
    pub mood: Mood,
    pub anchor: NotificationAnchor,
    pub dismissal_mode: DismissalMode,
    pub timed_duration_ms: u32,
    pub invulnerability_ms: u32,
    pub cap_dimensions: bool,
    pub max_width: u32,
    pub max_height: u32,
    pub info_on_click: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_mime_type: Option<String>,
    pub volume: u32,
}

pub fn gender_ordinal_to_name(ordinal: u8) -> &'static str {
    match ordinal {
        0 => "female",
        1 => "male",
        _ => "other",
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// Lightweight SplitMix64 PRNG suitable for WASI and unit tests without extra crates.
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn from_clock() -> Self {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        Self::seeded(now_nanos() ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }

    pub fn seeded(seed: u64) -> Self {
        Self { state: if seed == 0 { 0x4d59_5df4_d0f3_3173 } else { seed } }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    pub fn gen_range(&mut self, len: usize) -> usize {
        if len <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % len
    }
}

pub fn next_meme_id() -> String {
    let mut rng = Rng::from_clock();
    format!("meme-{:08x}-{:08x}", rng.next_u64() as u32, rng.next_u64() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_mapping_handles_variants() {
        assert_eq!(MemeAssetCategory::from_folder_name("frustration"), Some(MemeAssetCategory::Frustration));
        assert_eq!(MemeAssetCategory::from_folder_name("Patiently-Waiting"), Some(MemeAssetCategory::PatientlyWaiting));
        assert_eq!(MemeAssetCategory::from_folder_name("patiently waiting"), Some(MemeAssetCategory::PatientlyWaiting));
        assert_eq!(MemeAssetCategory::from_folder_name("unknown_dir"), None);
    }
}
