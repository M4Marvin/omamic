//! The Model: all the app state in one place, changed only by `update`.
use super::{Note, PairingView, SensitivityMode, VoiceField};
use crate::engine::Settings;
use crate::identity::SavedComputer;
use crate::{Failure, Status};
use std::net::SocketAddr;

/// The Model as Kotlin's `UiState` plus the service's `SessionStatus`.
#[derive(Clone, Default, PartialEq)]
pub struct Model {
    /// The stored registry bytes, the engine's own format; the shell keeps
    /// them encrypted, the core changes them through the registry functions.
    pub stored_identity: Option<Vec<u8>>,
    /// The first view is loaded; the shell's splash can drop.
    pub ready: bool,
    /// The settings the screens show, engine echo merged with optimistic edits.
    pub settings: Settings,
    /// The engine's last published session, plus what the shell has to say.
    pub session: SessionView,
    /// A computer is pinned and selected.
    pub paired: bool,
    /// The selected computer's saved address.
    pub desktop: Option<SocketAddr>,
    pub saved: Vec<SavedComputer>,
    pub selected: Option<String>,
    /// Discovery results, as the shell reported them.
    pub nearby: Vec<Computer>,
    pub incompatible: Vec<Computer>,
    /// The pairing in flight, if any.
    pub pairing: Option<PairingView>,
    pub trusted: bool,
    pub discovering: bool,
    /// Error banners hush while a background reconnect is under way.
    pub quiet: bool,
    pub usb: UsbView,
    /// A one-off note for the screens, as typed state for the shell to word.
    pub message: Option<Note>,
    /// Settings waiting for their permission gate to answer.
    pub pending_authorization: Option<Settings>,
    /// The newest engine status version the model has taken.
    pub shown_version: u64,
    /// What this phone calls itself when pairing; the shell provides it.
    pub device_name: Option<String>,
    /// A Wi-Fi address to fall back to when the tether goes away.
    pub wifi_fallback: Option<String>,
    /// Which of the selected computer's addresses the retry tries next.
    pub address_attempt: usize,
    /// The reconnect cadence: failures so far, and when the last attempt ran.
    pub retry_failures: u32,
    pub last_attempt: Option<std::time::Instant>,
    /// The voice card's draft and the fields the computer has not echoed.
    pub voice_draft: Option<VoiceDraft>,
    pub voice_dirty: Vec<VoiceField>,
}

impl Model {
    /// The model with the per-packet readings and the reconnect bookkeeping
    /// normalized away: what a fold must change to grow the view's version.
    /// The readings keep riding the view itself (the diagnostics screen
    /// reads them there), they just cannot bump it.
    pub fn settled(&self) -> Self {
        let mut settled = self.clone();
        if let Some(status) = &mut settled.session.status {
            *status = status.settled();
        }
        settled.address_attempt = 0;
        settled.retry_failures = 0;
        settled.last_attempt = None;
        // The gate's own bookkeeping: every status fold moves it, settled
        // or not.
        settled.shown_version = 0;
        settled
    }
}

/// The session's published view: engine status plus the app's own annotations.
#[derive(Clone, Default, PartialEq)]
pub struct SessionView {
    pub status: Option<Status>,
    pub pending: bool,
    pub audio_pending: bool,
    pub error: Option<Failure>,
    /// Per-direction errors, 0 = microphone, 1 = listening.
    pub direction_errors: [Option<Failure>; 2],
}

/// A computer seen on the network, as discovery reported it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Computer {
    pub name: String,
    pub fingerprint: String,
    pub endpoint: String,
    pub endpoints: Vec<String>,
    /// The protocol version the computer advertised.
    pub version: String,
}

impl Computer {
    /// Speaks the protocol this app speaks.
    pub fn compatible(&self) -> bool {
        self.version == crate::protocol_version().to_string()
    }

    /// Speaks a later protocol than this app.
    pub fn newer(&self) -> bool {
        self.version
            .parse::<u32>()
            .is_ok_and(|version| version > u32::from(crate::protocol_version()))
    }
}

/// The voice card's draft, as the screens show it while the computer has
/// not confirmed every field yet.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceDraft {
    pub suppression: crate::Suppression,
    pub auto_level: bool,
    pub eq: Vec<i8>,
    pub sensitivity: SensitivityMode,
    pub threshold: i8,
}

/// What the phone knows about USB tethering; subnets unknown until the first
/// look, like the Kotlin `UsbLink`.
#[derive(Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct UsbView {
    pub subnets: Option<Vec<Subnet>>,
    /// The selected computer's fingerprint and its tether address.
    pub endpoint: Option<UsbEndpoint>,
}

/// How the phone reaches the computer; Tethered is Wi-Fi while a USB
/// tether is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum Link {
    #[default]
    None,
    Usb,
    Tethered,
    Wifi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Subnet {
    /// The subnet's address as a big-endian integer.
    pub address: u32,
    pub prefix: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UsbEndpoint {
    pub fingerprint: String,
    pub endpoint: String,
}
