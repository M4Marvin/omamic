//! The voice card's draft: what the person changed and what the computer
//! has not echoed yet, ported from `VoicePreferences`/`rebaseVoiceDraft`.
use super::{Model, SensitivityMode, VoiceDraft};
use crate::{InputSensitivity, VoiceSettings};

/// A voice setting the person changed and the computer has not confirmed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceField {
    Suppression,
    Level,
    EqLow,
    EqMid,
    EqHigh,
    Sensitivity,
    Threshold,
}

/// The voice settings as the draft holds them, from the engine's settings.
pub fn from_settings(settings: &VoiceSettings) -> VoiceDraft {
    let threshold = match settings.input_sensitivity {
        InputSensitivity::Manual(threshold) => threshold.clamp(-60, -20),
        _ => -40,
    };
    VoiceDraft {
        suppression: settings.suppression,
        auto_level: settings.auto_level,
        eq: vec![
            settings.eq_db[0].clamp(-12, 12),
            settings.eq_db[1].clamp(-12, 12),
            settings.eq_db[2].clamp(-12, 12),
        ],
        sensitivity: match settings.input_sensitivity {
            InputSensitivity::Automatic => SensitivityMode::Automatic,
            InputSensitivity::Manual(_) => SensitivityMode::Manual,
            InputSensitivity::Off => SensitivityMode::Off,
        },
        threshold,
    }
}

/// The engine's settings for this draft, as the card sends them.
pub fn to_settings(draft: &VoiceDraft) -> VoiceSettings {
    VoiceSettings {
        suppression: draft.suppression,
        auto_level: draft.auto_level,
        eq_db: [draft.eq[0], draft.eq[1], draft.eq[2]],
        input_sensitivity: match draft.sensitivity {
            SensitivityMode::Automatic => InputSensitivity::Automatic,
            SensitivityMode::Manual => InputSensitivity::Manual(draft.threshold),
            SensitivityMode::Off => InputSensitivity::Off,
        },
    }
}

/// Whether `field` differs between the computer's settings and the draft.
fn differs(actual: &VoiceSettings, draft: &VoiceDraft, field: VoiceField) -> bool {
    let draft_eq = [actual.eq_db[0], actual.eq_db[1], actual.eq_db[2]];
    let actual_sensitivity = match actual.input_sensitivity {
        InputSensitivity::Automatic => SensitivityMode::Automatic,
        InputSensitivity::Manual(_) => SensitivityMode::Manual,
        InputSensitivity::Off => SensitivityMode::Off,
    };
    let actual_threshold = match actual.input_sensitivity {
        InputSensitivity::Manual(threshold) => threshold.clamp(-60, -20),
        _ => -40,
    };
    match field {
        VoiceField::Suppression => actual.suppression != draft.suppression,
        VoiceField::Level => actual.auto_level != draft.auto_level,
        VoiceField::EqLow => draft_eq[0] != draft.eq[0],
        VoiceField::EqMid => draft_eq[1] != draft.eq[1],
        VoiceField::EqHigh => draft_eq[2] != draft.eq[2],
        VoiceField::Sensitivity => actual_sensitivity != draft.sensitivity,
        VoiceField::Threshold => actual_threshold != draft.threshold,
    }
}

/// The draft after the computer reported `actual`: each field the person
/// changed keeps the draft's value until the computer shows it, and every
/// other field takes the computer's. Also returns the fields still waiting.
/// Ported from `rebaseVoiceDraft`.
pub fn rebase(
    actual: &VoiceSettings,
    draft: &VoiceDraft,
    dirty: &[VoiceField],
) -> (VoiceDraft, Vec<VoiceField>) {
    let pending: Vec<VoiceField> = dirty
        .iter()
        .copied()
        .filter(|field| differs(actual, draft, *field))
        .collect();
    let take = |field: VoiceField, draft_value: i64, actual_value: i64| -> i64 {
        if pending.contains(&field) {
            draft_value
        } else {
            actual_value
        }
    };
    let actual_eq = [actual.eq_db[0], actual.eq_db[1], actual.eq_db[2]];
    let eq = (0..3)
        .map(|band| {
            let field = [VoiceField::EqLow, VoiceField::EqMid, VoiceField::EqHigh][band];
            take(field, draft.eq[band] as i64, actual_eq[band] as i64) as i8
        })
        .collect::<Vec<i8>>();
    let rebased = VoiceDraft {
        suppression: if pending.contains(&VoiceField::Suppression) {
            draft.suppression
        } else {
            actual.suppression
        },
        auto_level: if pending.contains(&VoiceField::Level) {
            draft.auto_level
        } else {
            actual.auto_level
        },
        eq,
        sensitivity: if pending.contains(&VoiceField::Sensitivity) {
            draft.sensitivity
        } else {
            match actual.input_sensitivity {
                InputSensitivity::Automatic => SensitivityMode::Automatic,
                InputSensitivity::Manual(_) => SensitivityMode::Manual,
                InputSensitivity::Off => SensitivityMode::Off,
            }
        },
        threshold: take(
            VoiceField::Threshold,
            draft.threshold as i64,
            match actual.input_sensitivity {
                InputSensitivity::Manual(threshold) => threshold as i64,
                _ => -40,
            },
        ) as i8,
    };
    (rebased, pending)
}

/// Applies one card edit to the model's draft, marking the field dirty.
pub fn apply_edit(model: &mut Model, edit: super::VoiceEdit) -> Option<VoiceField> {
    if model.voice_draft.is_none() {
        model.voice_draft = Some(from_settings(&actual_settings(model)));
    }
    let draft = model.voice_draft.as_mut()?;
    let field = match edit {
        super::VoiceEdit::Suppression(suppression) => {
            draft.suppression = suppression;
            VoiceField::Suppression
        }
        super::VoiceEdit::AutoLevel(level) => {
            draft.auto_level = level;
            VoiceField::Level
        }
        super::VoiceEdit::Eq { band, gain } => {
            let band = band as usize % 3;
            draft.eq[band] = gain.clamp(-12, 12);
            [VoiceField::EqLow, VoiceField::EqMid, VoiceField::EqHigh][band]
        }
        super::VoiceEdit::Sensitivity(sensitivity) => {
            draft.sensitivity = sensitivity;
            VoiceField::Sensitivity
        }
        super::VoiceEdit::Threshold(threshold) => {
            draft.threshold = threshold.clamp(-60, -20);
            VoiceField::Threshold
        }
    };
    if !model.voice_dirty.contains(&field) {
        model.voice_dirty.push(field);
    }
    Some(field)
}

/// The computer's own voice settings, from the routes.
fn actual_settings(model: &Model) -> VoiceSettings {
    model
        .session
        .status
        .as_ref()
        .and_then(|s| s.desktop_routes.as_ref())
        .map(|routes| routes.voice)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Suppression;

    fn actual(suppression: Suppression, auto_level: bool, eq: [i8; 3]) -> VoiceSettings {
        VoiceSettings {
            suppression,
            auto_level,
            eq_db: eq,
            input_sensitivity: InputSensitivity::Off,
        }
    }

    #[test]
    fn a_changed_field_keeps_the_draft_until_the_computer_shows_it() {
        let draft = from_settings(&actual(Suppression::None, false, [0, 0, 0]));
        // The person turns RNNoise on; the computer still reports Off.
        let mut edited = draft.clone();
        edited.suppression = Suppression::Rnnoise;
        let (rebased, pending) = rebase(
            &actual(Suppression::None, false, [0, 0, 0]),
            &edited,
            &[VoiceField::Suppression],
        );
        assert_eq!(rebased.suppression, Suppression::Rnnoise, "the draft holds");
        assert_eq!(pending, vec![VoiceField::Suppression]);
        // The computer confirms RNNoise: the field is no longer waiting.
        let (_, pending) = rebase(
            &actual(Suppression::Rnnoise, false, [0, 0, 0]),
            &edited,
            &[VoiceField::Suppression],
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn fields_the_person_did_not_touch_take_the_computers_word() {
        let mut draft = from_settings(&actual(Suppression::None, false, [0, 0, 0]));
        // The person nudged the low band up.
        draft.eq[0] = 2;
        // The computer changed the mid and its auto level meanwhile.
        let (rebased, pending) = rebase(
            &actual(Suppression::None, true, [0, 4, 0]),
            &draft,
            &[VoiceField::EqLow],
        );
        assert!(
            rebased.auto_level,
            "the computer's auto level shows through"
        );
        assert_eq!(rebased.eq[0], 2, "the touched band holds the draft");
        assert_eq!(rebased.eq[1], 4, "the computer's mid shows through");
        assert_eq!(
            pending,
            vec![VoiceField::EqLow],
            "only the touched band waits"
        );
    }

    #[test]
    fn the_sensitivity_threshold_rebases_like_any_field() {
        let mut draft = from_settings(&actual(Suppression::None, false, [0, 0, 0]));
        draft.sensitivity = SensitivityMode::Manual;
        draft.threshold = -30;
        let mut actual = actual(Suppression::None, false, [0, 0, 0]);
        actual.input_sensitivity = InputSensitivity::Manual(-35);
        let (rebased, pending) = rebase(&actual, &draft, &[VoiceField::Threshold]);
        assert_eq!(rebased.threshold, -30, "the draft's threshold holds");
        assert_eq!(rebased.sensitivity, SensitivityMode::Manual);
        assert_eq!(pending, vec![VoiceField::Threshold]);
        // The computer confirms -30.
        let mut confirmed = actual;
        confirmed.input_sensitivity = InputSensitivity::Manual(-30);
        let (_, pending) = rebase(&confirmed, &draft, &[VoiceField::Threshold]);
        assert!(pending.is_empty());
    }
}
