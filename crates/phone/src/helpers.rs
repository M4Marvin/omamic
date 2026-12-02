//! Stateless helpers the Android shell uses after the Elm runtime was removed.
//! They contain no state, no threads, and no effects.

use crate::{InputSensitivity, Suppression};
use omamic_core::protocol::VoiceSettings;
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

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Computer {
    pub name: String,
    pub fingerprint: String,
    pub endpoint: String,
    pub endpoints: Vec<String>,
    pub version: String,
}

impl Computer {
    pub fn compatible(&self) -> bool {
        self.version == crate::protocol_version().to_string()
    }

    pub fn newer(&self) -> bool {
        self.version
            .parse::<u32>()
            .is_ok_and(|version| version > u32::from(crate::protocol_version()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SensitivityMode {
    Off,
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceEdit {
    Suppression(Suppression),
    AutoLevel(bool),
    Eq { band: u8, gain: i8 },
    Sensitivity(SensitivityMode),
    Threshold(i8),
}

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

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceDraft {
    pub suppression: Suppression,
    pub auto_level: bool,
    pub eq: Vec<i8>,
    pub sensitivity: SensitivityMode,
    pub threshold: i8,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceRebase {
    pub draft: VoiceDraft,
    pub pending: Vec<VoiceField>,
}

impl Subnet {
    pub fn contains_socket(&self, endpoint: SocketAddr) -> bool {
        let IpAddr::V4(ip) = endpoint.ip() else {
            return false;
        };
        let value = u32::from(ip);
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
        };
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
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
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

#[uniffi::export]
pub fn voice_from_settings(settings: &VoiceSettings) -> VoiceDraft {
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

#[uniffi::export]
pub fn voice_to_settings(draft: VoiceDraft) -> VoiceSettings {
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

#[uniffi::export]
pub fn voice_rebase(
    actual: VoiceSettings,
    draft: VoiceDraft,
    dirty: Vec<VoiceField>,
) -> VoiceRebase {
    // Keep the original rebase algorithm.
    let pending: Vec<VoiceField> = dirty
        .into_iter()
        .filter(|field| match field {
            VoiceField::Suppression => actual.suppression != draft.suppression,
            VoiceField::Level => actual.auto_level != draft.auto_level,
            VoiceField::EqLow => actual.eq_db[0] != draft.eq[0],
            VoiceField::EqMid => actual.eq_db[1] != draft.eq[1],
            VoiceField::EqHigh => actual.eq_db[2] != draft.eq[2],
            VoiceField::Sensitivity => {
                let actual_sensitivity = match actual.input_sensitivity {
                    InputSensitivity::Automatic => SensitivityMode::Automatic,
                    InputSensitivity::Manual(_) => SensitivityMode::Manual,
                    InputSensitivity::Off => SensitivityMode::Off,
                };
                actual_sensitivity != draft.sensitivity
            }
            VoiceField::Threshold => {
                let actual_threshold = match actual.input_sensitivity {
                    InputSensitivity::Manual(threshold) => threshold.clamp(-60, -20),
                    _ => -40,
                };
                actual_threshold != draft.threshold
            }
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
            let actual_value = actual.eq_db[band] as i64;
            take(field, draft.eq[band] as i64, actual_value) as i8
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
        VoiceEdit::AutoLevel(level) => draft.auto_level = level,
        VoiceEdit::Eq { band, gain } => {
            let band = band as usize % 3;
            draft.eq[band] = gain.clamp(-12, 12);
        }
        VoiceEdit::Sensitivity(sensitivity) => draft.sensitivity = sensitivity,
        VoiceEdit::Threshold(threshold) => draft.threshold = threshold.clamp(-60, -20),
    }
    draft
}
