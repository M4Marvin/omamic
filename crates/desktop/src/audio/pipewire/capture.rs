use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;

use omamic_core::protocol::{Endpoint, MAX_ENDPOINTS, Route};
use omamic_core::wake::Wake;

use super::Result;
use crate::audio::{CAPACITY, Captured};
use crate::log::warning;
use crate::server::CaptureRoute;

const MAX_SINKS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureStreamPhase {
    /// Newly created, never left Unconnected yet.
    Initial,
    /// Reached Connecting, Paused, or Streaming at least once.
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureStreamTransition {
    Unconnected,
    Connecting,
    Paused,
    Streaming,
    Error,
}

/// Returns `true` iff this state transition indicates an unexpected capture stream fault.
pub(crate) fn classify_capture_state_change(
    phase: &mut CaptureStreamPhase,
    closing: bool,
    next: CaptureStreamTransition,
) -> bool {
    if closing {
        return false;
    }
    match next {
        CaptureStreamTransition::Error => true,
        CaptureStreamTransition::Unconnected => matches!(*phase, CaptureStreamPhase::Connected),
        CaptureStreamTransition::Connecting
        | CaptureStreamTransition::Paused
        | CaptureStreamTransition::Streaming => {
            *phase = CaptureStreamPhase::Connected;
            false
        }
    }
}

/// omamic's own nodes carry the phone's audio, so capturing them echoes it.
fn ours(name: &str) -> bool {
    name.starts_with("omamic.")
}

struct Sink {
    name: String,
    label: String,
}

enum Target {
    Follow,
    Sink(u32),
}

/// The capture the graph reports to: its output as it moves, and a fault
/// when the sink it is pinned to goes away.
struct Watched {
    target: Target,
    fault: Arc<AtomicBool>,
    wake: Wake,
    resolved: watch::Sender<Option<String>>,
}

struct State {
    sinks: BTreeMap<u32, Sink>,
    default: Option<String>,
    metadata: Option<(pw::metadata::MetadataListener, pw::metadata::Metadata)>,
    changed: watch::Sender<()>,
    watched: Option<Watched>,
}

impl State {
    /// The sink WirePlumber links a stream without a target to.
    fn followed(&self) -> Option<String> {
        self.default
            .clone()
            .filter(|name| self.sinks.values().any(|sink| &sink.name == name))
    }

    fn publish(&self) {
        if let Some(Watched {
            target: Target::Follow,
            resolved,
            ..
        }) = &self.watched
        {
            let followed = self.followed();
            resolved.send_if_modified(|current| {
                let changed = *current != followed;
                *current = followed;
                changed
            });
        }
    }

    fn add(&mut self, id: u32, props: &spa::utils::dict::DictRef) {
        if props.get("media.class") != Some("Audio/Sink") || self.sinks.len() >= MAX_SINKS {
            return;
        }
        let Some(name) = props.get("node.name") else {
            return;
        };
        let label = props.get("node.description").unwrap_or_default();
        self.sinks.insert(
            id,
            Sink {
                name: name.to_owned(),
                label: label.to_owned(),
            },
        );
        if !ours(name) {
            self.changed.send_replace(());
        }
        self.publish();
    }

    fn remove(&mut self, id: u32) {
        if let Some(sink) = self.sinks.remove(&id) {
            if !ours(&sink.name) {
                self.changed.send_replace(());
            }
            self.publish();
        }
        if let Some(watched) = &self.watched
            && matches!(watched.target, Target::Sink(pinned) if pinned == id)
        {
            watched.fault.store(true, Ordering::Release);
            watched.wake.signal();
        }
    }
}

/// PipeWire's sinks and default output, kept current by registry events.
pub struct Graph {
    // The listener must be dropped before the registry it was registered on.
    _listener: pw::registry::Listener,
    _registry: pw::registry::RegistryRc,
    state: Rc<RefCell<State>>,
}

impl Graph {
    pub fn new(core: &pw::core::CoreRc, mainloop: &pw::main_loop::MainLoopRc) -> Result<Self> {
        let registry = core.get_registry_rc()?;
        let state = Rc::new(RefCell::new(State {
            sinks: BTreeMap::new(),
            default: None,
            metadata: None,
            changed: watch::channel(()).0,
            watched: None,
        }));
        let added = Rc::downgrade(&state);
        let removed = Rc::downgrade(&state);
        let binder = core.clone();
        let listener = registry
            .add_listener_local()
            .global(move |global| {
                let (Some(state), Some(props)) = (added.upgrade(), global.props) else {
                    return;
                };
                match global.type_ {
                    pw::types::ObjectType::Node => state.borrow_mut().add(global.id, props),
                    pw::types::ObjectType::Metadata
                        if props.get("metadata.name") == Some("default")
                            && state.borrow().metadata.is_none() =>
                    {
                        match bind_default(&binder, global, Rc::downgrade(&state)) {
                            Ok(metadata) => state.borrow_mut().metadata = Some(metadata),
                            Err(error) => crate::log::warning!("default output unknown: {error}"),
                        }
                    }
                    _ => {}
                }
            })
            .global_remove(move |id| {
                if let Some(state) = removed.upgrade() {
                    state.borrow_mut().remove(id);
                }
            })
            .register();
        // The first sync delivers the globals; the second, the default
        // output that binding the metadata asked for.
        roundtrip(core, mainloop)?;
        roundtrip(core, mainloop)?;
        Ok(Self {
            _listener: listener,
            _registry: registry,
            state,
        })
    }

    /// Marked changed whenever an output appears or goes away.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.state.borrow().changed.subscribe()
    }

    /// What a capture of `route` follows, and the output it starts on.
    fn target(&self, route: &Route) -> Result<(Target, Option<String>)> {
        let state = self.state.borrow();
        Ok(match route {
            Route::Mirror { name: None } => (Target::Follow, state.followed()),
            Route::Mirror { name: Some(name) } => {
                let id = state
                    .sinks
                    .iter()
                    .find(|(_, sink)| &sink.name == name && !ours(name))
                    .map(|(id, _)| *id)
                    .ok_or("the chosen output is gone")?;
                (Target::Sink(id), Some(name.clone()))
            }
        })
    }

    pub fn endpoints(&self) -> Vec<Endpoint> {
        self.state
            .borrow()
            .sinks
            .values()
            .filter(|sink| !ours(&sink.name))
            .filter_map(|sink| Endpoint::new(sink.name.clone(), sink.label.clone()))
            .take(MAX_ENDPOINTS)
            .collect()
    }
}

fn bind_default(
    core: &pw::core::CoreRc,
    global: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>,
    state: Weak<RefCell<State>>,
) -> Result<(pw::metadata::MetadataListener, pw::metadata::Metadata)> {
    #[derive(serde::Deserialize)]
    struct DefaultNode {
        name: String,
    }
    let metadata = core
        .get_registry()?
        .bind::<pw::metadata::Metadata, _>(global)?;
    let listener = metadata
        .add_listener_local()
        .property(move |subject, key, _, value| {
            if subject == 0
                && key == Some("default.audio.sink")
                && let Some(state) = state.upgrade()
            {
                let mut state = state.borrow_mut();
                state.default = value
                    .and_then(|value| serde_json::from_str::<DefaultNode>(value).ok())
                    .map(|node| node.name);
                state.publish();
            }
            0
        })
        .register();
    Ok((listener, metadata))
}

/// Dispatches the loop until the server has answered everything sent so far.
fn roundtrip(core: &pw::core::CoreRc, mainloop: &pw::main_loop::MainLoopRc) -> Result<()> {
    let seq = core.sync(0)?;
    let complete = Rc::new(std::cell::Cell::new(false));
    let done = complete.clone();
    let _listener = core
        .add_listener_local()
        .done(move |id, answered| {
            if id == pw::core::PW_ID_CORE && answered == seq {
                done.set(true);
            }
        })
        .register();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    // Do not nest MainLoop::run/quit: quit would also stop the agent's loop.
    while !complete.get() {
        if std::time::Instant::now() >= deadline {
            return Err("PipeWire did not answer".into());
        }
        let timeout = pw::loop_::Timeout::Finite(std::time::Duration::from_millis(20));
        if mainloop.loop_().iterate(timeout) < 0 {
            return Err("PipeWire dispatch failed".into());
        }
    }
    Ok(())
}

pub struct Capture {
    _listener: pw::stream::StreamListener<rtrb::Producer<Captured>>,
    pub stream: pw::stream::StreamRc,
    pending_watch: Option<Watched>,
    closing: Rc<Cell<bool>>,
}

impl Capture {
    /// Installs the graph watch for this capture; call only after the
    /// route reply has been accepted so a cancelled open never replaces
    /// the active capture's watch.
    pub fn commit_watch(&mut self, graph: &Graph) {
        if let Some(watched) = self.pending_watch.take() {
            graph.state.borrow_mut().watched = Some(watched);
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.closing.set(true);
        let _ = self.stream.disconnect();
    }
}

pub fn open(
    core: &pw::core::CoreRc,
    graph: &Graph,
    route: &Route,
    wake: Wake,
) -> Result<(Capture, CaptureRoute)> {
    let (target, output) = graph.target(route)?;
    let stream =
        pw::stream::StreamRc::new(core.clone(), "omamic Playback Capture", properties(route))?;
    let fault = Arc::new(AtomicBool::new(false));
    let gap = Arc::new(AtomicBool::new(false));
    let (producer, samples) = rtrb::RingBuffer::new(CAPACITY);
    let closing = Rc::new(Cell::new(false));
    let listener = listen(
        &stream,
        producer,
        fault.clone(),
        gap.clone(),
        wake.clone(),
        closing.clone(),
    )?;
    let flags = pw::stream::StreamFlags::MAP_BUFFERS
        | pw::stream::StreamFlags::RT_PROCESS
        | pw::stream::StreamFlags::INACTIVE
        | pw::stream::StreamFlags::AUTOCONNECT;
    let format = super::format(&[
        spa::sys::SPA_AUDIO_CHANNEL_FL,
        spa::sys::SPA_AUDIO_CHANNEL_FR,
    ])?;
    let pod = spa::pod::Pod::from_bytes(&format).ok_or("format pod")?;
    stream.connect(spa::utils::Direction::Input, None, flags, &mut [pod])?;
    let (resolved, output) = watch::channel(output);
    let pending_watch = Watched {
        target,
        fault: fault.clone(),
        wake,
        resolved,
    };
    let capture = Capture {
        _listener: listener,
        stream,
        pending_watch: Some(pending_watch),
        closing,
    };
    let route = CaptureRoute {
        samples,
        fault,
        resolved: output,
    };
    Ok((capture, route))
}

fn properties(route: &Route) -> pw::properties::PropertiesBox {
    let mut props = properties! {
        "node.name" => "omamic.capture", "media.type" => "Audio", "media.category" => "Capture",
        "media.role" => "Music", "audio.channels" => "2", "audio.position" => "[ FL FR ]",
        "node.latency" => "512/48000", "node.pause-on-idle" => "true",
    };
    match route {
        // WirePlumber links a stream without a target to the default sink,
        // moves it when the default changes, and with node.linger waits for
        // a sink instead of failing the stream while there is none.
        Route::Mirror { name: None } => {
            props.insert("stream.capture.sink", "true");
            props.insert("node.autoconnect", "true");
            props.insert("node.linger", "true");
        }
        Route::Mirror { name: Some(name) } => {
            props.insert("target.object", name.as_str());
            props.insert("stream.capture.sink", "true");
            props.insert("node.autoconnect", "true");
            props.insert("node.dont-reconnect", "true");
            props.insert("node.dont-fallback", "true");
        }
    }
    props
}

fn listen(
    stream: &pw::stream::StreamRc,
    producer: rtrb::Producer<Captured>,
    fault: Arc<AtomicBool>,
    gap: Arc<AtomicBool>,
    wake: Wake,
    closing: Rc<Cell<bool>>,
) -> Result<pw::stream::StreamListener<rtrb::Producer<Captured>>> {
    let ready = Arc::new(AtomicBool::new(false));
    let accepted = ready.clone();
    let signal = wake.clone();
    let format_fault = fault.clone();
    let state_fault = fault.clone();
    let state_wake = wake.clone();
    let mut phase = CaptureStreamPhase::Initial;
    let listener = stream
        .add_local_listener_with_user_data(producer)
        .state_changed(move |_, _, _, next| {
            let transition = match &next {
                pw::stream::StreamState::Unconnected => CaptureStreamTransition::Unconnected,
                pw::stream::StreamState::Connecting => CaptureStreamTransition::Connecting,
                pw::stream::StreamState::Paused => CaptureStreamTransition::Paused,
                pw::stream::StreamState::Streaming => CaptureStreamTransition::Streaming,
                pw::stream::StreamState::Error(_) => CaptureStreamTransition::Error,
            };
            if classify_capture_state_change(&mut phase, closing.get(), transition) {
                warning!("capture stream state faulted: {next:?}");
                state_fault.store(true, Ordering::Release);
                state_wake.signal();
            }
        })
        .param_changed(move |_, _, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let valid = param.is_some_and(|pod| super::accepts(pod, 2));
            accepted.store(valid, Ordering::Release);
            if param.is_some() && !valid {
                format_fault.store(true, Ordering::Release);
                signal.signal();
            }
        })
        .process(move |stream, producer| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            if !ready.load(Ordering::Acquire) {
                return;
            }
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let offset = data.chunk().offset() as usize;
            let size = data.chunk().size() as usize;
            if !matches!(data.chunk().stride(), 0 | 8) {
                return;
            }
            let Some(bytes) = data.data() else {
                return;
            };
            let start = offset.min(bytes.len());
            let end = start.saturating_add(size).min(bytes.len());
            let at = std::time::Instant::now();
            for frame in crate::audio::stereo(&bytes[start..end]) {
                if producer
                    .push(Captured::new(frame, at, gap.clone()))
                    .is_err()
                {
                    gap.store(true, Ordering::Release);
                    break;
                }
            }
            wake.signal();
        })
        .register()?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_and_connected_transitions_do_not_fault() {
        let mut phase = CaptureStreamPhase::Initial;
        assert!(!classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Unconnected
        ));
        let mut phase = CaptureStreamPhase::Initial;
        assert!(!classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Connecting
        ));
        assert!(!classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Paused
        ));
        assert!(!classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Streaming
        ));
        assert_eq!(phase, CaptureStreamPhase::Connected);
    }

    #[test]
    fn lost_connected_stream_faults_unless_closing() {
        let mut phase = CaptureStreamPhase::Connected;
        assert!(classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Unconnected
        ));
        let mut phase = CaptureStreamPhase::Connected;
        assert!(classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Error
        ));
        let mut phase = CaptureStreamPhase::Initial;
        assert!(classify_capture_state_change(
            &mut phase,
            false,
            CaptureStreamTransition::Error
        ));
        let mut phase = CaptureStreamPhase::Connected;
        assert!(!classify_capture_state_change(
            &mut phase,
            true,
            CaptureStreamTransition::Unconnected
        ));
        let mut phase = CaptureStreamPhase::Connected;
        assert!(!classify_capture_state_change(
            &mut phase,
            true,
            CaptureStreamTransition::Error
        ));
    }
}
