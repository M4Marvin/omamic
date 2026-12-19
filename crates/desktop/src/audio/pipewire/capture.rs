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
use crate::log::{debug, warning};
use crate::server::CaptureRoute;

const MAX_SINKS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureStreamPhase {
    Initial,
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

pub(crate) fn is_omamic_node(name: &str) -> bool {
    name.starts_with("omamic.")
}

fn ours(name: &str) -> bool {
    is_omamic_node(name)
}

fn select_explicit_sink(sinks: &BTreeMap<u32, Sink>, name: &str) -> Option<u32> {
    sinks
        .iter()
        .find(|(_, sink)| sink.name == name && !ours(&sink.name))
        .map(|(id, _)| *id)
}

struct Sink {
    name: String,
    label: String,
}

enum Target {
    Follow,
    Sink(u32),
}

struct Watched {
    target: Target,
    fault: Arc<AtomicBool>,
    wake: Wake,
    resolved: watch::Sender<Option<String>>,
}

struct State {
    sinks: BTreeMap<u32, Sink>,
    default_sink: Option<String>,
    configured_default_sink: Option<String>,
    metadata_id: Option<u32>,
    metadata: Option<(pw::metadata::MetadataListener, pw::metadata::Metadata)>,
    changed: watch::Sender<()>,
    watched: Option<Watched>,
    retired: Vec<Watched>,
}

impl State {
    fn followed(&self) -> Option<String> {
        self.default_sink
            .as_ref()
            .or(self.configured_default_sink.as_ref())
            .filter(|name| !ours(name))
            .filter(|name| self.sinks.values().any(|sink| &sink.name == *name))
            .cloned()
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
        if self.metadata_id == Some(id) {
            self.metadata = None;
            self.metadata_id = None;
        }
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

pub struct Graph {
    _listener: pw::registry::Listener,
    _registry: pw::registry::RegistryRc,
    state: Rc<RefCell<State>>,
}

impl Graph {
    pub fn new(core: &pw::core::CoreRc, mainloop: &pw::main_loop::MainLoopRc) -> Result<Self> {
        let registry = core.get_registry_rc()?;
        let state = Rc::new(RefCell::new(State {
            sinks: BTreeMap::new(),
            default_sink: None,
            configured_default_sink: None,
            metadata_id: None,
            metadata: None,
            changed: watch::channel(()).0,
            watched: None,
            retired: Vec::new(),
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
                            Ok(metadata) => {
                                let mut state = state.borrow_mut();
                                state.metadata_id = Some(global.id);
                                state.metadata = Some(metadata);
                            }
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
        roundtrip(core, mainloop)?;
        roundtrip(core, mainloop)?;
        Ok(Self {
            _listener: listener,
            _registry: registry,
            state,
        })
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.state.borrow().changed.subscribe()
    }

    pub(crate) fn followed(&self) -> Option<String> {
        self.state.borrow().followed()
    }

    pub(crate) fn republish_follow(&self) {
        self.state.borrow().publish();
    }

    fn target(&self, route: &Route) -> Result<(Target, Option<String>)> {
        let state = self.state.borrow();
        Ok(match route {
            Route::Mirror { name: None } => (Target::Follow, state.followed()),
            Route::Mirror { name: Some(name) } => {
                let id =
                    select_explicit_sink(&state.sinks, name).ok_or("the chosen output is gone")?;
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
                && let Some(state) = state.upgrade()
            {
                let parse = || {
                    value
                        .and_then(|value| serde_json::from_str::<DefaultNode>(value).ok())
                        .map(|node| node.name)
                };
                match key {
                    Some("default.audio.sink") => {
                        let mut state = state.borrow_mut();
                        state.default_sink = parse();
                        state.publish();
                    }
                    Some("default.configured.audio.sink") => {
                        let mut state = state.borrow_mut();
                        state.configured_default_sink = parse();
                        state.publish();
                    }
                    _ => {}
                }
            }
            0
        })
        .register();
    Ok((listener, metadata))
}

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
    reconnecting: Rc<Cell<bool>>,
    is_follow: bool,
}

struct ClearFlagOnDrop<'a>(&'a Cell<bool>);

impl Drop for ClearFlagOnDrop<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl Capture {
    pub fn set_active(&mut self, active: bool) -> Result<()> {
        self.stream.set_active(active)?;
        Ok(())
    }

    pub(crate) fn revalidate_follow(&mut self, graph: &Graph, active: bool) -> Result<()> {
        if !self.is_follow {
            return Ok(());
        }
        let state = self.stream.state();
        if matches!(
            state,
            pw::stream::StreamState::Unconnected | pw::stream::StreamState::Error(_)
        ) {
            self.reconnecting.set(true);
            let _guard = ClearFlagOnDrop(&self.reconnecting);
            if matches!(state, pw::stream::StreamState::Error(_)) {
                let _ = self.stream.disconnect();
            }
            let flags = pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::RT_PROCESS
                | pw::stream::StreamFlags::INACTIVE
                | pw::stream::StreamFlags::AUTOCONNECT;
            let format = super::format(&[
                spa::sys::SPA_AUDIO_CHANNEL_FL,
                spa::sys::SPA_AUDIO_CHANNEL_FR,
            ])?;
            let pod = spa::pod::Pod::from_bytes(&format).ok_or("format pod")?;
            self.stream
                .connect(spa::utils::Direction::Input, None, flags, &mut [pod])?;
            if active {
                self.stream.set_active(true)?;
            }
        }
        graph.republish_follow();
        Ok(())
    }

    pub fn commit_watch(&mut self, graph: &Graph) {
        if let Some(watched) = self.pending_watch.take() {
            let mut state = graph.state.borrow_mut();
            state
                .retired
                .retain(|retired| retired.resolved.receiver_count() > 0);
            if let Some(old) = state.watched.replace(watched)
                && old.resolved.receiver_count() > 0
            {
                state.retired.push(old);
            }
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
    let result = open_inner(core, graph, route, wake);
    match &result {
        Ok(_) => debug!("opened capture route {route:?}"),
        Err(error) => warning!("open capture route {route:?} failed: {error}"),
    }
    result
}

fn open_inner(
    core: &pw::core::CoreRc,
    graph: &Graph,
    route: &Route,
    wake: Wake,
) -> Result<(Capture, CaptureRoute)> {
    let (target, output) = graph.target(route)?;
    let is_follow = matches!(target, Target::Follow);
    let stream =
        pw::stream::StreamRc::new(core.clone(), "omamic Playback Capture", properties(route))?;
    let fault = Arc::new(AtomicBool::new(false));
    let gap = Arc::new(AtomicBool::new(false));
    let (producer, samples) = rtrb::RingBuffer::new(CAPACITY);
    let closing = Rc::new(Cell::new(false));
    let reconnecting = Rc::new(Cell::new(false));
    let listener = listen(
        &stream,
        producer,
        fault.clone(),
        gap.clone(),
        wake.clone(),
        closing.clone(),
        reconnecting.clone(),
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
        reconnecting,
        is_follow,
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
    reconnecting: Rc<Cell<bool>>,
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
            debug!("capture stream state -> {next:?}");
            if reconnecting.get() {
                phase = CaptureStreamPhase::Initial;
                return;
            }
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
    fn explicit_sink_selection_matches_node_name_and_rejects_missing_or_ours() {
        let mut sinks = BTreeMap::new();
        sinks.insert(
            10,
            Sink {
                name: "alsa_output.hdmi".into(),
                label: "Built-in Audio (HDMI 2)".into(),
            },
        );
        sinks.insert(
            20,
            Sink {
                name: "omamic.microphone".into(),
                label: "omamic Microphone".into(),
            },
        );
        assert_eq!(select_explicit_sink(&sinks, "alsa_output.hdmi"), Some(10));
        assert_eq!(
            select_explicit_sink(&sinks, "Built-in Audio (HDMI 2)"),
            None
        );
        assert_eq!(select_explicit_sink(&sinks, "omamic.microphone"), None);
        assert_eq!(select_explicit_sink(&sinks, "missing.sink"), None);
    }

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

    fn test_state() -> State {
        State {
            sinks: BTreeMap::new(),
            default_sink: None,
            configured_default_sink: None,
            metadata_id: None,
            metadata: None,
            changed: watch::channel(()).0,
            watched: None,
            retired: Vec::new(),
        }
    }

    #[test]
    fn followed_rejects_omamic_node_to_prevent_loopback_feedback() {
        assert!(is_omamic_node("omamic.microphone"));
        assert!(is_omamic_node("omamic.sink"));
        assert!(!is_omamic_node("alsa_output.pci-0000_00_1f.3"));

        let mut state = test_state();
        state.sinks.insert(
            1,
            Sink {
                name: "omamic.virtual_sink".into(),
                label: "omamic Virtual Sink".into(),
            },
        );
        state.sinks.insert(
            2,
            Sink {
                name: "alsa_output.speakers".into(),
                label: "Speakers".into(),
            },
        );

        state.default_sink = Some("omamic.virtual_sink".into());
        assert_eq!(state.followed(), None);

        state.default_sink = None;
        state.configured_default_sink = Some("omamic.virtual_sink".into());
        assert_eq!(state.followed(), None);

        state.default_sink = Some("alsa_output.speakers".into());
        assert_eq!(state.followed().as_deref(), Some("alsa_output.speakers"));
    }

    #[test]
    fn remove_metadata_id_clears_metadata_for_wireplumber_restart_rebind() {
        let mut state = test_state();
        state.metadata_id = Some(42);
        state.remove(7);
        assert_eq!(state.metadata_id, Some(42));
        state.remove(42);
        assert_eq!(state.metadata_id, None);
        assert!(state.metadata.is_none());
    }

    #[test]
    fn configured_default_sink_fallback_when_default_sink_absent() {
        let mut state = test_state();
        state.sinks.insert(
            1,
            Sink {
                name: "alsa_output.headphones".into(),
                label: "Headphones".into(),
            },
        );
        state.sinks.insert(
            2,
            Sink {
                name: "alsa_output.speakers".into(),
                label: "Speakers".into(),
            },
        );

        state.configured_default_sink = Some("alsa_output.speakers".into());
        assert_eq!(state.followed().as_deref(), Some("alsa_output.speakers"));

        state.default_sink = Some("alsa_output.headphones".into());
        assert_eq!(state.followed().as_deref(), Some("alsa_output.headphones"));

        state.default_sink = None;
        assert_eq!(state.followed().as_deref(), Some("alsa_output.speakers"));
    }
}
