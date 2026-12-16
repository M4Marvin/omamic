use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
use crate::audio::backoff::Backoff;
use crate::audio::backoff::RESET_AFTER;
#[cfg(target_os = "linux")]
use crate::audio::mic::Backoff;
use crate::log::warning;

pub type BoxError = Box<dyn std::error::Error>;

/// Authoritative exit classification returned by one backend serve cycle.
/// Makes fatal-vs-clean-vs-restartable behavior uniform across PipeWire, Pulse, and WASAPI.
pub enum ServeOutcome {
    /// Clean user/OS stop signal (SIGINT/SIGTERM/tray quit). Supervisor exits `Ok(())`.
    CleanStop,
    /// Unrecoverable engine/daemon error (e.g. QUIC bind conflict, lost rig).
    /// Supervisor exits `Err(err)` immediately with zero retries.
    Fatal(BoxError),
    /// Recoverable audio server/device disconnect or crash.
    /// Supervisor backs off and calls `serve_once()` again unless interrupted by stop.
    Restartable(BoxError),
}

pub trait AudioBackend {
    /// Human-readable backend name for logs ("PipeWire", "PulseAudio", "WASAPI").
    fn name(&self) -> &'static str;

    /// Run one full serve cycle (connect audio server, open streams, start engine, run loop, teardown).
    fn serve_once(&mut self) -> ServeOutcome;

    /// Wait up to `delay` before the next reconnect attempt.
    /// MUST wake early and return `true` if a clean stop signal arrives during the wait;
    /// returns `false` when `delay` elapsed normally and retry should proceed.
    fn wait_for_retry(&mut self, delay: Duration) -> bool;
}

/// Single source of truth for classifying one backend serve cycle across PipeWire, Pulse, and WASAPI.
/// Precedence is strictly: Fatal > CleanStop > Restartable.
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
        // CRITICAL: drop the bounded receiver FIRST so any worker blocked on
        // sync_channel::send unblocks immediately with SendError instead of
        // deadlocking join().
        drop(self.ready_rx.take());
        if let Some(msg) = self.close_msg.take() {
            let _ = self.notify.send(msg);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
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
    /// Matches the active `Route` command; commit if reply is still open.
    RouteCommand,
    /// Matches the active follow-mode reopen; install if follow route is active.
    FollowReopen,
    /// Superseded generation; discard the opened capture immediately.
    Stale,
}

/// Pure single-owner state machine for the WASAPI audio loop.
/// `serve_devices` is 100% stateless and never stores `route`, `capture_id`, or `gen`.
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

    /// Begin a user `CaptureOperation::Route`. Supersedes any in-flight route or follow reopen.
    pub(crate) fn begin_route(&mut self) -> u64 {
        let generation = self.alloc_gen();
        self.pending_route_gen = Some(generation);
        self.pending_follow_gen = None;
        generation
    }

    /// Classify a `Ready::CaptureOpened { gen, .. }` arriving from stateless `serve_devices`.
    pub(crate) fn classify_opened(&self, generation: u64) -> OpenDisposition {
        if self.pending_route_gen == Some(generation) {
            OpenDisposition::RouteCommand
        } else if self.pending_follow_gen == Some(generation) {
            OpenDisposition::FollowReopen
        } else {
            OpenDisposition::Stale
        }
    }

    /// Commit a `RouteCommand` after `reply.send(Some(capture_route))` succeeded.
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

    /// Clear `pending_route_gen` when a `RouteCommand` failed, was cancelled, or reply closed.
    pub(crate) fn abort_route(&mut self) {
        self.pending_route_gen = None;
    }

    /// Commit a `FollowReopen` result (pass `None` if open or `set_active(true)` failed).
    pub(crate) fn finish_follow(&mut self, capture_id: Option<String>) {
        self.pending_follow_gen = None;
        self.capture_id = capture_id;
    }

    /// Record that the active capture stream faulted/stopped in follow mode.
    pub(crate) fn clear_active_capture(&mut self) {
        self.capture_id = None;
    }

    /// Observe OS default-render device change from stateless `serve_devices`.
    /// Returns `Some(gen)` iff the audio loop should request a follow-mode open now.
    pub(crate) fn on_devices_changed(&mut self, default_render_id: Option<String>) -> Option<u64> {
        self.latest_default_id = default_render_id;
        self.maybe_begin_follow(false)
    }

    /// Trigger follow-mode reopen after a drain error or after a route completes if default moved.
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
    fn worker_thread_guard_unblocks_full_sync_channel_on_shutdown_and_drop() {
        use std::sync::{
            Arc, Barrier,
            mpsc::{channel, sync_channel},
        };
        use std::thread;

        let (ready_tx, ready_rx) = sync_channel::<u8>(4);
        for value in 0..4 {
            ready_tx.send(value).unwrap();
        }
        let barrier = Arc::new(Barrier::new(2));
        let worker_barrier = barrier.clone();
        let handle = thread::spawn(move || {
            worker_barrier.wait();
            let _ = ready_tx.send(4);
        });
        barrier.wait();
        let (notify_tx, notify_rx) = channel::<&'static str>();
        let mut guard = WorkerThreadGuard::new(notify_tx, ready_rx, handle, "close");
        assert!(!guard.is_finished());
        guard.shutdown_and_join();
        assert!(guard.is_finished());
        assert_eq!(notify_rx.recv().unwrap(), "close");
        assert!(guard.try_recv().is_err());

        let (ready_tx, ready_rx) = sync_channel::<u8>(4);
        ready_tx.send(7).unwrap();
        let handle = thread::spawn(|| {});
        let (notify_tx, _notify_rx) = channel::<u8>();
        let guard = WorkerThreadGuard::new(notify_tx, ready_rx, handle, 0);
        assert_eq!(guard.try_recv().unwrap(), 7);
        assert!(guard.try_recv().is_err());

        let (ready_tx, ready_rx) = sync_channel::<u8>(4);
        for value in 0..4 {
            ready_tx.send(value).unwrap();
        }
        let barrier = Arc::new(Barrier::new(2));
        let worker_barrier = barrier.clone();
        let handle = thread::spawn(move || {
            worker_barrier.wait();
            let _ = ready_tx.send(4);
        });
        barrier.wait();
        let (notify_tx, notify_rx) = channel::<&'static str>();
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
}
