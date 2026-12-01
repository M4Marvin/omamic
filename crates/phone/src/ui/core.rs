//! The core object the shell talks to: events in, view models out, effects
//! for the shell to run. Engine operations never cross the bridge; a control
//! thread in here owns the engine, as the Kotlin `SessionService` did. The
//! shell pulls: nothing in here ever calls into the JVM.
use super::{Effect, EngineOp, Event, Model, Note, NoteKind, PairingView, view::UiView};
use crate::{Failure, StatusUpdate};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};

/// One pull from the shell: the latest view and every effect queued for it,
/// in order.
#[derive(uniffi::Record)]
pub struct Batch {
    pub view: UiView,
    pub effects: Vec<Effect>,
}

/// The probe's event name.
#[cfg(target_os = "android")]
fn event_name(event: &Event) -> String {
    match event {
        Event::Start => "Start".into(),
        Event::DeviceName { .. } => "DeviceName".into(),
        Event::Visible(v) => format!("Visible({v})"),
        Event::StartDiscovery => "StartDiscovery".into(),
        Event::RefreshDiscovery => "RefreshDiscovery".into(),
        Event::Pair { computer } => format!("Pair({})", computer.endpoint),
        Event::PairConfirm => "PairConfirm".into(),
        Event::PairCancel => "PairCancel".into(),
        Event::Select { fingerprint } => format!("Select({fingerprint})"),
        Event::Forget => "Forget".into(),
        Event::Connect => "Connect".into(),
        Event::Mic(on) => format!("Mic({on})"),
        Event::Listen(on) => format!("Listen({on})"),
        Event::Mute(muted) => format!("Mute({muted})"),
        Event::EditSettings { .. } => "EditSettings".into(),
        Event::ApplySettings => "ApplySettings".into(),
        Event::SetTrusted(v) => format!("SetTrusted({v})"),
        Event::VoiceEdit { .. } => "VoiceEdit".into(),
        Event::Route { revision, .. } => format!("Route({revision})"),
        Event::IdentityLoaded { stored } => format!(
            "IdentityLoaded({} bytes)",
            stored.as_ref().map(|b| b.len()).unwrap_or(0)
        ),
        Event::PrefsLoaded { .. } => "PrefsLoaded".into(),
        Event::PermissionOutcome {
            granted,
            local_network,
        } => format!("PermissionOutcome(granted={granted}, local_network={local_network})"),
        Event::RefreshRoutes => "RefreshRoutes".into(),
        Event::ServiceStarted { ok, .. } => format!("ServiceStarted(ok={ok})"),
        Event::ServiceStop => "ServiceStop".into(),
        Event::ServiceMute => "ServiceMute".into(),
        Event::DevicesRemoved { ids } => format!("DevicesRemoved({} ids)", ids.len()),
        Event::DiscoveryResults { nearby } => format!("DiscoveryResults({} nearby)", nearby.len()),
        Event::DiscoveryFailed { detail } => format!("DiscoveryFailed({detail})"),
        Event::Discovered {
            fingerprint,
            endpoint,
        } => format!("Discovered({fingerprint} at {endpoint})"),
        Event::UsbChanged { subnets, endpoint } => format!(
            "UsbChanged(subnets={:?}, endpoint={})",
            subnets.as_ref().map(|s| s.len()),
            endpoint.is_some()
        ),
        Event::EngineStatus { update } => format!("EngineStatus(v{})", update.version),
        Event::Tick => "Tick".into(),
        Event::EngineClosed => "EngineClosed".into(),
        Event::EngineFailed { failure } => format!("EngineFailed({failure})"),
        Event::PairingUpdate { view } => format!("PairingUpdate(code={:?})", view.code),
        Event::PairAccepted {
            fingerprint,
            endpoint,
            ..
        } => format!("PairAccepted({fingerprint} at {endpoint})"),
        Event::PairingFinished { note } => note
            .as_ref()
            .map(|n| format!("PairingFinished({:?})", n.kind as i32))
            .unwrap_or_else(|| "PairingFinished".into()),
    }
}

#[cfg(not(target_os = "android"))]
fn event_name(_event: &Event) -> String {
    "other".into()
}

/// One logcat line, for the on-device probes; the tag is searchable.
#[cfg(target_os = "android")]
fn debug_log(text: &str) {
    use std::ffi::CString;
    unsafe extern "C" {
        fn __android_log_write(
            priority: libc::c_int,
            tag: *const libc::c_char,
            text: *const libc::c_char,
        ) -> libc::c_int;
    }
    if let Ok(message) = CString::new(text) {
        // SAFETY: both C strings stay live for the synchronous log call.
        unsafe { __android_log_write(4, c"OmamicDebug".as_ptr(), message.as_ptr()) };
    }
}

#[cfg(not(target_os = "android"))]
fn debug_log(text: &str) {
    eprintln!("OmamicDebug: {text}");
}

/// Everything shared between the FFI calls and the core's threads.
struct Shared {
    /// The Model, mutated only through `dispatch`.
    model: Mutex<Model>,
    /// The published view, its version, and the effects queued for the
    /// shell.
    view: Mutex<ViewSlot>,
    view_changed: Condvar,
    /// The control thread's mailbox.
    engine: mpsc::Sender<EngineOp>,
    /// The one event mailbox; the pump is its only consumer.
    events: mpsc::Sender<Event>,
    /// The one pull thread that drains the slot, remembered by its id: the
    /// drain is single-consumer by construction, and a second caller is a
    /// bug to panic about, not to race.
    consumers: Mutex<Option<std::thread::ThreadId>>,
    /// The engine ops the core consumed, for tests.
    #[cfg(test)]
    recorded: Mutex<Vec<EngineOp>>,
    /// How many events the pump has run, for tests.
    #[cfg(test)]
    dispatched: Mutex<u64>,
    /// The engine, once the control thread opened it, for the level.
    level: Mutex<Option<Arc<crate::Engine>>>,
}

#[derive(Default)]
struct ViewSlot {
    version: u64,
    view: Option<UiView>,
    /// The shell's effects, in order, never dropped: the events are
    /// user- and platform-rate, so a queue that grows is a bug to diagnose
    /// through the pending telemetry, not a condition to drop on.
    effects: Vec<Effect>,
    closed: bool,
}

/// The core. The shell holds one for the app's lifetime.
#[derive(uniffi::Object)]
pub struct UiCore {
    shared: Arc<Shared>,
}

#[uniffi::export]
impl UiCore {
    /// Creates the core, its control thread and its event pump.
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        let (engine_tx, engine_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            model: Mutex::new(Model::default()),
            view: Mutex::new(ViewSlot::default()),
            view_changed: Condvar::new(),
            engine: engine_tx,
            events: event_tx.clone(),
            consumers: Mutex::new(None),
            #[cfg(test)]
            recorded: Mutex::new(Vec::new()),
            #[cfg(test)]
            dispatched: Mutex::new(0),
            level: Mutex::new(None),
        });
        let control_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("omamic-control".into())
            .spawn(move || control_loop(engine_rx, event_tx, control_shared))
            .expect("control thread");
        // One event pipe: the shell's events, the engine's answers and the
        // tick all queue here, FIFO, and only the pump runs them. A panic
        // in one event must not take the pipe down: the loop catches it,
        // logs, and keeps serving the queue.
        let pump = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("omamic-pump".into())
            .spawn(move || {
                for event in event_rx {
                    let pump = Arc::clone(&pump);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                        pump.dispatch(event);
                    }));
                }
            })
            .expect("event pump");
        // The reconnect cadence rides on a once-a-second tick.
        let ticker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("omamic-tick".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let _ = ticker.events.send(Event::Tick);
                }
            })
            .expect("tick thread");
        Arc::new(Self { shared })
    }

    /// Enqueues the event; the pump runs it and the shell sees the answer
    /// through its callback. Fire and forget: one mailbox, so one ordering
    /// for every effect the app runs, and none can be dropped.
    pub fn process(&self, event: Event) {
        if self.shared.events.send(event).is_err() {
            debug_log("event lost: the pump is down");
        }
    }

    /// The view as it stands, for startup and tests.
    pub fn view(&self) -> UiView {
        Shared::lock(&self.shared.view)
            .view
            .clone()
            .unwrap_or_default()
    }

    /// Blocks until a view newer than `seen_view` exists or effects are
    /// pending, then drains everything pending in one call: the view is
    /// the latest, the effects run in order. The shell's one pull thread
    /// is the only caller — a second one panics, because the drain hands
    /// its queue out piecewise and assumes a single consumer.
    pub fn next_batch(&self, seen_view: u64) -> Batch {
        Shared::claim_consumer(&self.shared.consumers);
        let mut slot = Shared::lock(&self.shared.view);
        loop {
            if slot.closed {
                return Batch {
                    view: slot.view.clone().unwrap_or_default(),
                    effects: Vec::new(),
                };
            }
            if slot.version > seen_view || !slot.effects.is_empty() {
                let view = slot.view.clone().unwrap_or_default();
                return Batch {
                    view,
                    effects: std::mem::take(&mut slot.effects),
                };
            }
            slot = Shared::wait(self.shared.view_changed.wait(slot));
        }
    }

    /// The microphone's level over its last frame, for the live meter.
    pub fn microphone_level(&self) -> f32 {
        self.shared
            .level
            .lock()
            .unwrap()
            .as_ref()
            .map(|engine| engine.microphone_level())
            .unwrap_or(0.0)
    }

    /// Stops the core; the shell calls it at teardown. Wakes the pull
    /// thread with `closed` so its `next_batch` returns at once.
    pub fn shutdown(&self) {
        let _ = self.shared.engine.send(EngineOp::Dispose);
        let mut slot = Shared::lock(&self.shared.view);
        slot.closed = true;
        self.shared.view_changed.notify_all();
    }
}

impl Shared {
    /// The lock's guard, poisoned or not: a panic mid-event can leave the
    /// data torn, but a dead core is worse — log loudly and go on.
    fn lock<T>(lock: &'_ Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        lock.lock().unwrap_or_else(|error| {
            debug_log(&format!("poisoned lock recovered: {error}"));
            error.into_inner()
        })
    }

    /// The condvar's guard back, same deal.
    fn wait<T>(
        waited: std::sync::LockResult<std::sync::MutexGuard<'_, T>>,
    ) -> std::sync::MutexGuard<'_, T> {
        waited.unwrap_or_else(|error| {
            debug_log(&format!("poisoned wait recovered: {error}"));
            error.into_inner()
        })
    }

    /// Remembers the one drain thread; a second caller is a bug.
    fn claim_consumer(consumers: &'_ Mutex<Option<std::thread::ThreadId>>) {
        let id = std::thread::current().id();
        let mut consumers = Self::lock(consumers);
        match *consumers {
            Some(known) if known != id => {
                panic!("next_batch has a second caller; the drain is single-consumer")
            }
            Some(_) => {}
            None => *consumers = Some(id),
        }
    }

    /// Runs one event through `update`, publishes the view and queues the
    /// shell's effects. Pump-thread only: every event the app runs comes
    /// through the one mailbox.
    fn dispatch(&self, event: Event) {
        let name = event_name(&event);
        if matches!(
            event,
            Event::Start
                | Event::IdentityLoaded { .. }
                | Event::Pair { .. }
                | Event::PairingFinished { .. }
        ) {
            debug_log(&format!("dispatch {name}"));
        }
        let (before, shell_effects, after) = {
            let before = Self::lock(&self.model).clone();
            let mut model = Self::lock(&self.model);
            let effects = super::update::update(&mut model, event);
            (before, effects, model.clone())
        };
        // Engine effects stay in-core; the shell never sees them.
        let (engine_ops, effects): (Vec<_>, Vec<_>) = shell_effects
            .into_iter()
            .partition(|effect| matches!(effect, Effect::Engine(_)));
        for effect in engine_ops {
            if let Effect::Engine(op) = effect {
                #[cfg(test)]
                Self::lock(&self.recorded).push(op.clone());
                let _ = self.engine.send(op);
            }
        }
        // The view's version grows only when its SETTLED content changed:
        // the per-packet readings and the reconnect bookkeeping ride the
        // view (the diagnostics screen reads them there) but cannot bump
        // it. Any change still wakes the pull, so the readings stay live.
        let pending = {
            let mut slot = Self::lock(&self.view);
            let changed = before != after || slot.view.is_none();
            if changed && (before.settled() != after.settled() || slot.view.is_none()) {
                slot.version += 1;
            }
            if changed {
                slot.view = Some(UiView::of(slot.version, &after));
            }
            slot.effects.extend(effects);
            slot.effects.len()
        };
        if pending >= 1024 {
            debug_log(&format!(
                "ERROR: {pending} effects pending; the pull thread is stuck"
            ));
        } else if pending >= 128 {
            debug_log(&format!("WARNING: {pending} effects pending"));
        }
        #[cfg(test)]
        {
            *Self::lock(&self.dispatched) += 1;
        }
        self.view_changed.notify_all();
    }
}

#[cfg(test)]
impl UiCore {
    /// The engine ops the core has consumed so far, for tests.
    pub fn recorded(&self) -> Vec<EngineOp> {
        Shared::lock(&self.shared.recorded).clone()
    }

    /// How many events the pump has run, for tests.
    pub fn dispatched(&self) -> u64 {
        *Shared::lock(&self.shared.dispatched)
    }

    /// The pending batch, if effects are queued, without blocking. Tests
    /// only; the app's pull blocks in `next_batch`.
    pub fn try_batch(&self) -> Option<Batch> {
        Shared::claim_consumer(&self.shared.consumers);
        let mut slot = Shared::lock(&self.shared.view);
        if slot.effects.is_empty() {
            return None;
        }
        let view = slot.view.clone().unwrap_or_default();
        Some(Batch {
            view,
            effects: std::mem::take(&mut slot.effects),
        })
    }
}

/// The engine's owner: opens and closes it, runs each operation on its own
/// serialized line, and reports every answer back as an event.
fn control_loop(ops: mpsc::Receiver<EngineOp>, events: mpsc::Sender<Event>, shared: Arc<Shared>) {
    debug_log("control thread up");
    let lifetime: Mutex<Option<EngineHandle>> = Mutex::new(None);
    let identity: Mutex<Option<Vec<u8>>> = Mutex::new(None);
    let pairing: Arc<Mutex<Option<Arc<crate::Pairing>>>> = Arc::new(Mutex::new(None));
    for op in ops {
        match op {
            EngineOp::Dispose => {
                if let Some(handle) = lifetime.lock().unwrap().take() {
                    handle.close();
                }
                *shared.level.lock().unwrap() = None;
                break;
            }
            EngineOp::SetIdentity { stored } => {
                debug_log(&format!("SetIdentity {} bytes", stored.len()));
                *identity.lock().unwrap() = Some(stored)
            }
            EngineOp::Pair {
                computer,
                trusted,
                name,
            } => {
                run_pairing(&identity, &pairing, &events, computer, trusted, name);
            }
            EngineOp::PairConfirm => {
                if let Some(pairing) = pairing.lock().unwrap().as_ref() {
                    pairing.confirm();
                }
            }
            EngineOp::PairCancel => {
                if let Some(pairing) = pairing.lock().unwrap().take() {
                    pairing.cancel();
                }
            }
            op => run(&shared, &lifetime, &identity, &pairing, op, &events),
        }
    }
    // Closing on the way out joins the engine's threads.
    let mut lifetime = lifetime.lock().unwrap();
    if let Some(handle) = lifetime.take() {
        handle.close();
    }
}

struct EngineHandle {
    engine: Arc<crate::Engine>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

impl EngineHandle {
    /// Stops the watcher and joins the engine, as `closeEngine` did.
    fn close(self) {
        self.engine.shutdown();
        if let Some(watcher) = self.watcher {
            let _ = watcher.join();
        }
        // Dropping the engine joins its worker thread.
    }
}

fn run(
    shared: &Arc<Shared>,
    lifetime: &Mutex<Option<EngineHandle>>,
    identity: &Mutex<Option<Vec<u8>>>,
    _pairing: &Arc<Mutex<Option<Arc<crate::Pairing>>>>,
    op: EngineOp,
    events: &mpsc::Sender<Event>,
) {
    match op {
        // The pairing ops are intercepted in `control_loop`; they cannot
        // arrive here, and the compiler cannot see that.
        #[allow(
            unreachable_patterns,
            reason = "the pairing ops are handled before `run`"
        )]
        EngineOp::Pair { .. } | EngineOp::PairConfirm | EngineOp::PairCancel => {}
        EngineOp::Dispose => {}
        EngineOp::Connect => match open(shared, lifetime, identity, events) {
            Ok(engine) => forward(events, engine.connect()),
            Err(failure) => fail(events, failure),
        },
        EngineOp::ConnectAt { endpoint } => {
            let Ok(endpoint) = endpoint.parse() else {
                fail(
                    events,
                    Failure::Internal {
                        detail: "bad endpoint".into(),
                    },
                );
                return;
            };
            match open(shared, lifetime, identity, events) {
                Ok(engine) => {
                    let _ = engine.address(endpoint);
                    forward(events, engine.connect());
                }
                Err(failure) => fail(events, failure),
            }
        }
        EngineOp::Apply { settings } => match open(shared, lifetime, identity, events) {
            Ok(engine) => forward(events, engine.set(settings)),
            Err(failure) => fail(events, failure),
        },
        EngineOp::Stop => {
            if let Some(engine) = engine(lifetime) {
                forward(events, engine.stop());
            }
        }
        EngineOp::RefreshReadings => {
            if let Some(engine) = engine(lifetime) {
                forward(events, engine.status());
            }
        }
        EngineOp::SetIdentity { .. } => {}
        EngineOp::RefreshRoutes => match open(shared, lifetime, identity, events) {
            Ok(engine) => forward(events, engine.refresh_routes()),
            Err(failure) => fail(events, failure),
        },
        EngineOp::Route { revision, route } => match open(shared, lifetime, identity, events) {
            Ok(engine) => forward(events, engine.route(revision, route)),
            Err(failure) => fail(events, failure),
        },
        EngineOp::Voice { revision, voice } => match open(shared, lifetime, identity, events) {
            Ok(engine) => forward(events, engine.voice(revision, voice)),
            Err(failure) => fail(events, failure),
        },
        EngineOp::Forget => {
            if let Some(engine) = engine(lifetime) {
                let _ = engine.forget();
            }
        }
        EngineOp::Address { endpoint } => {
            let Ok(endpoint) = endpoint.parse() else {
                return;
            };
            if let Some(engine) = engine(lifetime) {
                let _ = engine.address(endpoint);
            }
        }
        EngineOp::Disconnect => {
            if let Some(handle) = lifetime.lock().unwrap().take() {
                handle.close();
            }
            *shared.level.lock().unwrap() = None;
            let _ = events.send(Event::EngineClosed);
        }
    }
}

/// The engine, if one is open.
fn engine(lifetime: &Mutex<Option<EngineHandle>>) -> Option<Arc<crate::Engine>> {
    lifetime
        .lock()
        .unwrap()
        .as_ref()
        .map(|handle| Arc::clone(&handle.engine))
}

/// Opens the engine with the stored identity, as `openEngine` did; a core
/// without one reports the pairing-first note through a failure.
fn open(
    shared: &Arc<Shared>,
    lifetime: &Mutex<Option<EngineHandle>>,
    identity: &Mutex<Option<Vec<u8>>>,
    events: &mpsc::Sender<Event>,
) -> Result<Arc<crate::Engine>, Failure> {
    let mut lifetime = lifetime.lock().unwrap();
    if let Some(handle) = lifetime.as_ref() {
        return Ok(Arc::clone(&handle.engine));
    }
    let stored = identity
        .lock()
        .unwrap()
        .clone()
        .ok_or(Failure::NotConnected)?;
    let engine = crate::Engine::new(crate::registry_phone(stored)?)?;
    let watcher_engine = Arc::clone(&engine);
    let events = events.clone();
    let watcher = std::thread::Builder::new()
        .name("omamic-watch".into())
        .spawn(move || watcher_loop(watcher_engine, events))
        .ok();
    *lifetime = Some(EngineHandle {
        engine: Arc::clone(&engine),
        watcher,
    });
    *shared.level.lock().unwrap() = Some(Arc::clone(&engine));
    Ok(engine)
}

/// Runs the pairing against `computer` on its own thread, reporting every
/// state as an event, as the Kotlin pairing loop did.
fn run_pairing(
    identity: &Mutex<Option<Vec<u8>>>,
    slot: &Arc<Mutex<Option<Arc<crate::Pairing>>>>,
    events: &mpsc::Sender<Event>,
    computer: super::Computer,
    trusted: bool,
    name: String,
) {
    let run = (|| -> Result<(), crate::Failure> {
        debug_log(&format!("pairing to {}", computer.endpoint));
        let Ok(endpoint) = computer.endpoint.parse() else {
            return Err(crate::Failure::Internal {
                detail: "bad endpoint".into(),
            });
        };
        let stored = identity.lock().unwrap().clone();
        debug_log(&format!("pairing identity present: {}", stored.is_some()));
        let stored = stored.ok_or(crate::Failure::NotConnected)?;
        let phone = crate::registry_phone(stored)?;
        let pairing =
            crate::Pairing::new(phone, endpoint, computer.fingerprint.clone(), name, trusted)?;
        *slot.lock().unwrap() = Some(Arc::clone(&pairing));
        let slot = Arc::clone(slot);
        let events = events.clone();
        std::thread::Builder::new()
            .name("omamic-pair".into())
            .spawn(move || {
                let mut state = pairing.state();
                loop {
                    match &state {
                        crate::PairingState::Connecting => {}
                        // Trusted mode pairs without showing a code at all.
                        crate::PairingState::Reviewing { code } => {
                            if !trusted {
                                let _ = events.send(Event::PairingUpdate {
                                    view: PairingView {
                                        name: computer.name.clone(),
                                        code: Some(code.clone()),
                                        confirm: false,
                                    },
                                });
                            }
                        }
                        crate::PairingState::Confirming { code } => {
                            if !trusted {
                                let _ = events.send(Event::PairingUpdate {
                                    view: PairingView {
                                        name: computer.name.clone(),
                                        code: Some(code.clone()),
                                        confirm: true,
                                    },
                                });
                            }
                        }
                        crate::PairingState::Accepted {
                            certificate,
                            endpoint,
                            fingerprint,
                        } => {
                            let _ = events.send(Event::PairAccepted {
                                name: computer.name.clone(),
                                certificate: certificate.clone(),
                                endpoint: endpoint.to_string(),
                                fingerprint: fingerprint.clone(),
                            });
                            break;
                        }
                        crate::PairingState::Cancelled => {
                            let _ = events.send(Event::PairingFinished {
                                note: Some(Note {
                                    kind: NoteKind::PairingCancelled,
                                    detail: None,
                                }),
                            });
                            break;
                        }
                        crate::PairingState::Failed { failure } => {
                            let _ = events.send(Event::PairingFinished {
                                note: Some(Note {
                                    kind: NoteKind::PairingFailed,
                                    detail: Some(failure.to_string()),
                                }),
                            });
                            break;
                        }
                    }
                    let previous = state;
                    state = pairing.next_state(previous);
                }
                // The job is over; the slot is clear for the next pairing.
                *slot.lock().unwrap() = None;
            })
            .ok();
        Ok(())
    })();
    if let Err(failure) = run {
        let _ = events.send(Event::PairingFinished {
            note: Some(Note {
                kind: NoteKind::PairingFailed,
                detail: Some(failure.to_string()),
            }),
        });
    }
}

/// Publishes every status change the engine reports, until it shuts down.
fn watcher_loop(engine: Arc<crate::Engine>, events: mpsc::Sender<Event>) {
    let mut seen = 0u64;
    loop {
        let update = match engine.changes(seen) {
            Ok(update) => update,
            Err(_) => return,
        };
        seen = update.version;
        if events.send(Event::EngineStatus { update }).is_err() {
            return;
        }
    }
}

fn forward(events: &mpsc::Sender<Event>, result: Result<StatusUpdate, Failure>) {
    match result {
        Ok(update) => {
            let _ = events.send(Event::EngineStatus { update });
        }
        Err(failure) => fail(events, failure),
    }
}

fn fail(events: &mpsc::Sender<Event>, failure: Failure) {
    let _ = events.send(Event::EngineFailed { failure });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::update::retry_delay;
    use crate::ui::{
        Computer, NoteKind, PairingView, ServiceAction, Subnet, UsbEndpoint, VoiceEdit, VoiceField,
    };
    use std::time::{Duration, Instant};

    /// The core with its pull. `process` settles: when it returns, the
    /// pump has run the event and everything queued before it, so
    /// assertions read a settled view instead of racing the pump.
    struct TestCore {
        core: Arc<UiCore>,
    }

    impl TestCore {
        fn new() -> Self {
            Self {
                core: UiCore::new(),
            }
        }
        fn process(&self, event: Event) {
            self.core.process(event);
            self.settle();
        }
        /// One no-op sentinel behind the event completes only when
        /// everything enqueued before it has run: the pump is FIFO, so a
        /// settled sentinel means a drained queue.
        fn settle(&self) {
            let before = self.core.dispatched();
            self.core.process(Event::Visible(false));
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.core.dispatched() == before {
                assert!(Instant::now() < deadline, "the pump never caught up");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        /// The effects queued since the last `drain`, in order, without
        /// the housekeeping an engine answer pushes on its own: the publish
        /// path's service bookkeeping rides every fold, so a drain asserts
        /// on what an event asked for, never on the engine's own answers.
        fn drain(&self) -> Vec<Effect> {
            let mut effects = Vec::new();
            while let Some(batch) = self.core.try_batch() {
                effects.extend(batch.effects);
            }
            effects
                .into_iter()
                .filter(|effect| {
                    !matches!(
                        effect,
                        Effect::HoldLocks
                            | Effect::ReleaseLocks
                            | Effect::ServiceNotify { .. }
                            | Effect::ServiceRemoveForeground
                            | Effect::Discover { start: false, .. }
                    )
                })
                .collect()
        }
        fn view(&self) -> UiView {
            self.core.view()
        }
        fn recorded(&self) -> Vec<EngineOp> {
            self.core.recorded()
        }
    }

    fn test_core() -> TestCore {
        TestCore::new()
    }

    /// A local UDP port nobody answers: an engine that dials it hangs for
    /// its whole handshake timeout, so no engine answer folds while a test
    /// asserts. (A TEST-NET address would fail fast on some machines, and
    /// its fold would race the assertions.)
    fn hung_endpoint() -> std::net::SocketAddr {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        std::mem::forget(socket);
        address
    }

    /// A registry with one saved computer, selected, pointing at a dial
    /// that hangs. The certificate is real (a garbage pin fails the
    /// engine's local cert check at once, and the fold would answer the
    /// test before it asserts) and cached (the tests read the saved list
    /// from a fresh copy, so the fingerprint must be stable).
    fn stored() -> Vec<u8> {
        static STORED: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        STORED
            .get_or_init(|| {
                let desktop =
                    rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
                crate::registry_remember(
                    crate::registry_create().unwrap(),
                    "Studio".into(),
                    desktop.cert.der().to_vec(),
                    hung_endpoint(),
                )
                .unwrap()
            })
            .clone()
    }

    #[test]
    fn starting_loads_the_identity_prefs_and_starts_discovery() {
        let t = test_core();
        t.process(Event::Start);
        let effects = t.drain();
        assert!(effects.contains(&Effect::LoadIdentity));
        assert!(effects.contains(&Effect::LoadPrefs));
        assert!(effects.contains(&Effect::Discover {
            start: true,
            reconnect: false
        }));
    }

    #[test]
    fn the_view_only_bumps_when_its_content_changes() {
        let t = test_core();
        assert_eq!(t.view().version, 0);
        t.process(Event::Start);
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let ready = t.view();
        assert!(ready.ready, "the view is ready once the identity landed");
        t.process(Event::Visible(true));
        assert_eq!(t.view().version, ready.version, "nothing changed");
        t.process(Event::Mic(true));
        let after = t.view();
        assert!(after.version > ready.version, "a toggle moves the view");
        assert!(after.pending, "the toggle is in flight");
    }

    #[test]
    fn events_from_two_threads_serialize_in_the_one_pipe() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let version = t.view().version;
        let workers: Vec<_> = (0..2)
            .map(|worker| {
                let core = Arc::clone(&t.core);
                std::thread::spawn(move || {
                    for step in 0..25 {
                        core.process(Event::DeviceName {
                            name: format!("phone {worker}/{step}"),
                        });
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        t.settle();
        // Every event ran exactly once: each changed the name, so the
        // version moved fifty times and none was dropped or doubled.
        assert_eq!(
            t.view().version,
            version + 50,
            "events were lost or doubled"
        );
    }

    #[test]
    fn a_visible_computer_is_retried_soon_with_backoff() {
        let delays: [Duration; 5] = [
            Duration::from_millis(2_000),
            Duration::from_millis(4_000),
            Duration::from_millis(8_000),
            Duration::from_millis(16_000),
            Duration::from_millis(16_000),
        ];
        assert_eq!(
            delays,
            (0..5)
                .map(|failures| retry_delay(true, failures))
                .collect::<Vec<_>>()
                .as_slice()
        );
        assert_eq!(
            Duration::from_secs(60),
            retry_delay(false, 0),
            "a computer that is not on the network is retried rarely"
        );
        assert_eq!(Duration::from_secs(60), retry_delay(false, 10));
    }

    #[test]
    fn the_tick_reconnects_quietly_when_the_screens_want_it() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let selected = crate::registry_saved(stored()).unwrap()[0]
            .fingerprint
            .clone();
        t.process(Event::Select {
            fingerprint: selected.clone(),
        });
        t.process(Event::DiscoveryResults {
            nearby: vec![computer("Studio", &selected, &["192.0.2.1:47165"])],
        });
        t.process(Event::Tick);
        assert!(t.view().quiet, "the reconnect went quietly");
        assert!(
            t.recorded().iter().any(|op| matches!(
                op,
                EngineOp::ConnectAt { endpoint } if endpoint == "192.0.2.1:47165"
            )),
            "the tick dialed the computer"
        );
    }

    #[test]
    fn an_unpaired_phone_is_told_to_pair_first() {
        let t = test_core();
        t.process(Event::Mic(true));
        let view = t.view();
        assert!(
            matches!(
                view.message.map(|note| note.kind),
                Some(NoteKind::MessagePairFirst)
            ),
            "an unpaired phone is told to pair first"
        );
        assert!(!view.pending, "nothing is in flight");
    }

    #[test]
    fn the_microphone_gate_runs_permissions_service_then_engine() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        assert!(t.view().paired);
        t.process(Event::Mic(true));
        assert!(
            t.drain().iter().any(|effect| matches!(
                effect,
                Effect::RequestPermissions {
                    microphone: true,
                    ..
                }
            )),
            "the microphone asks for its permission"
        );
        t.process(Event::PermissionOutcome {
            granted: true,
            local_network: false,
        });
        assert!(
            t.drain().iter().any(|effect| matches!(
                effect,
                Effect::ServiceStart {
                    action: ServiceAction::Start,
                    settings: Some(_)
                }
            )),
            "the service is started with the pending settings"
        );
        t.process(Event::ServiceStarted {
            ok: true,
            settings: t.view().settings,
        });
        assert!(
            t.drain().is_empty(),
            "the engine apply runs in-core, never across the bridge"
        );
        assert!(
            matches!(
                t.recorded().iter().next_back(),
                Some(EngineOp::Apply { settings }) if settings.mic && !settings.playback
            ),
            "the apply is the engine's latest op: {:?}",
            t.recorded()
        );
    }

    #[test]
    fn a_denied_permission_clears_the_flight_and_says_so() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        t.process(Event::Mic(true));
        t.drain();
        t.process(Event::PermissionOutcome {
            granted: false,
            local_network: false,
        });
        assert!(t.drain().is_empty());
        let view = t.view();
        assert!(!view.pending);
        assert!(matches!(
            view.message.map(|note| note.kind),
            Some(NoteKind::PermissionDenied)
        ));
    }

    fn computer(name: &str, fingerprint: &str, endpoints: &[&str]) -> Computer {
        Computer {
            name: name.into(),
            fingerprint: fingerprint.into(),
            endpoint: endpoints[0].into(),
            endpoints: endpoints.iter().map(|e| e.to_string()).collect(),
            version: crate::protocol_version().to_string(),
        }
    }

    #[test]
    fn pairing_runs_in_core_and_pins_the_accepted_computer() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        t.process(Event::DeviceName {
            name: "Pixel".into(),
        });
        // The pairing op never crosses the bridge.
        // A local UDP socket nobody answers: the pairing dials it and hangs
        // for its whole 5 s timeout, so the real pairing thread stays quiet
        // while the test drives its own pairing events.
        // A local UDP socket nobody answers: the pairing and the connect
        // both dial it and hang for their whole timeout, so the real
        // pairing thread and the engine stay quiet while the test drives
        // its own pairing events.
        let quiet = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let dialed = quiet.local_addr().unwrap().to_string();
        t.process(Event::Pair {
            computer: computer("Studio", &"a".repeat(64), &[&dialed]),
        });
        assert!(t.drain().is_empty(), "the pairing runs in-core");
        assert!(t.view().pairing.is_some(), "the card is up");
        // The computer accepted; the code shows while it reviews (untrusted).
        t.process(Event::PairingUpdate {
            view: PairingView {
                name: "Studio".into(),
                code: Some("123456".into()),
                confirm: false,
            },
        });
        assert_eq!(
            t.view().pairing.as_ref().unwrap().code.as_deref(),
            Some("123456")
        );
        // Acceptance pins the computer and connects, in-core.
        t.process(Event::PairAccepted {
            name: "Studio".into(),
            certificate: vec![9, 9, 9],
            endpoint: dialed,
            fingerprint: "b".repeat(64),
        });
        let accepted = t.drain();
        assert!(
            accepted.len() == 1 && matches!(accepted[0], Effect::SaveIdentity { .. }),
            "only the identity save crosses the bridge: {accepted:?}"
        );
        assert!(
            t.recorded()
                .iter()
                .any(|op| matches!(op, EngineOp::Connect)),
            "the connect ran in-core"
        );
        let view = t.view();
        assert!(view.paired && view.selected.as_deref() == Some(&"b".repeat(64)));
        assert!(matches!(
            view.message.map(|note| note.kind),
            Some(NoteKind::PairedWith)
        ));
        assert!(view.pairing.is_none());
        // The registry kept the new computer; the saved list is on the view.
        assert!(
            t.view()
                .saved
                .iter()
                .any(|computer| computer.name == "Studio"),
            "the accepted computer is saved"
        );
    }

    #[test]
    fn discovery_orders_tether_endpoints_and_stores_new_addresses() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        t.process(Event::Select {
            fingerprint: crate::registry_saved(stored()).unwrap()[0]
                .fingerprint
                .clone(),
        });
        // The tether is up; the shell reports its subnets and what it found.
        t.process(Event::UsbChanged {
            subnets: Some(vec![subnet_fixture("192.168.42.10", 24)]),
            endpoint: None,
        });
        let nearby = vec![
            computer(
                "Studio",
                &"c".repeat(64),
                &["192.168.1.5:47165", "192.168.42.7:47165"],
            ),
            computer("Old", &"d".repeat(64), &["192.168.1.9:47165"]),
        ];
        t.process(Event::DiscoveryResults { nearby });
        let view = t.view();
        assert_eq!(
            view.nearby[0].endpoint, "192.168.42.7:47165",
            "the tether endpoint sorts first"
        );
        assert!(
            view.nearby.iter().all(|computer| computer.compatible()),
            "incompatible computers are split out"
        );
        assert!(
            view.nearby
                .iter()
                .any(|computer| computer.fingerprint == "c".repeat(64)),
            "the selected computer stays in the list"
        );
    }

    #[test]
    fn the_tether_address_moves_the_session_and_the_wired_one_is_kept() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let selected = crate::registry_saved(stored()).unwrap()[0]
            .fingerprint
            .clone();
        t.process(Event::Select {
            fingerprint: selected.clone(),
        });
        // Discovery saw the computer on Wi-Fi.
        t.process(Event::UsbChanged {
            subnets: Some(vec![]),
            endpoint: None,
        });
        t.process(Event::DiscoveryResults {
            nearby: vec![computer("Studio", &selected, &["192.168.1.5:47165"])],
        });
        // The tether comes up and resolves the same computer there.
        t.process(Event::UsbChanged {
            subnets: Some(vec![subnet_fixture("192.168.42.10", 24)]),
            endpoint: Some(UsbEndpoint {
                fingerprint: selected.clone(),
                endpoint: "192.168.42.7:47165".into(),
            }),
        });
        // The selected computer's saved address now points at the tether.
        let view = t.view();
        let saved = view
            .saved
            .iter()
            .find(|computer| computer.fingerprint == selected)
            .expect("the selected computer is saved");
        assert_eq!(
            saved.endpoint.to_string(),
            "192.168.42.7:47165",
            "the tether address is saved"
        );
        assert!(view.quiet, "the reconnect went quietly");
    }

    fn subnet_fixture(address: &str, prefix: u8) -> Subnet {
        let octets: Vec<u8> = address.split('.').map(|o| o.parse().unwrap()).collect();
        Subnet {
            address: u32::from_be_bytes(octets.try_into().unwrap()),
            prefix,
        }
    }

    #[test]
    fn the_voice_card_edits_rebase_against_the_computer() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let mut status = status_fixture();
        let mut routes = crate::DesktopRoutes {
            voice_runtime: None,
            mic_available: Some(true),
            platform: "linux".into(),
            name: "Studio".into(),
            endpoints: vec![],
            effective: None,
            resolved: None,
            revision: 7,
            voice: crate::VoiceSettings {
                suppression: crate::Suppression::None,
                auto_level: false,
                eq_db: [0, 0, 0],
                input_sensitivity: crate::InputSensitivity::Off,
            },
            suppression_algorithms: vec![crate::Suppression::None, crate::Suppression::Rnnoise],
        };
        status.desktop_routes = Some(routes.clone());
        t.process(Event::EngineStatus {
            update: crate::StatusUpdate {
                version: 1,
                status: status.clone(),
            },
        });
        // The person turns RNNoise on.
        t.process(Event::VoiceEdit {
            edit: VoiceEdit::Suppression(crate::Suppression::Rnnoise),
        });
        assert!(
            t.drain().is_empty(),
            "the engine call never crosses the bridge"
        );
        assert!(
            t.recorded()
                .iter()
                .any(|op| matches!(op, EngineOp::Voice { revision: 7, .. })),
            "the edit went to the engine at the routes' revision"
        );
        assert_eq!(
            t.view().voice_draft.as_ref().unwrap().suppression,
            crate::Suppression::Rnnoise,
            "the draft holds the edit"
        );
        // The computer echoes RNNoise: nothing is pending any more.
        routes.voice.suppression = crate::Suppression::Rnnoise;
        status.desktop_routes = Some(routes);
        t.process(Event::EngineStatus {
            update: crate::StatusUpdate { version: 2, status },
        });
        let view = t.view();
        assert!(
            !view.voice_pending.contains(&VoiceField::Suppression),
            "the computer confirmed the suppression"
        );
    }

    #[test]
    fn the_service_notification_actions_drive_the_same_toggles() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let ops = t.recorded().len();
        t.process(Event::ServiceMute);
        // Muting without a running microphone does nothing.
        assert_eq!(
            t.recorded().len(),
            ops,
            "no microphone direction, no mute op"
        );
        t.process(Event::ServiceStop);
        // A stop without audio is still a clean stop request, in-core.
        assert!(
            matches!(
                t.recorded().iter().next_back(),
                Some(EngineOp::Apply { settings }) if !settings.mic && !settings.playback
            ),
            "the stop applies both directions off: {:?}",
            t.recorded()
        );
    }

    #[test]
    fn the_screens_mute_applies_while_the_microphone_direction_is_on() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        t.process(Event::Mic(true));
        t.drain();
        // Both mutes go back to back without settling between: the pump is
        // FIFO, so no engine fold can slip between them and clobber the
        // settings the unmute reads. The pipe's ordering is what makes the
        // pair deterministic.
        t.core.process(Event::Mute(true));
        t.core.process(Event::Mute(false));
        t.settle();
        assert!(
            t.drain().is_empty(),
            "the engine ops never cross the bridge"
        );
        let mutes: Vec<bool> = t
            .recorded()
            .iter()
            .filter_map(|op| match op {
                EngineOp::Apply { settings } => Some(settings.muted),
                _ => None,
            })
            .collect();
        assert_eq!(
            mutes,
            [true, false],
            "the mute and the unmute both applied: {:?}",
            t.recorded()
        );
    }

    #[test]
    fn the_mute_needs_the_microphone_direction() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        t.process(Event::Mute(true));
        assert!(t.drain().is_empty(), "no microphone direction, no mute");
    }

    #[test]
    fn the_engine_answer_lands_in_the_view() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let status = crate::engine::Status {
            state: crate::SessionState::Authenticated,
            desktop: "192.0.2.1:47165".parse().unwrap(),
            ..status_fixture()
        };
        t.process(Event::EngineStatus {
            update: crate::StatusUpdate { version: 1, status },
        });
        let view = t.view();
        assert!(view.status.is_some(), "the status is on the view");
        assert!(
            !view.pending && !view.audio_pending,
            "the flight cleared when the engine answered"
        );
        // A strictly older status is dropped, as `newest` did.
        t.process(Event::EngineStatus {
            update: crate::StatusUpdate {
                version: 0,
                status: status_fixture(),
            },
        });
        assert!(t.drain().is_empty(), "no effects for a stale status");
    }

    #[test]
    fn a_reading_folds_without_bumping_the_version() {
        let t = test_core();
        t.process(Event::IdentityLoaded {
            stored: Some(stored()),
        });
        let mut status = status_fixture();
        status.rtt_ms = Some(40.0);
        t.process(Event::EngineStatus {
            update: crate::StatusUpdate {
                version: 1,
                status: status.clone(),
            },
        });
        assert_eq!(
            t.view().status.as_ref().unwrap().rtt_ms,
            Some(40.0),
            "the reading is on the view"
        );
        // The same status with a fresh reading, pushed from another thread
        // while this one blocks in the pull: the batch must wake, carry the
        // reading, and leave the version — the recomposition currency —
        // exactly where it was.
        t.drain();
        let seen = t.view().version;
        let core = Arc::clone(&t.core);
        let pusher = std::thread::spawn(move || {
            let mut fresh = status;
            fresh.rtt_ms = Some(42.0);
            core.process(Event::EngineStatus {
                update: crate::StatusUpdate {
                    version: 2,
                    status: fresh,
                },
            });
        });
        let batch = t.core.next_batch(seen);
        pusher.join().unwrap();
        assert_eq!(
            batch.view.version, seen,
            "a reading alone must not bump the version"
        );
        assert_eq!(
            batch.view.status.as_ref().unwrap().rtt_ms,
            Some(42.0),
            "the reading rides the batch"
        );
    }

    /// A synthetic engine status, shaped like a connected idle session.
    fn status_fixture() -> crate::engine::Status {
        crate::engine::Status {
            state: crate::SessionState::Authenticated,
            reconnect_allowed: true,
            revoked: false,
            enrolled: true,
            desktop: "192.0.2.1:47165".parse().unwrap(),
            connected_endpoint: Some("192.0.2.1:47165".parse().unwrap()),
            desired: crate::Settings::default(),
            microphone: crate::Direction {
                running: false,
                error: None,
            },
            listening: crate::Direction {
                running: false,
                error: None,
            },
            owner: None,
            ownership_generation: None,
            owned: false,
            desktop_routes: None,
            error: None,
            audio: None,
            callback_frames: None,
            rtt_ms: None,
            listening_stats: None,
            transport_drops: None,
        }
    }
}
