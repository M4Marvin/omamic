//! The ViewModel: the whole app, as the shell renders it, in FFI types.
use super::{Model, Note, PairingView, UsbView, VoiceDraft, VoiceField};
use crate::engine::{Settings, Status};
use crate::identity::SavedComputer;
use crate::{Failure, SessionState};

/// The shell renders this and nothing else. `version` grows whenever the
/// view changes; `next_view` waits for one newer than the shell's last.
///
/// The engine's `Status` is here as-is, with the derived flags the Kotlin
/// `Snapshot` computed spelled out, so the shell computes nothing.
#[derive(Clone, uniffi::Record)]
pub struct UiView {
    pub version: u64,
    pub ready: bool,
    pub settings: Settings,
    pub status: Option<Status>,
    /// The engine state, Idle without a status.
    pub state: SessionState,

    pub connected: bool,
    pub pending: bool,
    pub audio_pending: bool,
    /// The session-level failure, if the screens should show one.
    pub error: Option<Failure>,
    pub microphone_error: Option<Failure>,
    pub listening_error: Option<Failure>,
    pub microphone_running: bool,
    pub listening_running: bool,
    pub revoked: bool,
    pub reconnect_allowed: bool,
    /// Another phone owns the audio: the toggles may take it over.
    pub in_use: bool,
    pub owner: Option<String>,
    pub generation: Option<u64>,
    pub owned: bool,
    /// The connected endpoint, if any.
    pub endpoint: Option<String>,
    pub paired: bool,
    pub desktop: Option<String>,
    pub saved: Vec<SavedComputer>,
    pub selected: Option<String>,
    pub nearby: Vec<super::Computer>,
    pub incompatible: Vec<super::Computer>,
    pub pairing: Option<PairingView>,
    pub trusted: bool,
    pub discovering: bool,
    pub quiet: bool,
    pub usb: UsbView,
    /// How the connected endpoint is reached, classified from the subnets.
    pub link: crate::ui::Link,
    /// The voice card's draft and the fields still waiting for the echo.
    pub voice_draft: Option<VoiceDraft>,
    pub voice_pending: Vec<VoiceField>,
    pub message: Option<Note>,
}

impl Default for UiView {
    fn default() -> Self {
        Self::of(0, &Model::default())
    }
}

impl UiView {
    /// The view of the Model, which the shell treats as immutable.
    pub fn of(version: u64, model: &Model) -> Self {
        let status = model.session.status.clone();
        let state = status
            .as_ref()
            .map(|s| s.state)
            .unwrap_or(SessionState::Idle);
        let connected = matches!(state, SessionState::Authenticated | SessionState::Streaming);
        let owner = status
            .as_ref()
            .and_then(|s| s.owner.as_deref())
            .filter(|owner| !owner.trim().is_empty());
        let in_use = connected && owner.is_some() && !status.as_ref().is_some_and(|s| s.owned);
        Self {
            version,
            ready: model.ready,
            settings: model.settings.clone(),
            status: status.clone(),
            state,
            connected,
            pending: model.session.pending,
            audio_pending: model.session.audio_pending,
            error: model.session.error.clone(),
            microphone_error: model.session.direction_errors[0].clone(),
            listening_error: model.session.direction_errors[1].clone(),
            microphone_running: status.as_ref().is_some_and(|s| s.microphone.running),
            listening_running: status.as_ref().is_some_and(|s| s.listening.running),
            revoked: status.as_ref().is_some_and(|s| s.revoked),
            reconnect_allowed: status.as_ref().map(|s| s.reconnect_allowed).unwrap_or(true),
            in_use,
            owner: owner.map(str::to_string),
            generation: status.as_ref().and_then(|s| s.ownership_generation),
            owned: status.as_ref().is_some_and(|s| s.owned),
            endpoint: status
                .as_ref()
                .and_then(|s| s.connected_endpoint.map(|e| e.to_string())),
            paired: model.paired,
            desktop: model.desktop.map(|endpoint| endpoint.to_string()),
            saved: model.saved.clone(),
            selected: model.selected.clone(),
            nearby: model.nearby.clone(),
            incompatible: model.incompatible.clone(),
            pairing: model.pairing.clone(),
            trusted: model.trusted,
            discovering: model.discovering,
            quiet: model.quiet,
            usb: model.usb.clone(),
            link: crate::ui::usb::link_of(
                &model.usb,
                status
                    .as_ref()
                    .and_then(|s| s.connected_endpoint.map(|e| e.to_string())),
            ),
            voice_draft: model.voice_draft.clone(),
            voice_pending: model.voice_dirty.clone(),
            message: model.message.clone(),
        }
    }
}
