//! Pure sans-IO domain foundation for omamic wire v3.
//!
//! This crate has no clocks, locks, threads, sockets, or entropy: every
//! function takes time, identity, and randomness as explicit arguments, and
//! `clippy.toml` makes the ambient alternatives compile-time errors. Legacy
//! crates (`omamic-core`, `omamic`, `omamic-phone`) keep running wire v2
//! until the cutover layers replace them with this crate.
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_types, clippy::disallowed_methods)]

pub mod desktop;
pub mod pairing_uri;
pub mod phone;
pub mod registry;
pub mod sas;
pub mod session;
pub mod trust;
pub mod types;
pub mod wire;

pub use desktop::{DesktopConfig, DesktopCore, DesktopEffect, DesktopEvent, DesktopSnapshot};
pub use pairing_uri::{PairingToken, PairingUri};
pub use phone::{PhoneCore, PhoneEffect, PhoneEvent, PhoneSnapshot};
pub use registry::{PhoneRegistry, SavedDesktop};
pub use session::StreamSession;
pub use trust::{SavedPeer, TrustStore};
pub use types::{
    ConnId, CustomSuppressionDb, DeviceId, DisplayName, Endpoint, EndpointList, EndpointText,
    Epoch, Fingerprint, GainDb, Generation, MonoMs, OpId, PairToken, PlatformText, ReqId, Revision,
    UnixSecs, VoiceSettings,
};
pub use wire::{ClientMessage, ClientRecord, ServerPush, ServerRecord, ServerReply};
