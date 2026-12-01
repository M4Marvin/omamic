//! The events: what the person did and what the platform answered.
use super::{Computer, Subnet, UsbEndpoint};
use crate::Failure;
use crate::engine::Settings;

#[derive(uniffi::Enum)]
#[allow(
    clippy::large_enum_variant,
    reason = "the FFI enum mirrors the events the shell sends; boxing would complicate every binding for a few hundred bytes"
)]
pub enum Event {
    /// The app came up: load the stored identity and preferences.
    Start,
    /// What this phone calls itself, for pairing; the shell reads
    /// `Build.MODEL`.
    DeviceName {
        name: String,
    },
    /// The screens became visible or hidden.
    Visible(bool),
    StartDiscovery,
    RefreshDiscovery,
    /// The person tapped a nearby computer (or typed an address) to pair.
    Pair {
        computer: Computer,
    },
    /// The person saw the code their computer showed.
    PairConfirm,
    PairCancel,
    /// The person chose another saved computer to use.
    Select {
        fingerprint: String,
    },
    Forget,
    /// Try the connection again.
    Connect,
    /// The microphone or listening toggles.
    Mic(bool),
    Listen(bool),
    /// The screens' mute toggle. It applies while the microphone direction
    /// is on, even before its stream runs; the engine restarts the stream
    /// muted or unmuted on the apply.
    Mute(bool),
    /// An optimistic settings edit (volume slider, recording mode).
    EditSettings {
        settings: Settings,
    },
    /// Push the optimistic settings through (slider released).
    ApplySettings,
    /// Pairing without the code confirmation, for trusted networks.
    SetTrusted(bool),
    /// A voice-processing change from the voice card.
    VoiceEdit {
        edit: VoiceEdit,
    },
    /// Which computer output to mirror.
    Route {
        revision: u64,
        route: crate::Route,
    },
    // Platform answers, as events.
    /// The stored identity (or none, for a fresh phone).
    IdentityLoaded {
        stored: Option<Vec<u8>>,
    },
    /// The stored preferences.
    PrefsLoaded {
        source: Option<i32>,
        playback_gain: Option<f32>,
        reconnect: Option<bool>,
        trusted: Option<bool>,
    },
    /// The permission gate answered; all the asked-for ones are granted.
    PermissionOutcome {
        granted: bool,
        local_network: bool,
    },
    /// Pull the routes afresh, as the screens did before showing choices.
    RefreshRoutes,
    /// The service started with these settings (or failed to promote).
    ServiceStarted {
        ok: bool,
        settings: Settings,
    },
    /// The service was asked to stop or mute from its notification.
    ServiceStop,
    ServiceMute,
    /// Audio devices went away; the ids are Android device ids.
    DevicesRemoved {
        ids: Vec<i32>,
    },
    /// Discovery answered with the computers it sees.
    DiscoveryResults {
        nearby: Vec<Computer>,
    },
    /// Discovery failed for good; the detail is the platform's own words.
    DiscoveryFailed {
        detail: String,
    },
    /// The selected computer was found at an address (USB or reconnect lookup).
    Discovered {
        fingerprint: String,
        endpoint: String,
    },
    /// The USB tether state changed; the endpoint is the address the
    /// shell's raw lookup found for the selected computer, if any.
    UsbChanged {
        subnets: Option<Vec<Subnet>>,
        endpoint: Option<UsbEndpoint>,
    },
    /// The engine published a status.
    EngineStatus {
        update: crate::StatusUpdate,
    },
    /// The once-a-second tick, for the reconnect cadence.
    Tick,
    /// The engine closed under the core.
    EngineClosed,
    /// The engine is at an error the commands produced.
    EngineFailed {
        failure: Failure,
    },
    // Pairing answers, from the pairing thread.
    PairingUpdate {
        view: PairingView,
    },
    PairAccepted {
        name: String,
        certificate: Vec<u8>,
        endpoint: String,
        fingerprint: String,
    },
    PairingFinished {
        note: Option<Note>,
    },
}

/// A voice-processing edit from the voice card, one field at a time.
#[derive(Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceEdit {
    Suppression(crate::Suppression),
    AutoLevel(bool),
    Eq { band: u8, gain: i8 },
    Sensitivity(SensitivityMode),
    Threshold(i8),
}

/// The input-sensitivity modes, as the voice card shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SensitivityMode {
    Off,
    Automatic,
    Manual,
}

/// The pairing's shell-facing view, as it progresses.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairingView {
    pub name: String,
    pub code: Option<String>,
    pub confirm: bool,
}

/// A one-off note the shell words and shows.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct Note {
    pub kind: NoteKind,
    pub detail: Option<String>,
}

/// Every note the screens can show, with its optional detail.
#[derive(Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NoteKind {
    PairedWith,
    PairingCancelled,
    PairingFailed,
    ComputerForgotten,
    ComputerForgetFailed,
    ComputerSelectFailed,
    ServiceStopped,
    DeviceDisconnected,
    DirectionsStopped,
    PermissionDenied,
    LocalNetworkNeeded,
    MessagePairFirst,
    DiscoveryUnavailable,
    DiscoveryFailed,
    AddressTimedOut,
    AddressFailed,
    AddressUnavailable,
    AddressUnavailableCode,
    ErrorText,
}
