use serde::{Deserialize, Serialize};

use crate::settings::Settings;
use crate::types::{
    MemeAssetCategory, Mood, Rng, UserEvent, UserEventCategory, UserEventType,
};

const MAX_HISTORY: usize = 25;
const TOTAL_NEGATIVE_WEIGHT: f64 = 500.0;
const BOREDOM_THRESHOLD: u32 = 3;

const OTHER_NEGATIVE_EMOTIONS: [Mood; 3] = [
    Mood::Shocked,
    Mood::Disappointed,
    Mood::MildlyDisappointed,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EmotionalState {
    pub mood: Mood,
    pub previous_events: Vec<UserEvent>,
    pub observed_positive_events: u32,
    pub observed_neutral_events: u32,
    pub observed_negative_events: u32,
}

fn is_reactable(event_type: UserEventType) -> bool {
    matches!(
        event_type,
        UserEventType::Diagnostics | UserEventType::Vcs | UserEventType::Hook
    )
}

fn pick_weighted<T: Copy>(items: &[(T, f64)], rng: &mut Rng) -> T {
    let total: f64 = items
        .iter()
        .filter(|(_, w)| *w > 0.0)
        .map(|(_, w)| *w)
        .sum();
    if total <= 0.0 {
        return items[0].0;
    }
    let mut roll = rng.next_f64() * total;
    let mut last_positive = None;
    for &(value, weight) in items {
        if !(weight > 0.0) {
            continue;
        }
        last_positive = Some(value);
        roll -= weight;
        if roll <= 0.0 {
            return value;
        }
    }
    last_positive.unwrap_or(items[0].0)
}

fn pick_emotion(
    primary_probability: f64,
    primary: &[(Mood, f64)],
    secondary: &[Mood],
    rng: &mut Rng,
) -> Mood {
    let clamped = primary_probability.clamp(0.0, 100.0);
    let secondary_each = if secondary.is_empty() {
        0.0
    } else {
        (100.0 - clamped) / (secondary.len() as f64)
    };
    let mut combined = Vec::with_capacity(primary.len() + secondary.len());
    combined.extend_from_slice(primary);
    for &m in secondary {
        combined.push((m, secondary_each));
    }
    pick_weighted(&combined, rng)
}

pub fn reset(state: &mut EmotionalState) {
    state.mood = Mood::Calm;
    state.observed_negative_events = 0;
    state.observed_neutral_events = 0;
}

pub fn cool_down(state: &mut EmotionalState, settings: &Settings, rng: &mut Rng) -> bool {
    if state.observed_negative_events == 0 {
        return false;
    }
    let next_neg = state.observed_negative_events.saturating_sub(1);
    state.observed_negative_events = next_neg;
    if matches!(
        state.mood,
        Mood::Shocked
            | Mood::MildlyDisappointed
            | Mood::Disappointed
            | Mood::Frustrated
            | Mood::Enraged
    ) {
        state.mood = if next_neg == 0 {
            Mood::Calm
        } else {
            pick_negative_mood(next_neg, state, settings, rng)
        };
    }
    true
}

pub fn derive_emotion(
    state: &mut EmotionalState,
    event: UserEvent,
    settings: &Settings,
    rng: &mut Rng,
) {
    match event.category {
        UserEventCategory::Negative => process_negative(&event, state, settings, rng),
        UserEventCategory::Positive => process_positive(&event, state, rng),
        UserEventCategory::Neutral => process_neutral(&event, state),
    }

    state.previous_events.insert(0, event);
    if state.previous_events.len() > MAX_HISTORY {
        state.previous_events.truncate(MAX_HISTORY);
    }
}

fn process_negative(
    event: &UserEvent,
    state: &mut EmotionalState,
    settings: &Settings,
    rng: &mut Rng,
) {
    if event.event_type == UserEventType::Idle {
        return;
    }
    state.mood = pick_negative_mood(state.observed_negative_events, state, settings, rng);
    state.observed_negative_events = state.observed_negative_events.saturating_add(1);
}

fn pick_negative_mood(
    observed_negative: u32,
    state: &EmotionalState,
    settings: &Settings,
    rng: &mut Rng,
) -> Mood {
    let threshold = settings.events_before_frustration.max(1);
    let prob = f64::from(settings.probability_of_frustration);

    if settings.allow_frustration && observed_negative >= threshold.saturating_mul(2) {
        let rage_prob = (prob * 0.75).round();
        return pick_emotion(
            prob,
            &[
                (Mood::Enraged, rage_prob),
                (Mood::Frustrated, (prob - rage_prob).max(0.0)),
            ],
            &OTHER_NEGATIVE_EMOTIONS,
            rng,
        );
    }

    if settings.allow_frustration && observed_negative >= threshold {
        return pick_emotion(prob, &[(Mood::Frustrated, prob)], &OTHER_NEGATIVE_EMOTIONS, rng);
    }

    let short_term: Vec<UserEventCategory> = state
        .previous_events
        .iter()
        .filter(|e| is_reactable(e.event_type))
        .map(|e| e.category)
        .collect();

    match short_term.first().copied() {
        None | Some(UserEventCategory::Positive) | Some(UserEventCategory::Neutral) => {
            let third = TOTAL_NEGATIVE_WEIGHT / 3.0;
            pick_weighted(
                &[
                    (Mood::Shocked, TOTAL_NEGATIVE_WEIGHT - third),
                    (Mood::Disappointed, third),
                    (Mood::MildlyDisappointed, third / 3.0),
                ],
                rng,
            )
        }
        Some(UserEventCategory::Negative) => {
            let combo = short_term
                .iter()
                .take_while(|&&cat| cat == UserEventCategory::Negative)
                .count();
            let denom = (combo.max(2) as f64).log2().max(1.0);
            let disappointed_weight = TOTAL_NEGATIVE_WEIGHT / denom;
            pick_weighted(
                &[
                    (
                        Mood::MildlyDisappointed,
                        (TOTAL_NEGATIVE_WEIGHT - disappointed_weight).max(0.0),
                    ),
                    (Mood::Disappointed, disappointed_weight),
                ],
                rng,
            )
        }
    }
}

fn process_positive(event: &UserEvent, state: &mut EmotionalState, rng: &mut Rng) {
    if event.event_type == UserEventType::Idle {
        return;
    }

    let prev_was_negative = state
        .previous_events
        .iter()
        .find(|e| is_reactable(e.event_type))
        .is_some_and(|e| e.category == UserEventCategory::Negative);

    let mood = if matches!(state.mood, Mood::Frustrated | Mood::Enraged) {
        Mood::Relieved
    } else if prev_was_negative {
        pick_emotion(
            80.0,
            &[(Mood::Smug, 60.0), (Mood::Excited, 20.0)],
            &[Mood::Happy],
            rng,
        )
    } else {
        pick_emotion(75.0, &[(Mood::Excited, 75.0)], &[Mood::Happy], rng)
    };

    state.mood = mood;
    state.observed_positive_events = state.observed_positive_events.saturating_add(1);
    state.observed_negative_events = state.observed_negative_events.saturating_sub(1);
}

fn process_neutral(event: &UserEvent, state: &mut EmotionalState) {
    match event.event_type {
        UserEventType::Idle => {
            let count = state.observed_neutral_events;
            state.mood = if count > BOREDOM_THRESHOLD {
                Mood::Tired
            } else if count >= 1 {
                Mood::Bored
            } else {
                Mood::Patient
            };
            state.observed_neutral_events = count.saturating_add(1);
        }
        UserEventType::Return => {
            state.mood = Mood::Attentive;
            state.observed_neutral_events = 0;
        }
        _ => {}
    }
}

pub fn resolve_categories(
    event: &UserEvent,
    mood: Mood,
    rng: &mut Rng,
) -> Vec<MemeAssetCategory> {
    match event.event_type {
        UserEventType::Startup => return vec![MemeAssetCategory::Welcoming],
        UserEventType::Silence => {
            return vec![
                MemeAssetCategory::Motivation,
                MemeAssetCategory::Encouragement,
                MemeAssetCategory::Happy,
            ];
        }
        UserEventType::Idle => {
            return match mood {
                Mood::Tired => vec![MemeAssetCategory::Tired],
                Mood::Bored => vec![MemeAssetCategory::Bored],
                _ => vec![MemeAssetCategory::PatientlyWaiting, MemeAssetCategory::Waiting],
            };
        }
        UserEventType::OnDemand => {
            return vec![
                MemeAssetCategory::Happy,
                MemeAssetCategory::Celebration,
                MemeAssetCategory::Smug,
            ];
        }
        UserEventType::Return => return Vec::new(),
        UserEventType::Diagnostics | UserEventType::Vcs | UserEventType::Hook => {}
    }

    match event.category {
        UserEventCategory::Positive => match mood {
            Mood::Smug => vec![MemeAssetCategory::Smug],
            Mood::Happy | Mood::Relieved => {
                vec![MemeAssetCategory::Celebration, MemeAssetCategory::Happy]
            }
            _ => vec![MemeAssetCategory::Celebration, MemeAssetCategory::Acknowledgement],
        },
        UserEventCategory::Negative => match mood {
            Mood::Enraged => vec![MemeAssetCategory::Enraged],
            Mood::Frustrated => vec![MemeAssetCategory::Frustration],
            Mood::Shocked => vec![MemeAssetCategory::Shocked],
            Mood::MildlyDisappointed => vec![MemeAssetCategory::Pouting],
            Mood::Disappointed => {
                if rng.next_f64() < 0.2 {
                    vec![MemeAssetCategory::Mocking]
                } else {
                    vec![MemeAssetCategory::Disappointment]
                }
            }
            _ => vec![MemeAssetCategory::Shocked],
        },
        UserEventCategory::Neutral => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neg_event() -> UserEvent {
        UserEvent {
            event_type: UserEventType::Diagnostics,
            category: UserEventCategory::Negative,
            name: "Errors".into(),
            detail: None,
        }
    }

    fn pos_event() -> UserEvent {
        UserEvent {
            event_type: UserEventType::Diagnostics,
            category: UserEventCategory::Positive,
            name: "Clean".into(),
            detail: None,
        }
    }

    #[test]
    fn frustration_and_rage_escalation_and_relief() {
        let mut settings = Settings::default();
        settings.events_before_frustration = 2;
        settings.probability_of_frustration = 100;
        let mut state = EmotionalState::default();
        let mut rng = Rng::seeded(42);

        derive_emotion(&mut state, neg_event(), &settings, &mut rng);
        derive_emotion(&mut state, neg_event(), &settings, &mut rng);
        assert_eq!(state.observed_negative_events, 2);

        derive_emotion(&mut state, neg_event(), &settings, &mut rng);
        assert_eq!(state.mood, Mood::Frustrated);

        derive_emotion(&mut state, neg_event(), &settings, &mut rng);
        derive_emotion(&mut state, neg_event(), &settings, &mut rng);
        assert!(matches!(state.mood, Mood::Enraged | Mood::Frustrated));

        state.mood = Mood::Enraged;
        derive_emotion(&mut state, pos_event(), &settings, &mut rng);
        assert_eq!(state.mood, Mood::Relieved);
    }

    #[test]
    fn idle_progression_and_return_and_cooldown() {
        let settings = Settings::default();
        let mut state = EmotionalState::default();
        let mut rng = Rng::seeded(7);

        let idle = || UserEvent {
            event_type: UserEventType::Idle,
            category: UserEventCategory::Neutral,
            name: "Idle".into(),
            detail: None,
        };

        derive_emotion(&mut state, idle(), &settings, &mut rng);
        assert_eq!(state.mood, Mood::Patient);
        derive_emotion(&mut state, idle(), &settings, &mut rng);
        assert_eq!(state.mood, Mood::Bored);
        derive_emotion(&mut state, idle(), &settings, &mut rng);
        derive_emotion(&mut state, idle(), &settings, &mut rng);
        derive_emotion(&mut state, idle(), &settings, &mut rng);
        assert_eq!(state.mood, Mood::Tired);

        derive_emotion(
            &mut state,
            UserEvent {
                event_type: UserEventType::Return,
                category: UserEventCategory::Neutral,
                name: "Return".into(),
                detail: None,
            },
            &settings,
            &mut rng,
        );
        assert_eq!(state.mood, Mood::Attentive);
        assert_eq!(state.observed_neutral_events, 0);

        state.observed_negative_events = 1;
        state.mood = Mood::Shocked;
        assert!(cool_down(&mut state, &settings, &mut rng));
        assert_eq!(state.mood, Mood::Calm);
        assert!(!cool_down(&mut state, &settings, &mut rng));
    }

    #[test]
    fn cool_down_preserves_positive_and_neutral_moods() {
        let settings = Settings::default();
        let mut rng = Rng::seeded(9);

        for mood in [Mood::Relieved, Mood::Happy, Mood::Smug, Mood::Calm] {
            let mut state = EmotionalState {
                mood,
                observed_negative_events: 2,
                ..Default::default()
            };
            assert!(cool_down(&mut state, &settings, &mut rng));
            assert_eq!(state.observed_negative_events, 1);
            assert_eq!(state.mood, mood);

            assert!(cool_down(&mut state, &settings, &mut rng));
            assert_eq!(state.observed_negative_events, 0);
            assert_eq!(state.mood, mood);
        }

        let mut neg_state = EmotionalState {
            mood: Mood::Frustrated,
            observed_negative_events: 2,
            ..Default::default()
        };
        assert!(cool_down(&mut neg_state, &settings, &mut rng));
        assert_eq!(neg_state.observed_negative_events, 1);
        assert!(matches!(
            neg_state.mood,
            Mood::Shocked | Mood::MildlyDisappointed | Mood::Disappointed
        ));
    }

    #[test]
    fn positive_after_idle_and_return_still_reaches_smug() {
        let settings = Settings::default();
        let mut saw_smug = false;
        for seed in 1..=64 {
            let mut state = EmotionalState::default();
            let mut rng = Rng::seeded(seed);
            derive_emotion(&mut state, neg_event(), &settings, &mut rng);
            derive_emotion(
                &mut state,
                UserEvent {
                    event_type: UserEventType::Idle,
                    category: UserEventCategory::Neutral,
                    name: "Idle".into(),
                    detail: None,
                },
                &settings,
                &mut rng,
            );
            derive_emotion(
                &mut state,
                UserEvent {
                    event_type: UserEventType::Return,
                    category: UserEventCategory::Neutral,
                    name: "Return".into(),
                    detail: None,
                },
                &settings,
                &mut rng,
            );
            derive_emotion(&mut state, pos_event(), &settings, &mut rng);
            if state.mood == Mood::Smug {
                saw_smug = true;
                break;
            }
        }
        assert!(saw_smug);
    }

    #[test]
    fn pick_weighted_skips_zero_and_negative_weights() {
        let mut rng = Rng::seeded(123);
        let items = [(Mood::Enraged, 0.0), (Mood::Calm, -5.0), (Mood::Happy, 1.0), (Mood::Smug, 0.0)];
        for _ in 0..100 {
            assert_eq!(pick_weighted(&items, &mut rng), Mood::Happy);
        }
    }
}
