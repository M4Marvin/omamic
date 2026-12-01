//! `update`: the app's decisions. One event in, the model changed and the
//! effects to run out. Pure where the Kotlin app's `SessionViewModel` was,
//! and the single place its `SessionService` decisions now live.
use super::usb::prefer;
use super::{Effect, EngineOp, Event, Model, Note, NoteKind, ServiceAction, ServiceState};

/// Runs one event, mutating the model, returning the effects to run.
pub fn update(model: &mut Model, event: Event) -> Vec<Effect> {
    let mut effects = Vec::new();
    match event {
        Event::Start => {
            effects.push(Effect::LoadIdentity);
            effects.push(Effect::LoadPrefs);
            effects.push(Effect::Discover {
                start: true,
                reconnect: false,
            });
            effects.push(Effect::CheckUsb);
        }
        Event::DeviceName { name } => {
            model.device_name = Some(name);
        }
        Event::Visible(visible) => {
            if visible {
                if reconnect_if_idle(model) {
                    effects.push(Effect::Discover {
                        start: false,
                        reconnect: false,
                    });
                }
            } else {
                // The idle close happens on the control thread's timer; the
                // core just stops asking for the tether while idle.
            }
        }
        Event::StartDiscovery => {
            model.discovering = true;
            model.message = None;
            effects.push(Effect::MulticastLock { acquire: true });
            effects.push(Effect::Discover {
                start: true,
                reconnect: false,
            });
        }
        Event::RefreshDiscovery => {
            model.discovering = true;
            effects.push(Effect::Discover {
                start: true,
                reconnect: false,
            });
        }
        Event::IdentityLoaded { stored } => {
            let Some(stored) = stored else {
                // A fresh phone: create its identity and store it protected.
                match crate::registry_create() {
                    Ok(fresh) => {
                        effects.push(Effect::SaveIdentity {
                            stored: fresh.clone(),
                        });
                        effects.push(Effect::Engine(EngineOp::SetIdentity {
                            stored: fresh.clone(),
                        }));
                        model.stored_identity = Some(fresh);
                    }
                    Err(failure) => {
                        model.message = Some(Note {
                            kind: NoteKind::ErrorText,
                            detail: Some(failure.to_string()),
                        });
                    }
                }
                model.ready = true;
                return effects;
            };
            model.stored_identity = Some(stored.clone());
            effects.push(Effect::Engine(EngineOp::SetIdentity {
                stored: stored.clone(),
            }));
            match crate::registry_phone(stored) {
                Ok(identity) => {
                    model.paired = !identity.desktop.is_empty();
                    model.desktop = (model.paired).then_some(identity.endpoint);
                    if let Ok(saved) = crate::registry_saved(model.stored_identity.clone().unwrap())
                    {
                        model.saved = saved;
                    }
                    model.selected =
                        crate::registry_selected(model.stored_identity.clone().unwrap())
                            .ok()
                            .flatten();
                }
                Err(failure) => {
                    model.message = Some(Note {
                        kind: NoteKind::ErrorText,
                        detail: Some(failure.to_string()),
                    });
                }
            }
            model.ready = true;
        }
        Event::PrefsLoaded {
            source,
            playback_gain,
            reconnect,
            trusted,
        } => {
            model.settings.source = source.unwrap_or(model.settings.source);
            model.settings.playback_gain = playback_gain.unwrap_or(model.settings.playback_gain);
            model.settings.reconnect = reconnect.unwrap_or(model.settings.reconnect);
            model.trusted = trusted.unwrap_or(true);
        }
        Event::Mic(on) => {
            if !model.paired {
                model.message = Some(Note {
                    kind: NoteKind::MessagePairFirst,
                    detail: None,
                });
                return effects;
            }
            let mut settings = model.settings.clone();
            settings.mic = on;
            settings.muted = false;
            settings.input = 0;
            settings.output = 0;
            settings.takeover = generation_when_in_use(model);
            authorize(settings, &mut effects, model);
        }
        Event::Listen(on) => {
            if !model.paired {
                model.message = Some(Note {
                    kind: NoteKind::MessagePairFirst,
                    detail: None,
                });
                return effects;
            }
            let mut settings = model.settings.clone();
            settings.playback = on;
            settings.input = 0;
            settings.output = 0;
            settings.takeover = generation_when_in_use(model);
            authorize(settings, &mut effects, model);
        }
        Event::Mute(muted) => mute(model, muted, &mut effects),
        Event::EditSettings { settings } => {
            model.settings = settings.clone();
            model.message = None;
            // Persist only the user-chosen knobs, as `Preferences` did.
            effects.push(Effect::WritePrefs {
                source: Some(settings.source),
                playback_gain: Some(settings.playback_gain),
                reconnect: Some(settings.reconnect),
                trusted: None,
            });
        }
        Event::ApplySettings => {
            let settings = model.settings.clone();
            // Apply whatever the screens chose, including both directions
            // off: turning the last one off must reach the engine, or it
            // keeps the old desired (and its streams and its dial) forever.
            effects.push(Effect::Engine(EngineOp::Apply {
                settings: settings.clone(),
            }));
            model.session.pending = settings.mic || settings.playback;
            model.session.audio_pending = false;
        }
        Event::PermissionOutcome {
            granted,
            local_network,
        } => {
            let pending = model.pending_authorization.take();
            match (granted, pending) {
                (true, Some(settings)) => {
                    effects.push(Effect::ServiceStart {
                        action: ServiceAction::Start,
                        settings: Some(settings),
                    });
                }
                (true, None) => {}
                (false, _) => {
                    model.session.pending = false;
                    model.session.audio_pending = false;
                    model.message = Some(Note {
                        kind: if local_network {
                            NoteKind::LocalNetworkNeeded
                        } else {
                            NoteKind::PermissionDenied
                        },
                        detail: None,
                    });
                }
            }
        }
        Event::RefreshRoutes => {
            effects.push(Effect::Engine(EngineOp::RefreshRoutes));
        }
        Event::SetTrusted(value) => {
            model.trusted = value;
            effects.push(Effect::WritePrefs {
                source: None,
                playback_gain: None,
                reconnect: None,
                trusted: Some(value),
            });
        }
        Event::Pair { computer } => {
            model.quiet = false;
            model.pairing = Some(super::PairingView {
                name: computer.name.clone(),
                code: None,
                confirm: false,
            });
            let name = model
                .device_name
                .clone()
                .unwrap_or_else(|| "omamic phone".into());
            effects.push(Effect::Engine(EngineOp::Pair {
                computer,
                trusted: model.trusted,
                name,
            }));
        }
        Event::PairConfirm => {
            effects.push(Effect::Engine(EngineOp::PairConfirm));
        }
        Event::PairCancel => {
            effects.push(Effect::Engine(EngineOp::PairCancel));
            model.pairing = None;
        }
        Event::PairingUpdate { view } => {
            if let Some(pairing) = &mut model.pairing {
                pairing.code = view.code.clone();
                pairing.confirm = view.confirm;
            }
        }
        Event::PairAccepted {
            name,
            certificate,
            endpoint,
            fingerprint,
        } => {
            // Pin the computer, then connect, as the pairing job did.
            if let Some(stored) = model.stored_identity.clone() {
                match crate::registry_remember(
                    stored,
                    name.clone(),
                    certificate,
                    endpoint
                        .parse()
                        .unwrap_or_else(|_| crate::identity::default_endpoint()),
                ) {
                    Ok(stored) => {
                        effects.push(Effect::SaveIdentity {
                            stored: stored.clone(),
                        });
                        effects.push(Effect::Engine(EngineOp::SetIdentity {
                            stored: stored.clone(),
                        }));
                        model.stored_identity = Some(stored);
                        if let Ok(saved) =
                            crate::registry_saved(model.stored_identity.clone().unwrap())
                        {
                            model.saved = saved;
                        }
                    }
                    Err(failure) => {
                        model.message = Some(Note {
                            kind: NoteKind::ErrorText,
                            detail: Some(failure.to_string()),
                        });
                    }
                }
            }
            model.selected = Some(fingerprint.clone());
            model.paired = true;
            model.desktop = endpoint.parse().ok();
            model.pairing = None;
            model.message = Some(Note {
                kind: NoteKind::PairedWith,
                detail: Some(name),
            });
            effects.push(Effect::Engine(EngineOp::Connect));
        }
        Event::PairingFinished { note } => {
            model.pairing = None;
            if let Some(note) = note {
                model.message = Some(note);
            }
        }
        Event::Connect => {
            model.quiet = false;
            effects.push(Effect::Engine(EngineOp::Connect));
        }
        Event::Select { fingerprint } => {
            let Some(stored) = model.stored_identity.clone() else {
                return effects;
            };
            effects.push(Effect::Engine(EngineOp::Disconnect));
            match crate::registry_select(stored, fingerprint.clone()) {
                Ok(stored) => {
                    effects.push(Effect::SaveIdentity {
                        stored: stored.clone(),
                    });
                    effects.push(Effect::Engine(EngineOp::SetIdentity {
                        stored: stored.clone(),
                    }));
                    model.stored_identity = Some(stored);
                }
                Err(failure) => {
                    model.message = Some(Note {
                        kind: NoteKind::ComputerSelectFailed,
                        detail: Some(failure.to_string()),
                    });
                    return effects;
                }
            }
            let computer = model
                .saved
                .iter()
                .find(|c| c.fingerprint == fingerprint)
                .cloned();
            model.selected = Some(fingerprint.clone());
            model.paired = true;
            model.desktop = computer.map(|c| c.endpoint);
            model.message = None;
            effects.push(Effect::Engine(EngineOp::Connect));
        }
        Event::Forget => {
            let (Some(selected), Some(stored)) =
                (model.selected.clone(), model.stored_identity.clone())
            else {
                return effects;
            };
            effects.push(Effect::Engine(EngineOp::Forget));
            effects.push(Effect::Engine(EngineOp::Disconnect));
            match crate::registry_forget(stored, selected) {
                Ok(stored) => {
                    effects.push(Effect::SaveIdentity {
                        stored: stored.clone(),
                    });
                    model.stored_identity = Some(stored);
                }
                Err(failure) => {
                    model.message = Some(Note {
                        kind: NoteKind::ComputerForgetFailed,
                        detail: Some(failure.to_string()),
                    });
                }
            }
            if let Ok(saved) = crate::registry_saved(model.stored_identity.clone().unwrap()) {
                model.saved = saved;
            }
            model.selected = None;
            model.paired = false;
            model.desktop = None;
            model.settings.mic = false;
            model.settings.playback = false;
            model.message = Some(Note {
                kind: NoteKind::ComputerForgotten,
                detail: None,
            });
        }
        Event::DiscoveryResults { nearby } => {
            let selected = model.selected.clone();
            let selected_usb = model
                .usb
                .endpoint
                .as_ref()
                .filter(|usb| Some(usb.fingerprint.as_str()) == selected.as_deref())
                .map(|usb| usb.endpoint.clone());
            let subnets = model.usb.subnets.clone().unwrap_or_default();
            let mut candidates: Vec<super::Computer> = nearby
                .iter()
                .filter(|computer| computer.compatible())
                .map(|computer| {
                    if Some(&computer.fingerprint) == selected.as_ref() {
                        let mut computer = computer.clone();
                        if let Some(usb) = &selected_usb
                            && !computer.endpoints.contains(usb)
                        {
                            computer.endpoints.push(usb.clone());
                        }
                        prefer(vec![computer], &subnets).remove(0)
                    } else {
                        computer.clone()
                    }
                })
                .collect();
            candidates = prefer(candidates, &subnets);
            model.incompatible = nearby
                .into_iter()
                .filter(|computer| !computer.compatible())
                .collect();
            model.nearby = candidates.clone();
            // A newly seen address for the selected computer moves the session,
            // and a Wi-Fi address is worth remembering for when the tether goes.
            if let Some(computer) = candidates
                .iter()
                .find(|computer| Some(&computer.fingerprint) == selected.as_ref())
            {
                if let Some(endpoint) = computer.endpoints.first()
                    && !subnets.iter().any(|subnet| subnet.contains(endpoint))
                {
                    model.wifi_fallback = Some(endpoint.clone());
                }
                let fingerprint = computer.fingerprint.clone();
                let endpoint = computer.endpoint.clone();
                discovered(model, &fingerprint, &endpoint, &mut effects);
            }
            // Every other computer's address is saved for its next reconnect.
            for computer in &candidates {
                if Some(&computer.fingerprint) == selected.as_ref() {
                    continue;
                }
                update_address(
                    model,
                    &computer.fingerprint,
                    &computer.endpoint,
                    &mut effects,
                );
            }
            maybe_reconnect(model, &mut effects);
        }
        Event::DiscoveryFailed { detail } => {
            model.discovering = false;
            model.message = Some(Note {
                kind: NoteKind::DiscoveryUnavailable,
                detail: Some(detail),
            });
        }
        Event::Discovered {
            fingerprint,
            endpoint,
        } => {
            discovered(model, &fingerprint, &endpoint, &mut effects);
        }
        Event::UsbChanged { subnets, endpoint } => {
            // `followUsb`, ported: the shell enumerates and resolves; the
            // decisions about moving the session happen here.
            let previous = model.usb.endpoint.clone();
            let was = previous.is_some();
            model.usb.subnets = subnets.clone();
            model.usb.endpoint = endpoint.clone();
            let streaming = model.settings.mic || model.settings.playback;
            let saved = model
                .saved
                .iter()
                .find(|computer| Some(&computer.fingerprint) == model.selected.as_ref())
                .cloned();
            let subnets = subnets.unwrap_or_default();
            let tethered = !subnets.is_empty();
            if let Some(usb) = &endpoint {
                if previous.as_ref() != Some(usb)
                    && let Some(computer) = &saved
                {
                    if !subnets
                        .iter()
                        .any(|subnet| subnet.contains(&computer.endpoint.to_string()))
                    {
                        model.wifi_fallback = Some(computer.endpoint.to_string());
                    }
                    update_address(model, &computer.fingerprint, &usb.endpoint, &mut effects);
                    if !streaming {
                        effects.push(Effect::Engine(EngineOp::Address {
                            endpoint: usb.endpoint.clone(),
                        }));
                    }
                }
                let current = model
                    .session
                    .status
                    .as_ref()
                    .and_then(|s| s.connected_endpoint.map(|e| e.to_string()));
                if (streaming || current.is_some())
                    && current.as_deref() != Some(usb.endpoint.as_str())
                {
                    effects.push(Effect::Engine(EngineOp::Address {
                        endpoint: usb.endpoint.clone(),
                    }));
                } else if streaming
                    && let Some(computer) = &saved
                    && computer.endpoint.to_string() != usb.endpoint
                {
                    update_address(model, &computer.fingerprint, &usb.endpoint, &mut effects);
                }
            } else if !tethered && was {
                // The tether went away: fall back to the remembered Wi-Fi
                // address, if any.
                if let Some(computer) = &saved
                    && let Some(fallback) = model.wifi_fallback.take()
                {
                    update_address(model, &computer.fingerprint, &fallback, &mut effects);
                    effects.push(Effect::Engine(EngineOp::Address { endpoint: fallback }));
                }
            } else if tethered && saved.is_some() {
                // USB is up but unused: the shell looks again soon.
                effects.push(Effect::CheckUsb);
            }
        }
        Event::ServiceStarted { ok, settings } => {
            if ok {
                effects.push(Effect::Engine(EngineOp::Apply { settings }));
            } else {
                model.session.pending = false;
                model.session.audio_pending = false;
                model.message = Some(Note {
                    kind: NoteKind::PermissionDenied,
                    detail: None,
                });
            }
        }
        // The engine answered; a strictly older status is dropped, as the
        // service's `newest` did when a command reply and the watcher raced.
        Event::EngineStatus { update } => {
            if update.version >= model.shown_version {
                model.shown_version = update.version;
                // A connected session clears the retry cadence.
                if matches!(
                    update.status.state,
                    crate::SessionState::Authenticated | crate::SessionState::Streaming
                ) {
                    model.retry_failures = 0;
                }
                publish(model, update, &mut effects);
            }
        }
        Event::Tick => {
            tick(model, &mut effects);
        }
        Event::ServiceStop => {
            let mut settings = model.settings.clone();
            settings.mic = false;
            settings.playback = false;
            effects.push(Effect::Engine(EngineOp::Apply {
                settings: settings.clone(),
            }));
            model.settings = settings;
            model.session.pending = true;
            model.session.audio_pending = true;
        }
        Event::ServiceMute => {
            // The notification's mute is the screens' mute, gated on the
            // session actually running audio (the notification only shows
            // while it runs).
            if session_running_audio(model) {
                mute(model, true, &mut effects);
            }
        }
        Event::DevicesRemoved { ids } => {
            // Headphones pulled out: drop their ids and reapply, as the
            // service's AudioDeviceCallback did.
            let desired = &model.session.status.as_ref().map(|s| s.desired.clone());
            let mut next = model.settings.clone();
            let mut changed = false;
            if let Some(desired) = desired {
                if desired.input != 0 && ids.contains(&desired.input) {
                    next.input = 0;
                    changed = true;
                }
                if desired.output != 0 && ids.contains(&desired.output) {
                    next.output = 0;
                    changed = true;
                }
            }
            if changed {
                let mut pending = next.clone();
                if !pending.mic && !pending.playback {
                    effects.push(Effect::Engine(EngineOp::Apply { settings: pending }));
                } else {
                    pending.input = next.input;
                    pending.output = next.output;
                    effects.push(Effect::Engine(EngineOp::Apply { settings: pending }));
                }
                model.settings = next;
                model.message = Some(Note {
                    kind: NoteKind::DeviceDisconnected,
                    detail: None,
                });
            }
        }
        Event::Route { revision, route } => {
            effects.push(Effect::Engine(EngineOp::Route { revision, route }));
            model.session.pending = true;
        }
        Event::VoiceEdit { edit } => {
            // The draft applies at once; the engine call follows with the
            // routes' revision, as the voice card did.
            if super::voice::apply_edit(model, edit).is_some()
                && let Some(draft) = &model.voice_draft
                && let Some(routes) = model
                    .session
                    .status
                    .as_ref()
                    .and_then(|s| s.desktop_routes.as_ref())
            {
                effects.push(Effect::Engine(EngineOp::Voice {
                    revision: routes.revision,
                    voice: super::voice::to_settings(draft),
                }));
            }
        }
        Event::EngineClosed => {
            model.session.status = None;
            model.session.pending = false;
            effects.push(Effect::ReleaseLocks);
        }
        Event::EngineFailed { failure } => {
            model.session.pending = false;
            model.session.audio_pending = false;
            model.session.error = Some(failure);
            model.session.direction_errors = [None, None];
            effects.push(Effect::ReleaseLocks);
            effects.push(Effect::ServiceRemoveForeground);
        }
    }
    effects
}

/// The toggles go through the permission gate, then the service, then the
/// engine, as `MainActivity`'s `authorize` and the service's `START` did.
fn authorize(settings: crate::engine::Settings, effects: &mut Vec<Effect>, model: &mut Model) {
    let microphone = settings.mic;
    let notifications = settings.mic || settings.playback;
    model.pending_authorization = Some(settings.clone());
    model.session.pending = true;
    model.session.audio_pending =
        crate::changes_audio_path(model.settings.clone(), settings.clone());
    model.session.error = None;
    model.session.direction_errors = [None, None];
    model.settings = settings.clone();
    effects.push(Effect::RequestPermissions {
        microphone,
        notifications,
        local_network: true,
    });
    effects.push(Effect::WritePrefs {
        source: Some(settings.source),
        playback_gain: Some(settings.playback_gain),
        reconnect: Some(settings.reconnect),
        trusted: None,
    });
}

/// The mute: applies while the microphone direction is on, even before its
/// stream runs (the computer may be offline); the engine restarts the stream
/// muted or unmuted on the apply.
fn mute(model: &mut Model, muted: bool, effects: &mut Vec<Effect>) {
    if model.settings.mic {
        let mut settings = model.settings.clone();
        settings.muted = muted;
        model.settings.muted = muted;
        effects.push(Effect::Engine(EngineOp::Apply { settings }));
        model.session.pending = true;
        model.session.audio_pending = false;
    }
}

/// The generation to take over with, when another phone owns the audio.
fn generation_when_in_use(model: &Model) -> Option<u64> {
    let status = model.session.status.as_ref()?;
    let _owner = status
        .owner
        .as_deref()
        .filter(|owner| !owner.trim().is_empty())?;
    let connected = matches!(
        status.state,
        crate::SessionState::Authenticated | crate::SessionState::Streaming
    );
    (connected && !status.owned)
        .then_some(status.ownership_generation)
        .flatten()
}

fn session_running_audio(model: &Model) -> bool {
    model
        .session
        .status
        .as_ref()
        .is_some_and(|s| s.microphone.running || s.listening.running)
}

/// Connects when nothing else is going on and the screens want it, as
/// `reconnectIfIdle` did.
pub fn reconnect_if_idle(model: &Model) -> bool {
    let connected = matches!(
        model.session.status.as_ref().map(|s| s.state),
        Some(crate::SessionState::Authenticated | crate::SessionState::Streaming)
    );
    model.paired
        && model.pairing.is_none()
        && !model.session.pending
        && !connected
        && !model.settings.mic
        && !model.settings.playback
        && !model.nearby.is_empty()
}

/// The engine's published status, folded into the model, with the service
/// housekeeping `SessionService.publish` did.
fn publish(model: &mut Model, update: crate::StatusUpdate, effects: &mut Vec<Effect>) {
    let status = update.status;
    // Whether the service wanted audio before this status: the stop below is
    // the desired-audio TRANSITION, not the status itself. Re-pushing Stop on
    // an idle status would run it, its reply would be another idle status,
    // and the two would chase each other at channel speed forever.
    let service_wanted = model
        .session
        .status
        .as_ref()
        .is_some_and(|s| s.desired.mic || s.desired.playback);
    model.session.status = Some(status.clone());
    // The computer's voice settings arrived: rebase the draft, keeping the
    // fields the person changed and the computer has not echoed yet.
    if let Some(routes) = status.desktop_routes.as_ref() {
        if let Some(draft) = &model.voice_draft {
            let (rebased, pending) = super::voice::rebase(&routes.voice, draft, &model.voice_dirty);
            model.voice_draft = Some(rebased);
            model.voice_dirty = pending;
        } else {
            model.voice_draft = Some(super::voice::from_settings(&routes.voice));
        }
    }
    model.session.pending = false;
    model.session.audio_pending = false;
    // The engine's standing verdict is the session's. Without adopting it
    // here, a refusal the computer already explained never reaches the UI:
    // the banner dies with the next status and the orb keeps spinning.
    model.session.error = status.error.clone();
    model.session.direction_errors = [
        status.microphone.error.clone(),
        status.listening.error.clone(),
    ];
    let desired = status.desired.clone();
    model.settings = desired.clone();
    let has_audio = status.microphone.running || status.listening.running;
    let reconnecting = status.state == crate::SessionState::Reconnecting;
    if has_audio || reconnecting {
        effects.push(Effect::HoldLocks);
    } else {
        effects.push(Effect::ReleaseLocks);
    }
    effects.push(Effect::Discover {
        start: reconnecting && !has_audio,
        reconnect: reconnecting && !has_audio,
    });
    let microphone_running = status.microphone.running;
    let listening_running = status.listening.running;
    let muted = desired.muted && status.connected_endpoint.is_some();
    if desired.mic || desired.playback {
        let state = match status.state {
            crate::SessionState::Reconnecting => ServiceState::Reconnecting,
            crate::SessionState::Streaming => ServiceState::Streaming,
            crate::SessionState::Authenticated => ServiceState::Connected,
            crate::SessionState::Idle => ServiceState::Idle,
        };
        effects.push(Effect::ServiceNotify {
            state,
            microphone_running,
            muted,
            listening_running,
        });
    }
    if !desired.mic && !desired.playback && service_wanted {
        effects.push(Effect::ServiceStop);
        effects.push(Effect::Engine(EngineOp::Stop));
    }
}

/// The service's `discovered`: save the address and move the session there,
/// unless the tether reaches that computer or a session streams over USB.
fn discovered(model: &mut Model, fingerprint: &str, endpoint: &str, effects: &mut Vec<Effect>) {
    if model
        .usb
        .endpoint
        .as_ref()
        .is_some_and(|usb| usb.fingerprint == fingerprint)
    {
        return;
    }
    let streaming = model.settings.mic || model.settings.playback;
    let tethered = model
        .usb
        .subnets
        .as_ref()
        .is_some_and(|subnets| !subnets.is_empty());
    if streaming && tethered {
        return;
    }
    update_address(model, fingerprint, endpoint, effects);
    // Re-asserting the engine's address on every discovery answer makes the
    // engine answer every answer; tell it only when the address is news.
    let already_there = model
        .session
        .status
        .as_ref()
        .and_then(|s| s.connected_endpoint.map(|e| e.to_string()))
        .is_some_and(|connected| connected == endpoint);
    if !already_there
        && model.saved.iter().any(|computer| {
            computer.fingerprint == fingerprint && computer.endpoint.to_string() == endpoint
        })
    {
        effects.push(Effect::Engine(EngineOp::Address {
            endpoint: endpoint.to_string(),
        }));
    }
}

/// Saves a newly seen address; the model's saved list follows.
fn update_address(model: &mut Model, fingerprint: &str, endpoint: &str, effects: &mut Vec<Effect>) {
    let Some(stored) = model.stored_identity.clone() else {
        return;
    };
    let Ok(address) = endpoint.parse::<std::net::SocketAddr>() else {
        return;
    };
    match crate::registry_update_address(stored, fingerprint.to_string(), address) {
        Ok(Some(updated)) => {
            effects.push(Effect::SaveIdentity {
                stored: updated.clone(),
            });
            effects.push(Effect::Engine(EngineOp::SetIdentity {
                stored: updated.clone(),
            }));
            model.stored_identity = Some(updated);
            if let Ok(saved) = crate::registry_saved(model.stored_identity.clone().unwrap()) {
                model.saved = saved;
            }
            if model.selected.as_deref() == Some(fingerprint) {
                model.desktop = Some(address);
            }
        }
        Ok(None) => {}
        Err(_) => {}
    }
}

/// Connects when nothing else is going on and the screens want it, cycling
/// through the selected computer's addresses, as `reconnectIfIdle` did.
pub fn maybe_reconnect(model: &mut Model, effects: &mut Vec<Effect>) -> bool {
    let connected = matches!(
        model.session.status.as_ref().map(|s| s.state),
        Some(crate::SessionState::Authenticated | crate::SessionState::Streaming)
    );
    let allowed = model
        .session
        .status
        .as_ref()
        .map(|s| s.reconnect_allowed)
        .unwrap_or(true);
    if !(!model.pairing.is_some()
        && allowed
        && model.selected.is_some()
        && !model.session.pending
        && !connected
        && !model.settings.mic
        && !model.settings.playback)
    {
        return false;
    }
    let Some(computer) = model
        .nearby
        .iter()
        .find(|computer| Some(&computer.fingerprint) == model.selected.as_ref())
        .filter(|computer| !computer.endpoints.is_empty())
    else {
        return false;
    };
    let endpoint = computer.endpoints[model.address_attempt % computer.endpoints.len()].clone();
    model.address_attempt += 1;
    model.quiet = true;
    effects.push(Effect::Engine(EngineOp::ConnectAt { endpoint }));
    true
}

/// The reconnect cadence: 2 s × 2^failures while the computer is in sight,
/// 60 s otherwise, as the old view-model's retry loop did.
pub fn retry_delay(seen: bool, failures: u32) -> std::time::Duration {
    if seen {
        std::time::Duration::from_millis(2000u64 << failures.min(3))
    } else {
        std::time::Duration::from_secs(60)
    }
}

/// The once-a-second reconnect attempt, when the screens want it.
fn tick(model: &mut Model, effects: &mut Vec<Effect>) {
    let connected = matches!(
        model.session.status.as_ref().map(|s| s.state),
        Some(crate::SessionState::Authenticated | crate::SessionState::Streaming)
    );
    if connected {
        return;
    }
    let seen = model
        .nearby
        .iter()
        .any(|computer| Some(&computer.fingerprint) == model.selected.as_ref());
    let delay = retry_delay(seen, model.retry_failures);
    let due = model
        .last_attempt
        .unwrap_or_else(|| std::time::Instant::now() - delay - std::time::Duration::from_secs(1));
    if due + delay > std::time::Instant::now() {
        return;
    }
    if !maybe_reconnect(model, effects) {
        return;
    }
    model.last_attempt = Some(std::time::Instant::now());
    model.retry_failures += 1;
}
