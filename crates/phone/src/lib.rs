//! The phone's side of omamic and the API its app calls. UniFFI generates the
//! app's side of that API.
//!
//! The modules are public so a Rust UI can call the same API in process; the
//! UniFFI surface is unchanged.
#[cfg(target_os = "android")]
mod android;
pub mod audio;
pub mod engine;
pub mod failure;
pub mod helpers;
#[cfg(not(target_os = "android"))]
mod host;
pub mod identity;
pub mod pairing;

#[cfg(target_os = "android")]
use android as platform;
#[cfg(not(target_os = "android"))]
use host as platform;

pub use identity::Identity;
use std::net::SocketAddr;

/// Re-exports so a Rust UI sees the same names the bindings do.
pub use engine::{
    Direction, Engine, SessionState, Settings, Status, StatusUpdate, changes_audio_path,
    is_capture_source,
};
pub use failure::Failure;
pub use helpers::*;
pub use identity::SavedComputer;
pub use identity::{
    registry_create, registry_forget, registry_phone, registry_remember, registry_saved,
    registry_select, registry_selected, registry_update_address,
};
pub use omamic_core::protocol::{
    Code, DesktopRoutes, Endpoint, Route, Suppression, SuppressionLevel, VoiceChainConfig,
    VoiceRuntime, VoiceSettings,
};
pub use pairing::{Pairing, PairingState, PairingTarget, manual_endpoint, parse_pairing_uri};

uniffi::setup_scaffolding!();

uniffi::custom_type!(SocketAddr, String, {
    remote,
    lower: |address| address.to_string(),
    try_lift: |text| Ok(text.parse()?),
});

/// What the computer advertises as `v` over mDNS.
#[uniffi::export]
pub fn protocol_version() -> u8 {
    omamic_core::protocol::VERSION
}

/// The port a computer listens on unless it advertises another.
#[uniffi::export]
pub fn default_port() -> u16 {
    omamic_core::protocol::PORT
}

/// The mDNS host name of the computer with this certificate fingerprint.
#[uniffi::export]
pub fn mdns_host(fingerprint: String) -> Option<String> {
    omamic_core::protocol::mdns_host(&fingerprint)
}

type EqualizerGains = [i8; 3];

uniffi::custom_type!(EqualizerGains, Vec<i8>, {
    remote,
    lower: |gains| gains.to_vec(),
    try_lift: |gains| {
        gains
            .try_into()
            .map_err(|_| uniffi::deps::anyhow::anyhow!("an equalizer has three bands"))
    },
});

#[uniffi::remote(Enum)]
enum Code {
    Busy,
    Unauthorized,
    Unsupported,
    Invalid,
    RevisionConflict,
    RouteConflict,
}

#[uniffi::remote(Enum)]
enum Route {
    Mirror { name: Option<String> },
}

#[uniffi::remote(Enum)]
enum Suppression {
    None,
    Rnnoise,
    DeepFilterNet,
    DpdfNet,
}

#[uniffi::remote(Enum)]
enum SuppressionLevel {
    Light,
    Balanced,
    Max,
    CustomDb(u8),
}

#[uniffi::remote(Record)]
struct VoiceChainConfig {
    high_pass: bool,
    voice_gate_expander: bool,
    auto_leveling: bool,
}

#[uniffi::remote(Enum)]
enum VoiceRuntime {
    Off,
    Active,
    Bypassed,
    Recovering,
}

#[uniffi::remote(Record)]
struct VoiceSettings {
    suppression: Suppression,
    level: SuppressionLevel,
    voice_chain: VoiceChainConfig,
    eq_db: EqualizerGains,
}

#[uniffi::remote(Record)]
struct Endpoint {
    name: String,
    label: String,
}

#[uniffi::remote(Record)]
struct DesktopRoutes {
    voice_runtime: Option<VoiceRuntime>,
    mic_available: Option<bool>,
    platform: String,
    name: String,
    endpoints: Vec<Endpoint>,
    effective: Option<Route>,
    resolved: Option<String>,
    revision: u64,
    voice: VoiceSettings,
    suppression_algorithms: Vec<Suppression>,
}
