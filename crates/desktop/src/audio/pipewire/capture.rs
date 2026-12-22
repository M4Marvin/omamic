use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;

use omamic_core::protocol::{Endpoint, MAX_ENDPOINTS, Route};
use omamic_core::wake::Wake;

use super::Result;
use crate::audio::{CAPACITY, Captured};
use crate::log::{debug, warning};
use crate::server::CaptureRoute;

const MAX_SINKS: usize = 256;
pub(crate) const MAX_REBIND_ATTEMPTS: u32 = 5;
const REBIND_COALESCE_DELAY: Duration = Duration::from_millis(15);
const REBIND_CONNECT_SETTLE: Duration = Duration::from_secs(2);

pub(crate) const fn rebind_backoff(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_millis(250),
        1 => Duration::from_millis(500),
        2 => Duration::from_millis(1_000),
        _ => Duration::from_millis(2_000),
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureStreamPhase {
    #[default]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureStateAction {
    Ignore,
    StartRebind,
    ContinueRebind,
    Recovered,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CaptureRebindTracker {
    phase: CaptureStreamPhase,
    rebinding: bool,
    settling: bool,
    attempts: u32,
}

impl CaptureRebindTracker {
    pub(crate) fn is_rebinding(&self) -> bool {
        self.rebinding
    }

    pub(crate) fn attempts(&self) -> u32 {
        self.attempts
    }

    pub(crate) fn on_state_change(
        &mut self,
        closing: bool,
        next: CaptureStreamTransition,
    ) -> CaptureStateAction {
        if closing {
            return CaptureStateAction::Ignore;
        }
        match next {
            CaptureStreamTransition::Paused | CaptureStreamTransition::Streaming => {
                self.phase = CaptureStreamPhase::Connected;
                if self.rebinding {
                    self.rebinding = false;
                    self.settling = false;
                    self.attempts = 0;
                    CaptureStateAction::Recovered
                } else {
                    CaptureStateAction::Ignore
                }
            }
            CaptureStreamTransition::Connecting => {
                if !self.rebinding {
                    self.phase = CaptureStreamPhase::Connected;
                }
                CaptureStateAction::Ignore
            }
            CaptureStreamTransition::Error => {
                if self.rebinding {
                    CaptureStateAction::ContinueRebind
                } else {
                    self.rebinding = true;
                    self.attempts = 0;
                    CaptureStateAction::StartRebind
                }
            }
            CaptureStreamTransition::Unconnected => {
                if self.rebinding {
                    CaptureStateAction::ContinueRebind
                } else if matches!(self.phase, CaptureStreamPhase::Connected) {
                    self.rebinding = true;
                    self.attempts = 0;
                    CaptureStateAction::StartRebind
                } else {
                    CaptureStateAction::Ignore
                }
            }
        }
    }

    pub(crate) fn on_metadata_removed(
        &mut self,
        closing: bool,
        is_follow: bool,
    ) -> CaptureStateAction {
        if closing || !is_follow {
            return CaptureStateAction::Ignore;
        }
        if self.rebinding {
            CaptureStateAction::ContinueRebind
        } else {
            self.rebinding = true;
            self.attempts = 0;
            CaptureStateAction::StartRebind
        }
    }

    pub(crate) fn on_pinned_sink_removed(
        &mut self,
        closing: bool,
        is_pinned: bool,
    ) -> CaptureStateAction {
        if closing || !is_pinned {
            return CaptureStateAction::Ignore;
        }
        if self.rebinding {
            CaptureStateAction::ContinueRebind
        } else {
            self.rebinding = true;
            self.attempts = 0;
            CaptureStateAction::StartRebind
        }
    }

    pub(crate) fn start_manual_rebind(&mut self, closing: bool) -> CaptureStateAction {
        if closing {
            return CaptureStateAction::Ignore;
        }
        if self.rebinding {
            CaptureStateAction::ContinueRebind
        } else {
            self.rebinding = true;
            self.attempts = 0;
            CaptureStateAction::StartRebind
        }
    }

    pub(crate) fn begin_attempt(&mut self) -> Option<Duration> {
        if !self.rebinding {
            return None;
        }
        if self.attempts >= MAX_REBIND_ATTEMPTS {
            return None;
        }
        let delay = rebind_backoff(self.attempts);
        self.attempts = self.attempts.saturating_add(1);
        self.settling = false;
        Some(delay)
    }

    pub(crate) fn mark_connected(&mut self) -> bool {
        if !self.rebinding {
            return false;
        }
        self.settling = true;
        true
    }

    pub(crate) fn take_settlement_timeout(&mut self) -> bool {
        let was_settling = self.settling;
        self.settling = false;
        was_settling
    }

    pub(crate) fn is_settling(&self) -> bool {
        self.settling
    }

    pub(crate) fn cancel(&mut self) {
        self.rebinding = false;
        self.settling = false;
        self.attempts = 0;
    }
}

pub(crate) fn is_omamic_node(name: &str) -> bool {
    name.starts_with("omamic.")
}

fn ours(name: &str) -> bool {
    is_omamic_node(name)
}

fn is_null_sink(props: &spa::utils::dict::DictRef, name: &str) -> bool {
    props.get("factory.name") == Some("support.null-audio-sink") || name == "auto_null"
}

fn select_explicit_sink(sinks: &BTreeMap<u32, Sink>, name: &str) -> Option<u32> {
    sinks
        .iter()
        .find(|(_, sink)| sink.name == name && !ours(&sink.name))
        .map(|(id, _)| *id)
}

fn select_fallback_sink(sinks: &BTreeMap<u32, Sink>) -> Option<u32> {
    let mut best_null: Option<u32> = None;
    for (&id, sink) in sinks {
        if ours(&sink.name) {
            continue;
        }
        if !sink.is_null_sink {
            return Some(id);
        }
        if best_null.is_none() {
            best_null = Some(id);
        }
    }
    best_null
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FollowResolution {
    Default(String),
    Fallback(String),
}

struct Sink {
    name: String,
    label: String,
    is_null_sink: bool,
}

enum Target {
    Follow,
    Sink(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GraphEvent {
    MetadataRemoved,
    PinnedSinkRemoved,
    SinkOrDefaultChanged,
}

struct Watched {
    target: Target,
    resolved: watch::Sender<Option<String>>,
    on_graph_event: Option<Weak<RefCell<CaptureInner>>>,
}

#[derive(Default)]
struct GraphNotify {
    event: Option<GraphEvent>,
    hook: Option<Weak<RefCell<CaptureInner>>>,
}

impl GraphNotify {
    fn dispatch(self) {
        if let (Some(event), Some(hook)) = (self.event, self.hook)
            && let Some(controller) = hook.upgrade()
        {
            handle_graph_event(&controller, event);
        }
    }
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

    fn resolve_follow_for_rebind(&self) -> Option<FollowResolution> {
        if let Some(name) = self.followed() {
            return Some(FollowResolution::Default(name));
        }
        let id = select_fallback_sink(&self.sinks)?;
        self.sinks
            .get(&id)
            .map(|sink| FollowResolution::Fallback(sink.name.clone()))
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

    fn add(&mut self, id: u32, props: &spa::utils::dict::DictRef) -> GraphNotify {
        if props.get("media.class") != Some("Audio/Sink") || self.sinks.len() >= MAX_SINKS {
            return GraphNotify::default();
        }
        let Some(name) = props.get("node.name") else {
            return GraphNotify::default();
        };
        let label = props.get("node.description").unwrap_or_default();
        let is_null = is_null_sink(props, name);
        self.sinks.insert(
            id,
            Sink {
                name: name.to_owned(),
                label: label.to_owned(),
                is_null_sink: is_null,
            },
        );
        let notify = if !ours(name) {
            self.changed.send_replace(());
            GraphNotify {
                event: Some(GraphEvent::SinkOrDefaultChanged),
                hook: self.watched.as_ref().and_then(|w| w.on_graph_event.clone()),
            }
        } else {
            GraphNotify::default()
        };
        self.publish();
        notify
    }

    fn remove(&mut self, id: u32) -> GraphNotify {
        let mut notify = GraphNotify::default();
        if self.metadata_id == Some(id) {
            self.metadata = None;
            self.metadata_id = None;
            self.default_sink = None;
            self.configured_default_sink = None;
            if matches!(
                self.watched.as_ref().map(|w| &w.target),
                Some(Target::Follow)
            ) {
                notify.event = Some(GraphEvent::MetadataRemoved);
            }
        }
        if let Some(sink) = self.sinks.remove(&id) {
            if !ours(&sink.name) {
                self.changed.send_replace(());
            }
            self.publish();
        }
        if let Some(watched) = &self.watched
            && matches!(&watched.target, Target::Sink(pinned) if *pinned == id)
        {
            notify.event = Some(GraphEvent::PinnedSinkRemoved);
        }
        if notify.event.is_some() {
            notify.hook = self.watched.as_ref().and_then(|w| w.on_graph_event.clone());
        }
        notify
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
                    pw::types::ObjectType::Node => {
                        let notify = state.borrow_mut().add(global.id, props);
                        notify.dispatch();
                    }
                    pw::types::ObjectType::Metadata
                        if props.get("metadata.name") == Some("default")
                            && state.borrow().metadata.is_none() =>
                    {
                        match bind_default(&binder, global, Rc::downgrade(&state)) {
                            Ok(metadata) => {
                                let notify = {
                                    let mut state = state.borrow_mut();
                                    state.metadata_id = Some(global.id);
                                    state.metadata = Some(metadata);
                                    GraphNotify {
                                        event: Some(GraphEvent::SinkOrDefaultChanged),
                                        hook: state
                                            .watched
                                            .as_ref()
                                            .and_then(|w| w.on_graph_event.clone()),
                                    }
                                };
                                notify.dispatch();
                            }
                            Err(error) => crate::log::warning!("default output unknown: {error}"),
                        }
                    }
                    _ => {}
                }
            })
            .global_remove(move |id| {
                if let Some(state) = removed.upgrade() {
                    let notify = state.borrow_mut().remove(id);
                    notify.dispatch();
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
                let notify = match key {
                    Some("default.audio.sink") => {
                        let mut state = state.borrow_mut();
                        state.default_sink = parse();
                        state.publish();
                        GraphNotify {
                            event: Some(GraphEvent::SinkOrDefaultChanged),
                            hook: state
                                .watched
                                .as_ref()
                                .and_then(|w| w.on_graph_event.clone()),
                        }
                    }
                    Some("default.configured.audio.sink") => {
                        let mut state = state.borrow_mut();
                        state.configured_default_sink = parse();
                        state.publish();
                        GraphNotify {
                            event: Some(GraphEvent::SinkOrDefaultChanged),
                            hook: state
                                .watched
                                .as_ref()
                                .and_then(|w| w.on_graph_event.clone()),
                        }
                    }
                    _ => GraphNotify::default(),
                };
                notify.dispatch();
            }
            0
        })
        .register();
    Ok((listener, metadata))
}

fn roundtrip(core: &pw::core::CoreRc, mainloop: &pw::main_loop::MainLoopRc) -> Result<()> {
    let seq = core.sync(0)?;
    let complete = Rc::new(Cell::new(false));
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

pub type RebindCallback = Rc<dyn Fn(&str, u32)>;

#[derive(Clone)]
pub struct CaptureEnv {
    pub mainloop: pw::main_loop::MainLoopRc,
    pub active: Rc<Cell<bool>>,
    pub on_rebinding: RebindCallback,
    pub on_running: Rc<dyn Fn(Option<String>)>,
    pub on_fault: Rc<dyn Fn(String, String)>,
}

struct OwnedProducer {
    producer: Option<rtrb::Producer<Captured>>,
    slot: Arc<Mutex<Option<rtrb::Producer<Captured>>>>,
}

impl Drop for OwnedProducer {
    fn drop(&mut self) {
        if let Some(producer) = self.producer.take()
            && let Ok(mut guard) = self.slot.lock()
        {
            *guard = Some(producer);
        }
    }
}

struct ActiveStream {
    // Field order matters: `listener` unregisters and returns `producer` before `stream` drops.
    listener: pw::stream::StreamListener<OwnedProducer>,
    stream: pw::stream::StreamRc,
    detached: Rc<Cell<bool>>,
}

struct RebindTimer {
    // Field order matters: `timer` borrows `mainloop`'s loop and must drop first.
    timer: pw::loop_::TimerSource<'static>,
    _mainloop: pw::main_loop::MainLoopRc,
}

impl RebindTimer {
    fn new(mainloop: &pw::main_loop::MainLoopRc, controller: Weak<RefCell<CaptureInner>>) -> Self {
        let timer = mainloop.loop_().add_timer(move |_| {
            if let Some(controller) = controller.upgrade() {
                on_rebind_timer(&controller);
            }
        });
        // SAFETY: `RebindTimer` stores `_mainloop` after `timer` and never moves
        // `timer` out separately, so the loop outlives `timer` on drop.
        let timer = unsafe {
            std::mem::transmute::<pw::loop_::TimerSource<'_>, pw::loop_::TimerSource<'static>>(
                timer,
            )
        };
        Self {
            timer,
            _mainloop: mainloop.clone(),
        }
    }

    fn arm(&self, delay: Duration) {
        if let Err(error) = self.timer.update_timer(Some(delay), None).into_result() {
            warning!("capture rebind timer arm failed: {error}");
        }
    }

    fn cancel(&self) {
        if let Err(error) = self.timer.update_timer(None, None).into_result() {
            warning!("capture rebind timer cancel failed: {error}");
        }
    }
}

struct CaptureInner {
    core: pw::core::CoreRc,
    graph: Rc<Graph>,
    env: CaptureEnv,
    route: Route,
    is_follow: bool,
    producer_slot: Arc<Mutex<Option<rtrb::Producer<Captured>>>>,
    fault: Arc<AtomicBool>,
    gap: Arc<AtomicBool>,
    wake: Wake,
    resolved: watch::Sender<Option<String>>,
    active_stream: Option<ActiveStream>,
    rebind_timer: Option<RebindTimer>,
    rebind: CaptureRebindTracker,
    closing: bool,
    expedited: bool,
    using_fallback: bool,
    current_sink: Option<String>,
}

impl CaptureInner {
    fn cancel_timer(&mut self) {
        self.expedited = false;
        if let Some(timer) = &self.rebind_timer {
            timer.cancel();
        }
    }

    fn arm_timer(&mut self, delay: Duration) {
        self.expedited = false;
        if let Some(timer) = &self.rebind_timer {
            timer.arm(delay);
        }
    }

    fn expedite_timer(&mut self, delay: Duration) {
        if !self.expedited
            && !self.rebind.is_settling()
            && let Some(timer) = &self.rebind_timer
        {
            self.expedited = true;
            timer.arm(delay);
        }
    }
}

enum RebindSchedule {
    Armed {
        delay: Duration,
        attempt: u32,
        on_rebinding: RebindCallback,
        reason: &'static str,
    },
    Exhausted {
        fault: Arc<AtomicBool>,
        wake: Wake,
        on_fault: Rc<dyn Fn(String, String)>,
        reason: &'static str,
    },
    Skip,
}

impl RebindSchedule {
    fn notify(self) {
        match self {
            Self::Armed {
                delay,
                attempt,
                on_rebinding,
                reason,
            } => {
                warning!(
                    "audio supervisor: rebinding capture route ({reason}), attempt {attempt}/{MAX_REBIND_ATTEMPTS} in {} ms",
                    delay.as_millis()
                );
                on_rebinding(reason, attempt);
            }
            Self::Exhausted {
                fault,
                wake,
                on_fault,
                reason,
            } => {
                warning!(
                    "capture rebind exhausted after {MAX_REBIND_ATTEMPTS} attempts ({reason}); faulting route"
                );
                fault.store(true, Ordering::Release);
                wake.signal();
                on_fault(
                    "capture_rebind_exhausted".to_owned(),
                    format!("Audio capture route failed to recover ({reason})."),
                );
            }
            Self::Skip => {}
        }
    }
}

fn schedule_rebind_locked(inner: &mut CaptureInner, reason: &'static str) -> RebindSchedule {
    if inner.closing || !inner.rebind.is_rebinding() {
        return RebindSchedule::Skip;
    }
    match inner.rebind.begin_attempt() {
        Some(delay) => {
            inner.arm_timer(delay);
            RebindSchedule::Armed {
                delay,
                attempt: inner.rebind.attempts(),
                on_rebinding: inner.env.on_rebinding.clone(),
                reason,
            }
        }
        None => {
            inner.cancel_timer();
            inner.rebind.cancel();
            RebindSchedule::Exhausted {
                fault: inner.fault.clone(),
                wake: inner.wake.clone(),
                on_fault: inner.env.on_fault.clone(),
                reason,
            }
        }
    }
}

fn schedule_rebind_with_delay_locked(
    inner: &mut CaptureInner,
    delay: Duration,
    reason: &'static str,
) -> RebindSchedule {
    if inner.closing || !inner.rebind.is_rebinding() {
        return RebindSchedule::Skip;
    }
    match inner.rebind.begin_attempt() {
        Some(_) => {
            inner.arm_timer(delay);
            RebindSchedule::Armed {
                delay,
                attempt: inner.rebind.attempts(),
                on_rebinding: inner.env.on_rebinding.clone(),
                reason,
            }
        }
        None => {
            inner.cancel_timer();
            inner.rebind.cancel();
            RebindSchedule::Exhausted {
                fault: inner.fault.clone(),
                wake: inner.wake.clone(),
                on_fault: inner.env.on_fault.clone(),
                reason,
            }
        }
    }
}

fn handle_stream_state_change(
    controller: &Rc<RefCell<CaptureInner>>,
    detached: &Cell<bool>,
    next: &pw::stream::StreamState,
) {
    if detached.get() {
        return;
    }
    let transition = match next {
        pw::stream::StreamState::Unconnected => CaptureStreamTransition::Unconnected,
        pw::stream::StreamState::Connecting => CaptureStreamTransition::Connecting,
        pw::stream::StreamState::Paused => CaptureStreamTransition::Paused,
        pw::stream::StreamState::Streaming => CaptureStreamTransition::Streaming,
        pw::stream::StreamState::Error(_) => CaptureStreamTransition::Error,
    };
    enum Outcome {
        None,
        Schedule(RebindSchedule),
        Recovered {
            endpoint_id: Option<String>,
            on_running: Rc<dyn Fn(Option<String>)>,
        },
    }
    let outcome = {
        let mut inner = controller.borrow_mut();
        let closing = inner.closing;
        match inner.rebind.on_state_change(closing, transition) {
            CaptureStateAction::Ignore | CaptureStateAction::ContinueRebind => Outcome::None,
            CaptureStateAction::StartRebind => Outcome::Schedule(schedule_rebind_locked(
                &mut inner,
                "capture_route_disconnected",
            )),
            CaptureStateAction::Recovered => {
                inner.cancel_timer();
                Outcome::Recovered {
                    endpoint_id: inner.current_sink.clone(),
                    on_running: inner.env.on_running.clone(),
                }
            }
        }
    };
    match outcome {
        Outcome::None => {}
        Outcome::Schedule(schedule) => schedule.notify(),
        Outcome::Recovered {
            endpoint_id,
            on_running,
        } => {
            debug!("capture route recovered -> {endpoint_id:?}");
            on_running(endpoint_id);
        }
    }
}

fn handle_graph_event(controller: &Rc<RefCell<CaptureInner>>, event: GraphEvent) {
    let schedule = {
        let mut inner = controller.borrow_mut();
        let closing = inner.closing;
        let is_follow = inner.is_follow;
        if closing {
            return;
        }
        match event {
            GraphEvent::MetadataRemoved => {
                match inner.rebind.on_metadata_removed(closing, is_follow) {
                    CaptureStateAction::StartRebind => {
                        schedule_rebind_locked(&mut inner, "capture_route_disconnected")
                    }
                    CaptureStateAction::ContinueRebind => {
                        inner.expedite_timer(REBIND_COALESCE_DELAY);
                        RebindSchedule::Skip
                    }
                    CaptureStateAction::Ignore | CaptureStateAction::Recovered => {
                        RebindSchedule::Skip
                    }
                }
            }
            GraphEvent::PinnedSinkRemoved => {
                match inner.rebind.on_pinned_sink_removed(closing, !is_follow) {
                    CaptureStateAction::StartRebind => {
                        schedule_rebind_locked(&mut inner, "capture_route_disconnected")
                    }
                    CaptureStateAction::ContinueRebind => {
                        inner.expedite_timer(REBIND_COALESCE_DELAY);
                        RebindSchedule::Skip
                    }
                    CaptureStateAction::Ignore | CaptureStateAction::Recovered => {
                        RebindSchedule::Skip
                    }
                }
            }
            GraphEvent::SinkOrDefaultChanged => {
                if inner.rebind.is_rebinding() {
                    inner.expedite_timer(REBIND_COALESCE_DELAY);
                    RebindSchedule::Skip
                } else if is_follow && inner.using_fallback {
                    let next_default = inner.graph.followed();
                    if let Some(name) = next_default
                        && inner.current_sink.as_deref() != Some(name.as_str())
                        && inner.rebind.start_manual_rebind(closing)
                            == CaptureStateAction::StartRebind
                    {
                        schedule_rebind_with_delay_locked(
                            &mut inner,
                            REBIND_COALESCE_DELAY,
                            "capture_route_disconnected",
                        )
                    } else {
                        RebindSchedule::Skip
                    }
                } else {
                    RebindSchedule::Skip
                }
            }
        }
    };
    schedule.notify();
}

enum RebindTarget {
    FollowDefault(String),
    FollowFallback(String),
    Pinned { id: u32, name: String },
}

fn resolve_rebind_target(graph: &Graph, route: &Route) -> Option<RebindTarget> {
    let state = graph.state.borrow();
    match route {
        Route::Mirror { name: None } => match state.resolve_follow_for_rebind()? {
            FollowResolution::Default(name) => Some(RebindTarget::FollowDefault(name)),
            FollowResolution::Fallback(name) => Some(RebindTarget::FollowFallback(name)),
        },
        Route::Mirror { name: Some(name) } => {
            let id = select_explicit_sink(&state.sinks, name)?;
            Some(RebindTarget::Pinned {
                id,
                name: name.clone(),
            })
        }
    }
}

fn on_rebind_timer(controller: &Rc<RefCell<CaptureInner>>) {
    let settlement_timeout = {
        let mut inner = controller.borrow_mut();
        inner.expedited = false;
        if inner.closing || !inner.rebind.is_rebinding() {
            return;
        }
        inner.rebind.take_settlement_timeout()
    };
    if settlement_timeout {
        let schedule = {
            let mut inner = controller.borrow_mut();
            schedule_rebind_locked(&mut inner, "capture_route_disconnected")
        };
        schedule.notify();
        return;
    }
    let (old_stream, core, graph, route, producer_slot, fault, gap, wake, resolved, want_active) = {
        let mut inner = controller.borrow_mut();
        (
            inner.active_stream.take(),
            inner.core.clone(),
            inner.graph.clone(),
            inner.route.clone(),
            inner.producer_slot.clone(),
            inner.fault.clone(),
            inner.gap.clone(),
            inner.wake.clone(),
            inner.resolved.clone(),
            inner.env.active.get(),
        )
    };

    if let Some(old) = old_stream {
        old.detached.set(true);
        let _ = old.stream.disconnect();
        drop(old.listener);
        drop(old.stream);
    }

    let Some(target) = resolve_rebind_target(&graph, &route) else {
        let schedule = {
            let mut inner = controller.borrow_mut();
            schedule_rebind_locked(&mut inner, "capture_route_disconnected")
        };
        schedule.notify();
        return;
    };

    let (target_object, sink_name, graph_target, using_fallback) = match target {
        RebindTarget::FollowDefault(name) => (None, name, Target::Follow, false),
        RebindTarget::FollowFallback(name) => (Some(name.clone()), name, Target::Follow, true),
        RebindTarget::Pinned { id, name } => (Some(name.clone()), name, Target::Sink(id), false),
    };

    let Some(producer) = producer_slot.lock().ok().and_then(|mut guard| guard.take()) else {
        let schedule = {
            let mut inner = controller.borrow_mut();
            schedule_rebind_locked(&mut inner, "capture_route_disconnected")
        };
        schedule.notify();
        return;
    };

    let built = (|| -> Result<(ActiveStream, pw::stream::StreamRc)> {
        let stream = pw::stream::StreamRc::new(
            core,
            "omamic Playback Capture",
            properties_for_stream(&route, target_object.as_deref()),
        )?;
        let detached = Rc::new(Cell::new(false));
        let owned = OwnedProducer {
            producer: Some(producer),
            slot: producer_slot.clone(),
        };
        let listener = listen(
            &stream,
            owned,
            fault.clone(),
            gap,
            wake,
            detached.clone(),
            Rc::downgrade(controller),
        )?;
        let handle = stream.clone();
        Ok((
            ActiveStream {
                listener,
                stream,
                detached,
            },
            handle,
        ))
    })();

    let (active_stream, stream_handle) = match built {
        Ok(pair) => pair,
        Err(error) => {
            warning!("capture rebind stream creation failed: {error}");
            let schedule = {
                let mut inner = controller.borrow_mut();
                schedule_rebind_locked(&mut inner, "capture_route_disconnected")
            };
            schedule.notify();
            return;
        }
    };

    {
        let mut inner = controller.borrow_mut();
        if inner.closing {
            drop(inner);
            active_stream.detached.set(true);
            let _ = active_stream.stream.disconnect();
            drop(active_stream);
            return;
        }
        inner.active_stream = Some(active_stream);
        inner.using_fallback = using_fallback;
        inner.current_sink = Some(sink_name.clone());
    }

    {
        let mut state = graph.state.borrow_mut();
        if let Some(watched) = state.watched.as_mut() {
            watched.target = graph_target;
        }
    }
    resolved.send_if_modified(|current| {
        let next = Some(sink_name.clone());
        let changed = *current != next;
        *current = next;
        changed
    });

    let connect_result = (|| -> Result<()> {
        let flags = pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS
            | pw::stream::StreamFlags::INACTIVE
            | pw::stream::StreamFlags::AUTOCONNECT;
        let format = super::format(&[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
        ])?;
        let pod = spa::pod::Pod::from_bytes(&format).ok_or("format pod")?;
        stream_handle.connect(spa::utils::Direction::Input, None, flags, &mut [pod])?;
        if want_active {
            stream_handle.set_active(true)?;
        }
        Ok(())
    })();

    if let Err(error) = connect_result {
        warning!("capture rebind connect to '{sink_name}' failed: {error}");
        let schedule = {
            let mut inner = controller.borrow_mut();
            if inner.rebind.is_rebinding() {
                schedule_rebind_locked(&mut inner, "capture_route_disconnected")
            } else {
                RebindSchedule::Skip
            }
        };
        schedule.notify();
        return;
    }

    // Wait for this attempt to reach Paused/Streaming before spending another attempt.
    {
        let mut inner = controller.borrow_mut();
        if inner.rebind.mark_connected() {
            inner.arm_timer(REBIND_CONNECT_SETTLE);
        }
    }
}

pub struct Capture {
    inner: Rc<RefCell<CaptureInner>>,
    pending_watch: Option<Watched>,
}

impl Capture {
    pub fn set_active(&self, active: bool) -> Result<()> {
        let (stream, rebinding) = {
            let inner = self.inner.borrow();
            inner.env.active.set(active);
            (
                inner.active_stream.as_ref().map(|s| s.stream.clone()),
                inner.rebind.is_rebinding(),
            )
        };
        if let Some(stream) = stream {
            if let Err(error) = stream.set_active(active) {
                if rebinding {
                    return Ok(());
                }
                return Err(error.into());
            }
        } else if !rebinding {
            return Err("capture stream unavailable".into());
        }
        Ok(())
    }

    pub(crate) fn revalidate_follow(&mut self, graph: &Graph, _active: bool) -> Result<bool> {
        let (healthy, schedule) = {
            let mut inner = self.inner.borrow_mut();
            if !inner.is_follow || inner.closing {
                return Ok(true);
            }
            let needs_rebind = inner.active_stream.as_ref().is_none_or(|active| {
                matches!(
                    active.stream.state(),
                    pw::stream::StreamState::Unconnected | pw::stream::StreamState::Error(_)
                )
            });
            if needs_rebind {
                let closing = inner.closing;
                let schedule = match inner.rebind.start_manual_rebind(closing) {
                    CaptureStateAction::StartRebind => schedule_rebind_with_delay_locked(
                        &mut inner,
                        REBIND_COALESCE_DELAY,
                        "capture_route_disconnected",
                    ),
                    CaptureStateAction::ContinueRebind => {
                        inner.expedite_timer(REBIND_COALESCE_DELAY);
                        RebindSchedule::Skip
                    }
                    CaptureStateAction::Ignore | CaptureStateAction::Recovered => {
                        RebindSchedule::Skip
                    }
                };
                (false, schedule)
            } else {
                (true, RebindSchedule::Skip)
            }
        };
        schedule.notify();
        graph.republish_follow();
        Ok(healthy)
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
        let old = {
            let mut inner = self.inner.borrow_mut();
            inner.closing = true;
            inner.rebind_timer.take();
            inner.rebind.cancel();
            inner.active_stream.take()
        };
        if let Some(active) = old {
            active.detached.set(true);
            let _ = active.stream.disconnect();
            drop(active.listener);
            drop(active.stream);
        }
    }
}

pub fn open(
    core: &pw::core::CoreRc,
    graph: &Rc<Graph>,
    env: &CaptureEnv,
    route: &Route,
    wake: Wake,
) -> Result<(Capture, CaptureRoute)> {
    let result = open_inner(core, graph, env, route, wake);
    match &result {
        Ok(_) => debug!("opened capture route {route:?}"),
        Err(error) => warning!("open capture route {route:?} failed: {error}"),
    }
    result
}

fn open_inner(
    core: &pw::core::CoreRc,
    graph: &Rc<Graph>,
    env: &CaptureEnv,
    route: &Route,
    wake: Wake,
) -> Result<(Capture, CaptureRoute)> {
    let (target, output) = graph.target(route)?;
    let is_follow = matches!(target, Target::Follow);
    let stream = pw::stream::StreamRc::new(
        core.clone(),
        "omamic Playback Capture",
        properties_for_stream(route, None),
    )?;
    let fault = Arc::new(AtomicBool::new(false));
    let gap = Arc::new(AtomicBool::new(false));
    let (producer, samples) = rtrb::RingBuffer::new(CAPACITY);
    let producer_slot = Arc::new(Mutex::new(None));
    let (resolved, resolved_rx) = watch::channel(output.clone());
    let detached = Rc::new(Cell::new(false));
    let inner = Rc::new(RefCell::new(CaptureInner {
        core: core.clone(),
        graph: graph.clone(),
        env: env.clone(),
        route: route.clone(),
        is_follow,
        producer_slot: producer_slot.clone(),
        fault: fault.clone(),
        gap: gap.clone(),
        wake: wake.clone(),
        resolved: resolved.clone(),
        active_stream: None,
        rebind_timer: None,
        rebind: CaptureRebindTracker::default(),
        closing: false,
        expedited: false,
        using_fallback: false,
        current_sink: output,
    }));
    let timer = RebindTimer::new(&env.mainloop, Rc::downgrade(&inner));
    let owned = OwnedProducer {
        producer: Some(producer),
        slot: producer_slot,
    };
    let listener = listen(
        &stream,
        owned,
        fault.clone(),
        gap,
        wake,
        detached.clone(),
        Rc::downgrade(&inner),
    )?;
    let stream_handle = stream.clone();
    {
        let mut guard = inner.borrow_mut();
        guard.rebind_timer = Some(timer);
        guard.active_stream = Some(ActiveStream {
            listener,
            stream,
            detached,
        });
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
    stream_handle.connect(spa::utils::Direction::Input, None, flags, &mut [pod])?;
    let pending_watch = Watched {
        target,
        resolved,
        on_graph_event: Some(Rc::downgrade(&inner)),
    };
    let capture = Capture {
        inner,
        pending_watch: Some(pending_watch),
    };
    let route = CaptureRoute {
        samples,
        fault,
        resolved: resolved_rx,
    };
    Ok((capture, route))
}

fn properties_for_stream(
    route: &Route,
    target_override: Option<&str>,
) -> pw::properties::PropertiesBox {
    let mut props = properties! {
        "node.name" => "omamic.capture", "media.type" => "Audio", "media.category" => "Capture",
        "media.role" => "Music", "audio.channels" => "2", "audio.position" => "[ FL FR ]",
        "node.latency" => "512/48000", "node.pause-on-idle" => "true",
    };
    match route {
        Route::Mirror { name: None } => {
            if let Some(target) = target_override {
                props.insert("target.object", target);
            }
            props.insert("stream.capture.sink", "true");
            props.insert("node.autoconnect", "true");
            props.insert("node.linger", "true");
        }
        Route::Mirror { name: Some(name) } => {
            let target = target_override.unwrap_or(name.as_str());
            props.insert("target.object", target);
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
    producer: OwnedProducer,
    fault: Arc<AtomicBool>,
    gap: Arc<AtomicBool>,
    wake: Wake,
    detached: Rc<Cell<bool>>,
    controller: Weak<RefCell<CaptureInner>>,
) -> Result<pw::stream::StreamListener<OwnedProducer>> {
    let ready = Arc::new(AtomicBool::new(false));
    let accepted = ready.clone();
    let signal = wake.clone();
    let format_fault = fault;
    let state_detached = detached.clone();
    let param_detached = detached;
    let listener = stream
        .add_local_listener_with_user_data(producer)
        .state_changed(move |_, _, _, next| {
            debug!("capture stream state -> {next:?}");
            if let Some(controller) = controller.upgrade() {
                handle_stream_state_change(&controller, &state_detached, &next);
            }
        })
        .param_changed(move |_, _, id, param| {
            if param_detached.get() || id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let valid = param.is_some_and(|pod| super::accepts(pod, 2));
            accepted.store(valid, Ordering::Release);
            if param.is_some() && !valid {
                format_fault.store(true, Ordering::Release);
                signal.signal();
            }
        })
        .process(move |stream, owned| {
            let Some(producer) = owned.producer.as_mut() else {
                return;
            };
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

    fn sink(name: &str, label: &str, is_null_sink: bool) -> Sink {
        Sink {
            name: name.into(),
            label: label.into(),
            is_null_sink,
        }
    }

    #[test]
    fn explicit_sink_selection_matches_node_name_and_rejects_missing_or_ours() {
        let mut sinks = BTreeMap::new();
        sinks.insert(
            10,
            sink("alsa_output.hdmi", "Built-in Audio (HDMI 2)", false),
        );
        sinks.insert(20, sink("omamic.microphone", "omamic Microphone", false));
        assert_eq!(select_explicit_sink(&sinks, "alsa_output.hdmi"), Some(10));
        assert_eq!(
            select_explicit_sink(&sinks, "Built-in Audio (HDMI 2)"),
            None
        );
        assert_eq!(select_explicit_sink(&sinks, "omamic.microphone"), None);
        assert_eq!(select_explicit_sink(&sinks, "missing.sink"), None);
    }

    #[test]
    fn transient_disconnect_enters_rebind_and_exhausts_after_max_attempts() {
        let mut tracker = CaptureRebindTracker::default();
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Unconnected),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Connecting),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Paused),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Streaming),
            CaptureStateAction::Ignore
        );
        assert!(!tracker.is_rebinding());

        // Connected stream dropping to Unconnected enters rebind instead of immediate fault.
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Unconnected),
            CaptureStateAction::StartRebind
        );
        assert!(tracker.is_rebinding());
        // Duplicate Error/Unconnected events while rebinding do not reset attempts.
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Error),
            CaptureStateAction::ContinueRebind
        );

        let delays: Vec<Duration> = std::iter::from_fn(|| tracker.begin_attempt()).collect();
        assert_eq!(
            delays,
            vec![
                Duration::from_millis(250),
                Duration::from_millis(500),
                Duration::from_millis(1_000),
                Duration::from_millis(2_000),
                Duration::from_millis(2_000),
            ]
        );
        assert_eq!(delays.len(), MAX_REBIND_ATTEMPTS as usize);
        assert_eq!(tracker.begin_attempt(), None);

        // Recovery resets rebinding state and backoff counter.
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Streaming),
            CaptureStateAction::Recovered
        );
        assert!(!tracker.is_rebinding());
        assert_eq!(tracker.attempts(), 0);

        // Closing suppresses rebind on both disconnect and error.
        assert_eq!(
            tracker.on_state_change(true, CaptureStreamTransition::Unconnected),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(true, CaptureStreamTransition::Error),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_metadata_removed(true, true),
            CaptureStateAction::Ignore
        );

        // Metadata removal triggers rebind only while following default.
        assert_eq!(
            tracker.on_metadata_removed(false, false),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_metadata_removed(false, true),
            CaptureStateAction::StartRebind
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Paused),
            CaptureStateAction::Recovered
        );

        // Pinned sink removal triggers rebind only for pinned routes.
        assert_eq!(
            tracker.on_pinned_sink_removed(false, false),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_pinned_sink_removed(false, true),
            CaptureStateAction::StartRebind
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Paused),
            CaptureStateAction::Recovered
        );
    }

    #[test]
    fn fallback_sink_prefers_hardware_over_null_excludes_omamic_and_handles_empty() {
        let mut state = test_state();
        assert_eq!(select_fallback_sink(&state.sinks), None);
        assert_eq!(state.resolve_follow_for_rebind(), None);

        // Only omamic sinks -> None.
        state
            .sinks
            .insert(1, sink("omamic.microphone", "omamic Mic", false));
        state
            .sinks
            .insert(2, sink("omamic.virtual_sink", "omamic Sink", false));
        assert_eq!(select_fallback_sink(&state.sinks), None);
        assert_eq!(state.resolve_follow_for_rebind(), None);

        // Only null sink (plus omamic) -> falls back to null sink.
        state
            .sinks
            .insert(3, sink("auto_null", "Dummy Output", true));
        assert_eq!(select_fallback_sink(&state.sinks), Some(3));
        assert_eq!(
            state.resolve_follow_for_rebind(),
            Some(FollowResolution::Fallback("auto_null".into()))
        );

        // Hardware sink added with higher ID -> preferred over null sink.
        state.sinks.insert(
            10,
            sink(
                "alsa_output.pci-0000_00_1f.3.analog-stereo",
                "Speakers",
                false,
            ),
        );
        assert_eq!(select_fallback_sink(&state.sinks), Some(10));
        assert_eq!(
            state.resolve_follow_for_rebind(),
            Some(FollowResolution::Fallback(
                "alsa_output.pci-0000_00_1f.3.analog-stereo".into()
            ))
        );

        // Configured default wins over fallback; explicit default wins over configured default.
        state
            .sinks
            .insert(11, sink("alsa_output.hdmi", "HDMI", false));
        state.configured_default_sink = Some("alsa_output.hdmi".into());
        assert_eq!(
            state.resolve_follow_for_rebind(),
            Some(FollowResolution::Default("alsa_output.hdmi".into()))
        );
        state.default_sink = Some("alsa_output.pci-0000_00_1f.3.analog-stereo".into());
        assert_eq!(
            state.resolve_follow_for_rebind(),
            Some(FollowResolution::Default(
                "alsa_output.pci-0000_00_1f.3.analog-stereo".into()
            ))
        );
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
        state
            .sinks
            .insert(1, sink("omamic.virtual_sink", "omamic Virtual Sink", false));
        state
            .sinks
            .insert(2, sink("alsa_output.speakers", "Speakers", false));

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
        state.default_sink = Some("alsa_output.speakers".into());
        state.configured_default_sink = Some("alsa_output.headphones".into());
        let _ = state.remove(7);
        assert_eq!(state.metadata_id, Some(42));
        assert_eq!(state.default_sink.as_deref(), Some("alsa_output.speakers"));
        let _ = state.remove(42);
        assert_eq!(state.metadata_id, None);
        assert!(state.metadata.is_none());
        assert_eq!(state.default_sink, None);
        assert_eq!(state.configured_default_sink, None);
    }

    #[test]
    fn configured_default_sink_fallback_when_default_sink_absent() {
        let mut state = test_state();
        state
            .sinks
            .insert(1, sink("alsa_output.headphones", "Headphones", false));
        state
            .sinks
            .insert(2, sink("alsa_output.speakers", "Speakers", false));

        state.configured_default_sink = Some("alsa_output.speakers".into());
        assert_eq!(state.followed().as_deref(), Some("alsa_output.speakers"));

        state.default_sink = Some("alsa_output.headphones".into());
        assert_eq!(state.followed().as_deref(), Some("alsa_output.headphones"));

        state.default_sink = None;
        assert_eq!(state.followed().as_deref(), Some("alsa_output.speakers"));
    }

    #[test]
    fn fifth_rebind_attempt_can_recover_without_exhausting() {
        let mut tracker = CaptureRebindTracker::default();
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Unconnected),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Streaming),
            CaptureStateAction::Ignore
        );
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Unconnected),
            CaptureStateAction::StartRebind
        );

        let mut fault = false;
        // Four attempts fail to connect; each failure schedules only the next attempt.
        for attempt in 1..=4 {
            if tracker.begin_attempt().is_none() {
                fault = true;
            }
            assert!(!fault, "attempt {attempt} must be scheduled");
        }
        // Attempt 5 is scheduled and connects successfully.
        if tracker.begin_attempt().is_none() {
            fault = true;
        }
        assert!(!fault);
        assert_eq!(tracker.attempts(), MAX_REBIND_ATTEMPTS);
        assert!(tracker.mark_connected());
        assert_eq!(
            tracker.on_state_change(false, CaptureStreamTransition::Streaming),
            CaptureStateAction::Recovered
        );
        assert!(!tracker.is_rebinding());
        assert_eq!(tracker.attempts(), 0);
        assert!(!fault, "fifth connected attempt must recover without fault");
    }

    #[test]
    fn exhaustion_triggers_only_after_fifth_attempt_settlement_times_out() {
        let mut tracker = CaptureRebindTracker::default();
        tracker.on_state_change(false, CaptureStreamTransition::Streaming);
        tracker.on_state_change(false, CaptureStreamTransition::Unconnected);
        for _ in 0..MAX_REBIND_ATTEMPTS {
            assert!(tracker.begin_attempt().is_some());
        }
        assert!(tracker.mark_connected());
        // The connected fifth attempt is still awaiting Paused/Streaming.
        assert!(tracker.take_settlement_timeout());
        assert!(
            tracker.begin_attempt().is_none(),
            "exhaustion is signalled only after the fifth attempt times out"
        );
        assert!(tracker.is_rebinding());
    }
}
