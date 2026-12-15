//! Stateless helpers the Android shell uses. They contain no state, no
//! threads, and no effects. Voice conversions go through
//! `omamic_state::types`: the state types are the single source of truth
//! and the UniFFI records in `engine` are only the shell boundary shape.

use crate::engine::{Suppression, SuppressionLevel, VoiceChainConfig, VoiceSettings};
use omamic_state::types::{
    CustomSuppressionDb, GainDb, Suppression as StateSuppression,
    SuppressionLevel as StateSuppressionLevel, VoiceChainConfig as StateVoiceChainConfig,
    VoiceSettings as StateVoiceSettings,
};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Link {
    None,
    Usb,
    Tethered,
    Wifi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Subnet {
    pub address: u32,
    pub prefix: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceEdit {
    Suppression(Suppression),
    Level(i8),
    HighPass(bool),
    VoiceGate(bool),
    AutoLeveling(bool),
    Eq { band: u8, gain: i8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceField {
    Suppression,
    Level,
    HighPass,
    VoiceGate,
    AutoLeveling,
    EqLow,
    EqMid,
    EqHigh,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceDraft {
    pub suppression: Suppression,
    /// Attenuation ceiling in dB: 9 (Light), 18 (Balanced), 100 (Max), else custom.
    pub level_db: i8,
    pub high_pass: bool,
    pub voice_gate: bool,
    pub auto_leveling: bool,
    pub eq: Vec<i8>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceRebase {
    pub draft: VoiceDraft,
    pub pending: Vec<VoiceField>,
}

impl Subnet {
    /// Network mask, or `None` for a degenerate prefix: `/0` matches
    /// nothing (fail closed) and `> 32` would underflow the shift.
    fn mask(&self) -> Option<u32> {
        match self.prefix {
            1..=32 => Some(u32::MAX << (32 - self.prefix)),
            _ => None,
        }
    }

    pub fn contains_socket(&self, endpoint: SocketAddr) -> bool {
        let IpAddr::V4(ip) = endpoint.ip() else {
            return false;
        };
        let Some(mask) = self.mask() else {
            return false;
        };
        let value = u32::from(ip);
        (value & mask) == (self.address & mask)
    }

    pub fn contains(&self, endpoint: &str) -> bool {
        let host = endpoint.rsplit_once(':').map_or(endpoint, |(host, _)| host);
        let octets: Vec<&str> = host.split('.').collect();
        if octets.len() != 4 {
            return false;
        }
        let mut value = 0u32;
        for octet in octets {
            let Ok(octet) = octet.parse::<u8>() else {
                return false;
            };
            value = (value << 8) | u32::from(octet);
        }
        let Some(mask) = self.mask() else {
            return false;
        };
        (value & mask) == (self.address & mask)
    }
}

#[uniffi::export]
pub fn prefer_endpoints(endpoints: Vec<String>, subnets: Vec<Subnet>) -> Vec<String> {
    let mut endpoints = endpoints;
    endpoints.sort_by_key(|endpoint| {
        if subnets.iter().any(|subnet| subnet.contains(endpoint)) {
            0
        } else {
            1
        }
    });
    endpoints.dedup();
    endpoints
}

#[uniffi::export]
pub fn classify_link(subnets: Option<Vec<Subnet>>, endpoint: Option<String>) -> Link {
    let Some(subnets) = subnets else {
        return Link::None;
    };
    if subnets.is_empty() {
        return Link::Wifi;
    }
    let on_tether = endpoint
        .and_then(|endpoint| SocketAddr::from_str(&endpoint).ok())
        .is_some_and(|address| subnets.iter().any(|subnet| subnet.contains_socket(address)));
    if on_tether { Link::Usb } else { Link::Tethered }
}

/// The equalizer a client may hand back: always three bands, clamped to the
/// shelf the core accepts, and never a panic on a short list.
fn normalize_eq(eq: &[i8]) -> [i8; 3] {
    [
        eq.first().copied().unwrap_or(0).clamp(-12, 12),
        eq.get(1).copied().unwrap_or(0).clamp(-12, 12),
        eq.get(2).copied().unwrap_or(0).clamp(-12, 12),
    ]
}

fn level_db_of(level: &SuppressionLevel) -> i8 {
    match level {
        SuppressionLevel::Light => 9,
        SuppressionLevel::Balanced => 18,
        SuppressionLevel::Max => 100,
        SuppressionLevel::CustomDb(db) => i8::try_from(*db).unwrap_or(i8::MAX),
    }
}

fn state_level(db: i8) -> StateSuppressionLevel {
    match db {
        9 => StateSuppressionLevel::Light,
        18 => StateSuppressionLevel::Balanced,
        100 => StateSuppressionLevel::Max,
        value => StateSuppressionLevel::CustomDb(
            CustomSuppressionDb::new(value.clamp(3, 100) as u8).unwrap_or_default(),
        ),
    }
}

/// UniFFI record -> state voice settings (clamped to the accepted ranges).
pub(crate) fn state_voice(settings: &VoiceSettings) -> StateVoiceSettings {
    let eq = normalize_eq(&settings.eq_db);
    StateVoiceSettings {
        suppression: match settings.suppression {
            Suppression::None => StateSuppression::None,
            Suppression::Rnnoise => StateSuppression::Rnnoise,
            Suppression::DeepFilterNet => StateSuppression::DeepFilterNet,
        },
        level: state_level(level_db_of(&settings.level)),
        voice_chain: StateVoiceChainConfig {
            high_pass: settings.voice_chain.high_pass,
            voice_gate_expander: settings.voice_chain.voice_gate_expander,
            auto_leveling: settings.voice_chain.auto_leveling,
        },
        eq_db: eq.map(|gain| GainDb::new(gain).unwrap_or_default()),
    }
}

/// State voice settings -> UniFFI record.
pub(crate) fn dto_voice(settings: &StateVoiceSettings) -> VoiceSettings {
    VoiceSettings {
        suppression: match settings.suppression {
            StateSuppression::None => Suppression::None,
            StateSuppression::Rnnoise => Suppression::Rnnoise,
            StateSuppression::DeepFilterNet => Suppression::DeepFilterNet,
        },
        level: match settings.level {
            StateSuppressionLevel::Light => SuppressionLevel::Light,
            StateSuppressionLevel::Balanced => SuppressionLevel::Balanced,
            StateSuppressionLevel::Max => SuppressionLevel::Max,
            StateSuppressionLevel::CustomDb(db) => SuppressionLevel::CustomDb(db.get()),
        },
        voice_chain: VoiceChainConfig {
            high_pass: settings.voice_chain.high_pass,
            voice_gate_expander: settings.voice_chain.voice_gate_expander,
            auto_leveling: settings.voice_chain.auto_leveling,
        },
        eq_db: settings.eq_db.map(|gain| gain.get()).to_vec(),
    }
}

#[uniffi::export]
pub fn voice_from_settings(settings: &VoiceSettings) -> VoiceDraft {
    let settings = state_voice(settings);
    VoiceDraft {
        suppression: dto_voice(&settings).suppression,
        level_db: settings.level.atten_lim_db() as i8,
        high_pass: settings.voice_chain.high_pass,
        voice_gate: settings.voice_chain.voice_gate_expander,
        auto_leveling: settings.voice_chain.auto_leveling,
        eq: settings.eq_db.map(|gain| gain.get()).to_vec(),
    }
}

#[uniffi::export]
pub fn voice_to_settings(draft: VoiceDraft) -> VoiceSettings {
    let state = StateVoiceSettings {
        suppression: match draft.suppression {
            Suppression::None => StateSuppression::None,
            Suppression::Rnnoise => StateSuppression::Rnnoise,
            Suppression::DeepFilterNet => StateSuppression::DeepFilterNet,
        },
        level: state_level(draft.level_db),
        voice_chain: StateVoiceChainConfig {
            high_pass: draft.high_pass,
            voice_gate_expander: draft.voice_gate,
            auto_leveling: draft.auto_leveling,
        },
        eq_db: normalize_eq(&draft.eq).map(|gain| GainDb::new(gain).unwrap_or_default()),
    };
    dto_voice(&state)
}

#[uniffi::export]
pub fn voice_rebase(
    actual: VoiceSettings,
    draft: VoiceDraft,
    dirty: Vec<VoiceField>,
) -> VoiceRebase {
    let actual_state = state_voice(&actual);
    let draft_eq = normalize_eq(&draft.eq);
    let pending: Vec<VoiceField> = dirty
        .into_iter()
        .filter(|field| match field {
            VoiceField::Suppression => dto_voice(&actual_state).suppression != draft.suppression,
            VoiceField::Level => actual_state.level.atten_lim_db() as i8 != draft.level_db,
            VoiceField::HighPass => actual_state.voice_chain.high_pass != draft.high_pass,
            VoiceField::VoiceGate => {
                actual_state.voice_chain.voice_gate_expander != draft.voice_gate
            }
            VoiceField::AutoLeveling => {
                actual_state.voice_chain.auto_leveling != draft.auto_leveling
            }
            VoiceField::EqLow => actual_state.eq_db[0].get() != draft_eq[0],
            VoiceField::EqMid => actual_state.eq_db[1].get() != draft_eq[1],
            VoiceField::EqHigh => actual_state.eq_db[2].get() != draft_eq[2],
        })
        .collect();
    let take = |field: VoiceField, draft_value: i64, actual_value: i64| -> i64 {
        if pending.contains(&field) {
            draft_value
        } else {
            actual_value
        }
    };
    let eq = (0..3)
        .map(|band| {
            let field = [VoiceField::EqLow, VoiceField::EqMid, VoiceField::EqHigh][band];
            let actual_value = actual_state.eq_db[band].get() as i64;
            take(field, draft_eq[band] as i64, actual_value) as i8
        })
        .collect::<Vec<i8>>();
    let rebased = VoiceDraft {
        suppression: if pending.contains(&VoiceField::Suppression) {
            draft.suppression
        } else {
            dto_voice(&actual_state).suppression
        },
        level_db: take(
            VoiceField::Level,
            draft.level_db as i64,
            actual_state.level.atten_lim_db() as i64,
        ) as i8,
        high_pass: if pending.contains(&VoiceField::HighPass) {
            draft.high_pass
        } else {
            actual_state.voice_chain.high_pass
        },
        voice_gate: if pending.contains(&VoiceField::VoiceGate) {
            draft.voice_gate
        } else {
            actual_state.voice_chain.voice_gate_expander
        },
        auto_leveling: if pending.contains(&VoiceField::AutoLeveling) {
            draft.auto_leveling
        } else {
            actual_state.voice_chain.auto_leveling
        },
        eq,
    };
    VoiceRebase {
        draft: rebased,
        pending,
    }
}

#[uniffi::export]
pub fn voice_apply_edit(draft: VoiceDraft, edit: VoiceEdit) -> VoiceDraft {
    let mut draft = draft;
    match edit {
        VoiceEdit::Suppression(suppression) => draft.suppression = suppression,
        VoiceEdit::Level(db) => draft.level_db = db.clamp(3, 100),
        VoiceEdit::HighPass(on) => draft.high_pass = on,
        VoiceEdit::VoiceGate(on) => draft.voice_gate = on,
        VoiceEdit::AutoLeveling(on) => draft.auto_leveling = on,
        VoiceEdit::Eq { band, gain } => {
            let mut eq = normalize_eq(&draft.eq);
            let band = band as usize % 3;
            eq[band] = gain.clamp(-12, 12);
            draft.eq = eq.to_vec();
        }
    }
    draft
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(eq: Vec<i8>) -> VoiceDraft {
        VoiceDraft {
            suppression: Suppression::None,
            level_db: 18,
            high_pass: true,
            voice_gate: false,
            auto_leveling: false,
            eq,
        }
    }

    #[test]
    fn a_short_or_overlong_eq_list_never_panics_and_is_clamped() {
        for eq in [vec![], vec![5], vec![1, 2, 3], vec![1, 2, 3, 4, 5]] {
            let settings = voice_to_settings(draft(eq.clone()));
            assert_eq!(settings.eq_db.len(), 3);
            assert!(settings.eq_db.iter().all(|band| (-12..=12).contains(band)));

            let rebased = voice_rebase(settings, draft(eq.clone()), vec![VoiceField::EqLow]);
            assert_eq!(rebased.draft.eq.len(), 3);

            let edited = voice_apply_edit(draft(eq.clone()), VoiceEdit::Eq { band: 2, gain: 100 });
            assert_eq!(edited.eq.len(), 3);
            assert!(edited.eq.iter().all(|band| (-12..=12).contains(band)));
        }
    }

    #[test]
    fn subnet_prefix_out_of_range_matches_nothing() {
        let endpoint = "192.168.1.20:47165";
        assert!(
            !Subnet {
                address: 0xc0a8_0100,
                prefix: 33
            }
            .contains(endpoint)
        );
        assert!(
            !Subnet {
                address: 0xc0a8_0100,
                prefix: 33
            }
            .contains_socket(endpoint.parse().unwrap())
        );
        assert!(
            Subnet {
                address: 0xc0a8_0100,
                prefix: 24
            }
            .contains(endpoint)
        );
    }

    #[test]
    fn a_missing_eq_band_defaults_to_zero_and_an_overload_is_clamped() {
        assert_eq!(voice_to_settings(draft(vec![5])).eq_db, [5, 0, 0]);
        let edited = voice_apply_edit(draft(vec![]), VoiceEdit::Eq { band: 2, gain: 100 });
        assert_eq!(edited.eq, vec![0, 0, 12]);
        let edited = voice_apply_edit(draft(vec![-99]), VoiceEdit::Eq { band: 3, gain: -99 });
        assert_eq!(edited.eq, vec![-12, 0, 0]);
    }
}
