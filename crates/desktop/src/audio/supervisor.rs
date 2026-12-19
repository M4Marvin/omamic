use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
use crate::audio::backoff::Backoff;
use crate::audio::backoff::RESET_AFTER;
#[cfg(target_os = "linux")]
use crate::audio::mic::Backoff;
use crate::log::warning;

pub type BoxError = Box<dyn std::error::Error>;

pub enum ServeOutcome {
    CleanStop,
    Fatal(BoxError),
    Restartable(BoxError),
}

pub trait AudioBackend {
    fn name(&self) -> &'static str;

    fn serve_once(&mut self) -> ServeOutcome;

    fn wait_for_retry(&mut self, delay: Duration) -> bool;
}

pub(crate) fn classify_serve_outcome(
    fatal_msg: Option<String>,
    engine_finish: Result<(), BoxError>,
    stopped: bool,
    backend_err: Option<BoxError>,
) -> ServeOutcome {
    if let Some(msg) = fatal_msg {
        return ServeOutcome::Fatal(msg.into());
    }
    if let Err(err) = engine_finish {
        return ServeOutcome::Fatal(err);
    }
    if stopped {
        return ServeOutcome::CleanStop;
    }
    match backend_err {
        Some(err) => ServeOutcome::Restartable(err),
        None => ServeOutcome::CleanStop,
    }
}

#[cfg(any(windows, test))]
pub(crate) struct WorkerThreadGuard<W: Send + 'static, R: Send + 'static> {
    notify: std::sync::mpsc::Sender<W>,
    ready_rx: Option<std::sync::mpsc::Receiver<R>>,
    handle: Option<std::thread::JoinHandle<()>>,
    close_msg: Option<W>,
}

#[cfg(any(windows, test))]
impl<W: Send + 'static, R: Send + 'static> WorkerThreadGuard<W, R> {
    pub(crate) fn new(
        notify: std::sync::mpsc::Sender<W>,
        ready_rx: std::sync::mpsc::Receiver<R>,
        handle: std::thread::JoinHandle<()>,
        close_msg: W,
    ) -> Self {
        Self {
            notify,
            ready_rx: Some(ready_rx),
            handle: Some(handle),
            close_msg: Some(close_msg),
        }
    }

    #[cfg(test)]
    pub(crate) fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    pub(crate) fn try_recv(&self) -> Result<R, std::sync::mpsc::TryRecvError> {
        match self.ready_rx.as_ref() {
            Some(rx) => rx.try_recv(),
            None => Err(std::sync::mpsc::TryRecvError::Disconnected),
        }
    }

    pub(crate) fn shutdown_and_join(&mut self) {
        if let Some(msg) = self.close_msg.take() {
            let _ = self.notify.send(msg);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.ready_rx.take();
    }
}

#[cfg(any(windows, test))]
impl<W: Send + 'static, R: Send + 'static> Drop for WorkerThreadGuard<W, R> {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenDisposition {
    RouteCommand,
    FollowReopen,
    Stale,
}

#[cfg(any(windows, test))]
#[derive(Debug)]
pub(crate) struct SingleOwnerRouteState {
    is_follow: bool,
    has_capture_route: bool,
    capture_id: Option<String>,
    next_gen: u64,
    pending_route_gen: Option<u64>,
    pending_follow_gen: Option<u64>,
    latest_default_id: Option<String>,
}

#[cfg(any(windows, test))]
impl SingleOwnerRouteState {
    pub(crate) fn new(is_follow: bool, initial_capture_id: Option<String>) -> Self {
        Self {
            is_follow,
            has_capture_route: initial_capture_id.is_some(),
            capture_id: initial_capture_id.clone(),
            next_gen: 1,
            pending_route_gen: None,
            pending_follow_gen: None,
            latest_default_id: initial_capture_id,
        }
    }

    fn alloc_gen(&mut self) -> u64 {
        let generation = self.next_gen;
        self.next_gen += 1;
        generation
    }

    pub(crate) fn begin_route(&mut self) -> u64 {
        let generation = self.alloc_gen();
        self.pending_route_gen = Some(generation);
        self.pending_follow_gen = None;
        generation
    }

    pub(crate) fn classify_opened(&self, generation: u64) -> OpenDisposition {
        if self.pending_route_gen == Some(generation) {
            OpenDisposition::RouteCommand
        } else if self.pending_follow_gen == Some(generation) {
            OpenDisposition::FollowReopen
        } else {
            OpenDisposition::Stale
        }
    }

    pub(crate) fn commit_route(&mut self, is_follow: bool, capture_id: Option<String>) {
        self.pending_route_gen = None;
        self.pending_follow_gen = None;
        self.is_follow = is_follow;
        self.has_capture_route = true;
        if is_follow {
            self.latest_default_id = capture_id.clone();
        }
        self.capture_id = capture_id;
    }

    pub(crate) fn abort_route(&mut self) {
        self.pending_route_gen = None;
    }

    pub(crate) fn finish_follow(&mut self, capture_id: Option<String>) {
        self.pending_follow_gen = None;
        self.capture_id = capture_id;
    }

    pub(crate) fn clear_active_capture(&mut self) {
        self.capture_id = None;
    }

    pub(crate) fn on_devices_changed(&mut self, default_render_id: Option<String>) -> Option<u64> {
        self.latest_default_id = default_render_id;
        self.maybe_begin_follow(false)
    }

    pub(crate) fn maybe_begin_follow(&mut self, force: bool) -> Option<u64> {
        if !self.is_follow || !self.has_capture_route {
            return None;
        }
        if self.pending_route_gen.is_some() || self.pending_follow_gen.is_some() {
            return None;
        }
        if !force && self.capture_id == self.latest_default_id {
            return None;
        }
        let generation = self.alloc_gen();
        self.pending_follow_gen = Some(generation);
        Some(generation)
    }
}

#[cfg(test)]
pub const POWER_RESUME_SETTLE: Duration = Duration::from_millis(1_500);

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum SupervisorState {
    Stopped,
    Starting,
    Running {
        endpoint_id: Option<String>,
        generation: u64,
    },
    Rebinding {
        reason: String,
        attempt: u32,
    },
    Faulted {
        code: String,
        remediation: String,
    },
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorEvent {
    Start,
    Running {
        endpoint_id: Option<String>,
    },
    DefaultDeviceChanged {
        endpoint_id: Option<String>,
    },
    AudioServerRestart {
        reason: String,
    },
    PowerSuspend,
    PowerResume,
    DeviceUnplugged {
        endpoint_id: String,
        fallback_available: bool,
    },
    Fault {
        code: String,
        remediation: String,
    },
    Stop,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorAction {
    None,
    StartBackend,
    RebindAfter { delay: Duration, attempt: u32 },
    PauseForSuspend,
    ResumeAfterSettle { settle: Duration },
    EmitFault { code: String, remediation: String },
    Shutdown,
}

#[cfg(test)]
pub struct AudioSupervisor {
    state: SupervisorState,
    generation: u64,
    attempt: u32,
    backoff: Backoff,
    suspended: bool,
}

#[cfg(test)]
impl Default for AudioSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl AudioSupervisor {
    pub fn new() -> Self {
        Self {
            state: SupervisorState::Stopped,
            generation: 0,
            attempt: 0,
            backoff: Backoff::default(),
            suspended: false,
        }
    }

    pub fn state(&self) -> &SupervisorState {
        &self.state
    }

    pub fn state_label(&self) -> &'static str {
        match &self.state {
            SupervisorState::Stopped => "stopped",
            SupervisorState::Starting => "starting",
            SupervisorState::Running { .. } => "running",
            SupervisorState::Rebinding { .. } => "rebinding",
            SupervisorState::Faulted { .. } => "faulted",
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn begin_rebind(&mut self, reason: String) -> SupervisorAction {
        self.attempt = self.attempt.saturating_add(1);
        let attempt = self.attempt;
        let delay = self.backoff.next();
        self.state = SupervisorState::Rebinding { reason, attempt };
        SupervisorAction::RebindAfter { delay, attempt }
    }

    pub fn transition(&mut self, event: SupervisorEvent) -> SupervisorAction {
        match event {
            SupervisorEvent::Stop => {
                if matches!(self.state, SupervisorState::Stopped) {
                    self.suspended = false;
                    return SupervisorAction::None;
                }
                self.suspended = false;
                self.attempt = 0;
                self.backoff.reset();
                self.state = SupervisorState::Stopped;
                SupervisorAction::Shutdown
            }
            SupervisorEvent::Start => match &self.state {
                SupervisorState::Stopped | SupervisorState::Faulted { .. } => {
                    self.suspended = false;
                    self.attempt = 0;
                    self.backoff.reset();
                    self.state = SupervisorState::Starting;
                    SupervisorAction::StartBackend
                }
                SupervisorState::Starting
                | SupervisorState::Running { .. }
                | SupervisorState::Rebinding { .. } => SupervisorAction::None,
            },
            SupervisorEvent::Running { endpoint_id } => match &self.state {
                SupervisorState::Stopped | SupervisorState::Faulted { .. } => {
                    SupervisorAction::None
                }
                SupervisorState::Starting
                | SupervisorState::Running { .. }
                | SupervisorState::Rebinding { .. } => {
                    if self.suspended {
                        return SupervisorAction::None;
                    }
                    self.generation = self.generation.saturating_add(1);
                    self.attempt = 0;
                    self.backoff.reset();
                    self.state = SupervisorState::Running {
                        endpoint_id,
                        generation: self.generation,
                    };
                    SupervisorAction::None
                }
            },
            SupervisorEvent::DefaultDeviceChanged { endpoint_id } => {
                if self.suspended {
                    return SupervisorAction::None;
                }
                match &self.state {
                    SupervisorState::Stopped | SupervisorState::Faulted { .. } => {
                        SupervisorAction::None
                    }
                    SupervisorState::Running {
                        endpoint_id: current,
                        ..
                    } if current == &endpoint_id => SupervisorAction::None,
                    SupervisorState::Starting
                    | SupervisorState::Running { .. }
                    | SupervisorState::Rebinding { .. } => {
                        self.begin_rebind("default_device_changed".to_string())
                    }
                }
            }
            SupervisorEvent::AudioServerRestart { reason } => {
                if self.suspended || matches!(self.state, SupervisorState::Stopped) {
                    return SupervisorAction::None;
                }
                self.begin_rebind(reason)
            }
            SupervisorEvent::PowerSuspend => {
                if matches!(self.state, SupervisorState::Stopped) || self.suspended {
                    return SupervisorAction::None;
                }
                self.suspended = true;
                self.attempt = 0;
                self.backoff.reset();
                self.state = SupervisorState::Rebinding {
                    reason: "power_suspend".to_string(),
                    attempt: 0,
                };
                SupervisorAction::PauseForSuspend
            }
            SupervisorEvent::PowerResume => {
                if !self.suspended {
                    return SupervisorAction::None;
                }
                self.suspended = false;
                self.attempt = 0;
                self.backoff.reset();
                self.state = SupervisorState::Rebinding {
                    reason: "power_resume".to_string(),
                    attempt: 0,
                };
                SupervisorAction::ResumeAfterSettle {
                    settle: POWER_RESUME_SETTLE,
                }
            }
            SupervisorEvent::DeviceUnplugged {
                endpoint_id,
                fallback_available,
            } => {
                if matches!(self.state, SupervisorState::Stopped) {
                    return SupervisorAction::None;
                }
                if fallback_available && !self.suspended {
                    self.begin_rebind(format!("device_unplugged:{endpoint_id}"))
                } else {
                    let code = "device_unplugged".to_string();
                    let remediation = format!(
                        "Reconnect audio device {endpoint_id} or select another output device."
                    );
                    self.suspended = false;
                    self.attempt = 0;
                    self.backoff.reset();
                    self.state = SupervisorState::Faulted {
                        code: code.clone(),
                        remediation: remediation.clone(),
                    };
                    SupervisorAction::EmitFault { code, remediation }
                }
            }
            SupervisorEvent::Fault { code, remediation } => {
                self.suspended = false;
                self.attempt = 0;
                self.backoff.reset();
                self.state = SupervisorState::Faulted {
                    code: code.clone(),
                    remediation: remediation.clone(),
                };
                SupervisorAction::EmitFault { code, remediation }
            }
        }
    }
}

pub fn run(backend: &mut impl AudioBackend) -> Result<(), BoxError> {
    run_with_clock(backend, Instant::now)
}

fn run_with_clock<B, F>(backend: &mut B, mut now: F) -> Result<(), BoxError>
where
    B: AudioBackend,
    F: FnMut() -> Instant,
{
    let mut backoff = Backoff::default();
    loop {
        let started = now();
        match backend.serve_once() {
            ServeOutcome::CleanStop => return Ok(()),
            ServeOutcome::Fatal(error) => return Err(error),
            ServeOutcome::Restartable(error) => {
                warning!("{} backend stopped: {error}", backend.name());
                if now().saturating_duration_since(started) >= RESET_AFTER {
                    backoff.reset();
                }
                let delay = backoff.next();
                warning!("restarting {} in {} ms", backend.name(), delay.as_millis());
                if backend.wait_for_retry(delay) {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    struct MockBackend {
        outcomes: VecDeque<ServeOutcome>,
        waits: Vec<Duration>,
        stop_on_wait: bool,
        calls: usize,
        clock: Rc<Cell<Duration>>,
        serve_advance: VecDeque<Duration>,
    }

    impl MockBackend {
        fn new(outcomes: Vec<ServeOutcome>, stop_on_wait: bool) -> Self {
            Self {
                outcomes: outcomes.into(),
                waits: Vec::new(),
                stop_on_wait,
                calls: 0,
                clock: Rc::new(Cell::new(Duration::ZERO)),
                serve_advance: VecDeque::new(),
            }
        }

        fn with_serve_advance(mut self, advances: impl IntoIterator<Item = Duration>) -> Self {
            self.serve_advance = advances.into_iter().collect();
            self
        }
    }

    impl AudioBackend for MockBackend {
        fn name(&self) -> &'static str {
            "Mock"
        }

        fn serve_once(&mut self) -> ServeOutcome {
            self.calls += 1;
            if let Some(advance) = self.serve_advance.pop_front() {
                self.clock.set(self.clock.get() + advance);
            }
            self.outcomes.pop_front().unwrap_or(ServeOutcome::CleanStop)
        }

        fn wait_for_retry(&mut self, delay: Duration) -> bool {
            self.waits.push(delay);
            self.stop_on_wait
        }
    }

    #[test]
    fn clean_stop_exits_ok_without_retry() {
        let mut backend = MockBackend::new(vec![ServeOutcome::CleanStop], false);
        let result = run_with_clock(&mut backend, Instant::now);
        assert!(result.is_ok());
        assert_eq!(backend.calls, 1);
        assert!(backend.waits.is_empty());
    }

    #[test]
    fn fatal_outcome_exits_err_immediately_without_retry() {
        let mut backend = MockBackend::new(vec![ServeOutcome::Fatal("boom".into())], false);
        let result = run_with_clock(&mut backend, Instant::now);
        let error = match result {
            Err(error) => error,
            Ok(()) => panic!("fatal outcome must exit Err"),
        };
        assert!(error.to_string().contains("boom"));
        assert_eq!(backend.calls, 1);
        assert!(backend.waits.is_empty());
    }

    #[test]
    fn restartable_backs_off_and_resets_after_stable_serve() {
        let base = Instant::now();
        let mut backend = MockBackend::new(
            vec![
                ServeOutcome::Restartable("one".into()),
                ServeOutcome::Restartable("two".into()),
                ServeOutcome::Restartable("three".into()),
                ServeOutcome::CleanStop,
            ],
            false,
        )
        .with_serve_advance([
            Duration::ZERO,
            Duration::from_secs(1),
            Duration::from_secs(31),
            Duration::ZERO,
        ]);
        let clock = backend.clock.clone();
        let result = run_with_clock(&mut backend, move || base + clock.get());
        assert!(result.is_ok());
        assert_eq!(backend.calls, 4);
        assert_eq!(backend.waits.len(), 3);
        let first = backend.waits[0].as_millis() as u64;
        let second = backend.waits[1].as_millis() as u64;
        let third = backend.waits[2].as_millis() as u64;
        assert!((188..=250).contains(&first), "attempt 0: {first}");
        assert!((375..=500).contains(&second), "attempt 1: {second}");
        assert!(
            (188..=250).contains(&third),
            "stable serve must reset backoff: {third}"
        );
    }

    #[test]
    fn stop_signal_during_backoff_exits_ok_immediately() {
        let mut backend = MockBackend::new(
            vec![
                ServeOutcome::Restartable("down".into()),
                ServeOutcome::CleanStop,
            ],
            true,
        );
        let result = run_with_clock(&mut backend, Instant::now);
        assert!(result.is_ok());
        assert_eq!(backend.calls, 1);
        assert_eq!(backend.waits.len(), 1);
    }

    #[test]
    fn classify_serve_outcome_prefers_fatal_over_clean_stop() {
        let by_message = classify_serve_outcome(
            Some("bind failed".into()),
            Ok(()),
            true,
            Some("audio stopped".into()),
        );
        assert!(matches!(
            by_message,
            ServeOutcome::Fatal(error) if error.to_string().contains("bind failed")
        ));

        let by_engine = classify_serve_outcome(
            None,
            Err("engine error".into()),
            true,
            Some("audio stopped".into()),
        );
        assert!(matches!(
            by_engine,
            ServeOutcome::Fatal(error) if error.to_string().contains("engine error")
        ));
    }

    #[test]
    fn classify_serve_outcome_prefers_clean_stop_over_restartable() {
        let outcome = classify_serve_outcome(None, Ok(()), true, Some("server dropped".into()));
        assert!(matches!(outcome, ServeOutcome::CleanStop));
    }

    #[test]
    fn worker_thread_guard_shuts_down_and_preserves_queued_values() {
        use std::sync::mpsc::{channel, sync_channel};
        use std::thread;

        let (ready_tx, ready_rx) = sync_channel::<u8>(4);
        ready_tx.send(7).unwrap();
        let handle = thread::spawn(|| {});
        let (notify_tx, _notify_rx) = channel::<u8>();
        let mut guard = WorkerThreadGuard::new(notify_tx, ready_rx, handle, 0);
        assert_eq!(guard.try_recv().unwrap(), 7);
        assert!(guard.try_recv().is_err());
        guard.shutdown_and_join();
        assert!(guard.is_finished());

        let (notify_tx, notify_rx) = channel::<&'static str>();
        let (ready_tx, ready_rx) = sync_channel::<u8>(4);
        drop(ready_tx);
        let handle = thread::spawn(|| {});
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = WorkerThreadGuard::new(notify_tx, ready_rx, handle, "unwind");
            panic!("unwind guard");
        }));
        assert!(result.is_err());
        assert_eq!(notify_rx.recv().unwrap(), "unwind");
    }

    #[test]
    fn explicit_to_follow_route_commit_does_not_trigger_stale_reopen() {
        let mut state = SingleOwnerRouteState::new(false, Some("old-capture".into()));
        assert_eq!(state.on_devices_changed(Some("old-default".into())), None);
        let generation = state.begin_route();
        assert_eq!(
            state.classify_opened(generation),
            OpenDisposition::RouteCommand
        );
        state.commit_route(true, Some("new-default".into()));
        assert_eq!(state.maybe_begin_follow(false), None);
        assert_eq!(state.on_devices_changed(Some("new-default".into())), None);
        assert!(
            state
                .on_devices_changed(Some("newer-default".into()))
                .is_some()
        );
    }

    #[test]
    fn channel_drop_before_signal_observes_disconnected_without_race() {
        use std::sync::{
            Arc, Condvar, Mutex,
            mpsc::{SyncSender, sync_channel},
        };
        use std::thread;

        let (tx, rx) = sync_channel::<u32>(4);
        tx.send(1).unwrap();
        let notify = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_notify = notify.clone();
        let worker = thread::spawn(move || {
            let sender: Option<SyncSender<u32>> = Some(tx);
            drop(sender);
            let (lock, cvar) = &*worker_notify;
            let mut done = lock.lock().unwrap();
            *done = true;
            cvar.notify_one();
        });
        let (lock, cvar) = &*notify;
        let mut done = lock.lock().unwrap();
        while !*done {
            done = cvar.wait(done).unwrap();
        }
        drop(done);
        assert_eq!(rx.try_recv().unwrap(), 1);
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
        worker.join().unwrap();
    }

    #[test]
    fn single_owner_route_state_handles_startup_fail_supersede_and_set_active_failure() {
        let mut startup_failed = SingleOwnerRouteState::new(true, None);
        assert_eq!(startup_failed.on_devices_changed(Some("dev1".into())), None);
        assert_eq!(startup_failed.maybe_begin_follow(true), None);

        let mut superseded = SingleOwnerRouteState::new(true, Some("dev1".into()));
        let follow_gen = superseded.maybe_begin_follow(true).expect("follow reopen");
        assert_eq!(
            superseded.classify_opened(follow_gen),
            OpenDisposition::FollowReopen
        );
        let route_gen = superseded.begin_route();
        assert_eq!(
            superseded.classify_opened(follow_gen),
            OpenDisposition::Stale
        );
        assert_eq!(
            superseded.classify_opened(route_gen),
            OpenDisposition::RouteCommand
        );
        superseded.abort_route();
        assert_eq!(
            superseded.classify_opened(route_gen),
            OpenDisposition::Stale
        );

        let mut committed = SingleOwnerRouteState::new(false, None);
        let route_gen = committed.begin_route();
        committed.commit_route(true, Some("dev2".into()));
        assert_eq!(committed.classify_opened(route_gen), OpenDisposition::Stale);
        committed.clear_active_capture();
        let recovered = committed
            .on_devices_changed(Some("dev1".into()))
            .expect("recover after clear");
        assert_eq!(
            committed.classify_opened(recovered),
            OpenDisposition::FollowReopen
        );
        committed.finish_follow(Some("dev1".into()));
        assert_eq!(committed.on_devices_changed(Some("dev1".into())), None);

        let mut active_failed = SingleOwnerRouteState::new(true, Some("dev1".into()));
        let generation = active_failed.maybe_begin_follow(true).unwrap();
        assert_eq!(
            active_failed.classify_opened(generation),
            OpenDisposition::FollowReopen
        );
        active_failed.finish_follow(None);
        assert!(
            active_failed
                .on_devices_changed(Some("dev1".into()))
                .is_some()
        );
    }

    #[test]
    fn audio_supervisor_start_running_generation_monotonicity_and_stop() {
        let mut sup = AudioSupervisor::new();
        assert_eq!(sup.state(), &SupervisorState::Stopped);
        assert_eq!(sup.state_label(), "stopped");
        assert_eq!(sup.generation(), 0);
        assert_eq!(
            sup.transition(SupervisorEvent::Stop),
            SupervisorAction::None
        );

        assert_eq!(
            sup.transition(SupervisorEvent::Running {
                endpoint_id: Some("ignored".into())
            }),
            SupervisorAction::None
        );
        assert_eq!(sup.generation(), 0);

        assert_eq!(
            sup.transition(SupervisorEvent::Start),
            SupervisorAction::StartBackend
        );
        assert_eq!(sup.state(), &SupervisorState::Starting);
        assert_eq!(sup.state_label(), "starting");
        assert_eq!(
            sup.transition(SupervisorEvent::Start),
            SupervisorAction::None
        );

        assert_eq!(
            sup.transition(SupervisorEvent::Running {
                endpoint_id: Some("dev-a".into())
            }),
            SupervisorAction::None
        );
        assert_eq!(sup.state_label(), "running");
        assert_eq!(sup.generation(), 1);
        assert_eq!(
            sup.state(),
            &SupervisorState::Running {
                endpoint_id: Some("dev-a".into()),
                generation: 1,
            }
        );

        // Same default device is a no-op.
        assert_eq!(
            sup.transition(SupervisorEvent::DefaultDeviceChanged {
                endpoint_id: Some("dev-a".into())
            }),
            SupervisorAction::None
        );

        // Changing default device triggers rebind and increments generation on re-running.
        let action = sup.transition(SupervisorEvent::DefaultDeviceChanged {
            endpoint_id: Some("dev-b".into()),
        });
        assert!(
            matches!(action, SupervisorAction::RebindAfter { attempt: 1, delay } if delay <= Duration::from_secs(5))
        );
        assert_eq!(sup.state_label(), "rebinding");

        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("dev-b".into()),
        });
        assert_eq!(sup.generation(), 2);

        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("dev-c".into()),
        });
        assert_eq!(sup.generation(), 3);

        assert_eq!(
            sup.transition(SupervisorEvent::Stop),
            SupervisorAction::Shutdown
        );
        assert_eq!(sup.state(), &SupervisorState::Stopped);
        assert_eq!(sup.generation(), 3);
    }

    #[test]
    fn audio_supervisor_rebind_backoff_caps_at_five_seconds() {
        let mut sup = AudioSupervisor::new();
        sup.transition(SupervisorEvent::Start);
        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("sink".into()),
        });

        let mut last_delay = Duration::ZERO;
        for expected_attempt in 1..=10u32 {
            match sup.transition(SupervisorEvent::AudioServerRestart {
                reason: "pipewire_restart".into(),
            }) {
                SupervisorAction::RebindAfter { delay, attempt } => {
                    assert_eq!(attempt, expected_attempt);
                    assert!(
                        delay <= Duration::from_secs(5),
                        "attempt {attempt} exceeded 5s cap: {delay:?}"
                    );
                    if expected_attempt >= 6 {
                        assert!(
                            delay >= Duration::from_millis(3_750),
                            "attempt {attempt} below capped jitter floor: {delay:?}"
                        );
                    }
                    last_delay = delay;
                }
                other => panic!("expected RebindAfter, got {other:?}"),
            }
        }
        assert!(last_delay <= Duration::from_secs(5));

        // Reaching Running resets attempt counter back to 0.
        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("sink".into()),
        });
        match sup.transition(SupervisorEvent::AudioServerRestart {
            reason: "pipewire_restart".into(),
        }) {
            SupervisorAction::RebindAfter { delay, attempt } => {
                assert_eq!(attempt, 1);
                assert!(delay <= Duration::from_millis(250));
            }
            other => panic!("expected RebindAfter after reset, got {other:?}"),
        }
    }

    #[test]
    fn audio_supervisor_power_suspend_and_resume_settle() {
        let mut sup = AudioSupervisor::new();
        assert_eq!(
            sup.transition(SupervisorEvent::PowerSuspend),
            SupervisorAction::None
        );
        assert_eq!(
            sup.transition(SupervisorEvent::PowerResume),
            SupervisorAction::None
        );

        sup.transition(SupervisorEvent::Start);
        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("headset".into()),
        });

        assert_eq!(
            sup.transition(SupervisorEvent::PowerSuspend),
            SupervisorAction::PauseForSuspend
        );
        assert_eq!(
            sup.transition(SupervisorEvent::PowerSuspend),
            SupervisorAction::None
        );
        // Running/rebind events while suspended are suppressed.
        assert_eq!(
            sup.transition(SupervisorEvent::Running {
                endpoint_id: Some("headset".into())
            }),
            SupervisorAction::None
        );
        assert_eq!(sup.generation(), 1);
        assert_eq!(
            sup.transition(SupervisorEvent::AudioServerRestart {
                reason: "restart".into()
            }),
            SupervisorAction::None
        );

        assert_eq!(
            sup.transition(SupervisorEvent::PowerResume),
            SupervisorAction::ResumeAfterSettle {
                settle: Duration::from_millis(1_500)
            }
        );
        assert_eq!(
            sup.transition(SupervisorEvent::PowerResume),
            SupervisorAction::None
        );
        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("headset".into()),
        });
        assert_eq!(sup.generation(), 2);
        assert_eq!(sup.state_label(), "running");
    }

    #[test]
    fn audio_supervisor_device_unplug_fallback_vs_fault_and_recovery() {
        let mut sup = AudioSupervisor::new();
        sup.transition(SupervisorEvent::Start);
        sup.transition(SupervisorEvent::Running {
            endpoint_id: Some("usb-dac".into()),
        });

        // Fallback available -> rebind.
        let fallback_action = sup.transition(SupervisorEvent::DeviceUnplugged {
            endpoint_id: "usb-dac".into(),
            fallback_available: true,
        });
        assert!(matches!(
            fallback_action,
            SupervisorAction::RebindAfter { attempt: 1, .. }
        ));
        assert_eq!(sup.state_label(), "rebinding");

        // No fallback -> Faulted.
        let fault_action = sup.transition(SupervisorEvent::DeviceUnplugged {
            endpoint_id: "usb-dac".into(),
            fallback_available: false,
        });
        assert!(matches!(
            fault_action,
            SupervisorAction::EmitFault { ref code, ref remediation }
                if code == "device_unplugged" && remediation.contains("usb-dac")
        ));
        assert_eq!(sup.state_label(), "faulted");

        // Explicit fault event overrides state cleanly.
        assert_eq!(
            sup.transition(SupervisorEvent::Fault {
                code: "server_gone".into(),
                remediation: "Restart PipeWire".into(),
            }),
            SupervisorAction::EmitFault {
                code: "server_gone".into(),
                remediation: "Restart PipeWire".into(),
            }
        );
        assert_eq!(
            sup.state(),
            &SupervisorState::Faulted {
                code: "server_gone".into(),
                remediation: "Restart PipeWire".into(),
            }
        );

        // Start recovers from Faulted.
        assert_eq!(
            sup.transition(SupervisorEvent::Start),
            SupervisorAction::StartBackend
        );
        assert_eq!(sup.state_label(), "starting");
    }
}
