//! The effects: what must happen outside `update`. Engine operations run
//! in-core on the control thread; platform requests are handed to the Kotlin
//! shell, whose results come back as events.
use super::{UsbEndpoint, UsbView};
use crate::engine::Settings;

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum Effect {
    // Platform requests, for the shell to execute.
    /// Ask Android for permissions; one outcome event follows.
    RequestPermissions {
        microphone: bool,
        notifications: bool,
        local_network: bool,
    },
    /// Start (or act on) the foreground service.
    ServiceStart {
        action: ServiceAction,
        settings: Option<Settings>,
    },
    /// Bring the service to the foreground with these types.
    ServicePromote {
        settings: Settings,
    },
    /// Update the ongoing notification.
    ServiceNotify {
        state: ServiceState,
        microphone_running: bool,
        muted: bool,
        listening_running: bool,
    },
    /// Drop the notification and the foreground state.
    ServiceRemoveForeground,
    /// The service may stop itself.
    ServiceStop,
    /// The wake and wifi locks, held exactly while audio flows.
    HoldLocks,
    ReleaseLocks,
    /// The Wi-Fi multicast lock, held while browsing.
    MulticastLock {
        acquire: bool,
    },
    /// Persist a preference patch; fire and forget.
    WritePrefs {
        source: Option<i32>,
        playback_gain: Option<f32>,
        reconnect: Option<bool>,
        trusted: Option<bool>,
    },
    /// Persist the protected identity bytes.
    SaveIdentity {
        stored: Vec<u8>,
    },
    /// Read the stored identity; one `IdentityLoaded` event follows.
    LoadIdentity,
    /// Read the stored preferences; one `PrefsLoaded` event follows.
    LoadPrefs,
    /// Browse (or stop) for computers; `reconnect` is the quiet lookup.
    Discover {
        start: bool,
        reconnect: bool,
    },
    /// Open the OS tethering settings.
    OpenTetherSettings,
    /// Look at USB tethering again; the shell enumerates and resolves.
    CheckUsb,
    /// Copy text to the clipboard.
    CopyText {
        text: String,
    },
    /// Open a URL.
    OpenUri {
        uri: String,
    },
    /// An engine operation; the core executes these itself and they never
    /// reach the shell.
    Engine(EngineOp),
}

/// The service intents, as the Kotlin service dispatches them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceAction {
    Start,
    Stop,
    Mute,
}

/// What the notification says, in the order the shell shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceState {
    Idle,
    Connected,
    Streaming,
    Reconnecting,
}

/// The engine operations the core runs itself, on its control thread.
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum EngineOp {
    /// The control thread learns the stored registry here.
    SetIdentity {
        stored: Vec<u8>,
    },
    /// Run a pairing against this computer, with the phone's name.
    Pair {
        computer: super::Computer,
        trusted: bool,
        name: String,
    },
    PairConfirm,
    PairCancel,
    Connect,
    ConnectAt {
        endpoint: String,
    },
    Apply {
        settings: Settings,
    },
    Stop,
    RefreshRoutes,
    RefreshReadings,
    Route {
        revision: u64,
        route: crate::Route,
    },
    Voice {
        revision: u64,
        voice: crate::VoiceSettings,
    },
    Forget,
    Address {
        endpoint: String,
    },
    Disconnect,
    Dispose,
}

/// The shell's answer to `LoadIdentity` was folded into `Event`; this keeps
/// the USB view's types close to where they are used.
pub type UsbSnapshot = UsbView;
pub type UsbEndpointSnapshot = UsbEndpoint;
