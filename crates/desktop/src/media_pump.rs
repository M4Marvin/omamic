//! Pure media pump: one task per leased session owns only the media
//! datagrams and the audio rings — phone mic audio into the virtual
//! microphone ring, desktop capture audio out to the phone. It never
//! reads or writes control frames, never owns session revisions or
//! epochs beyond the stream configs it was told to start, and never
//! touches persisted settings. Control-plane decisions stay in
//! DesktopCore; the pump reports typed faults back as
//! CoordinatorInput::PumpFault and nothing else.
use crate::audio::voice::Worker;
use crate::coordinator::CoordinatorInput;
use crate::log::warning;
use crate::server::{CaptureRoute, Demand};
use crate::ui_state::UiState;
use omamic_core::media::codec::Encoder;
use omamic_core::media::receiver::{CHUNK, Receiver};
use omamic_core::pcm::{self, PcmProducer};
use omamic_core::protocol::{Config, FRAME, MAX_DATAGRAM, Stream, VoiceSettings};
use omamic_core::transport::MediaSender;
use omamic_core::wake::{Wake, WakeListener};
use omamic_state::types::{Code, Epoch, OpId, VoiceRuntime as StateVoiceRuntime};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// Drops a heavy stream resource off the async runtime without joining it.
fn drop_off_thread<T: Send + 'static>(value: T) {
    drop(tokio::task::spawn_blocking(move || drop(value)));
}

/// Detach-drops a voice worker off the async runtime: dropping it inline
/// would join its thread on a tokio worker.
fn retire_worker_blocking(worker: Option<Worker>) {
    if let Some(worker) = worker {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn_blocking(move || drop(worker));
            }
            Err(_) => drop(worker),
        }
    }
}

fn retire_worker(worker: Worker) {
    retire_worker_blocking(Some(worker));
}

/// Pushes one decoded mic slice to the virtual microphone ring, zeroing
/// both the samples and the displayed level while muted.
fn push_mic_samples(ui: &UiState, mic: &mut PcmProducer, slice: &mut [f32]) -> usize {
    if ui.is_muted() {
        slice.fill(0.0);
        ui.set_mic_level(0.0);
    } else {
        let peak = slice.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        ui.set_mic_level(peak);
    }
    mic.push(slice)
}

/// Move-owned audio hardware for one leased session: the virtual mic
/// ring producer, demand consumer, wake handle, reset flag, and capture
/// route move by value into the pump and back out on shutdown, so two
/// sessions can never hold the rig at once by construction.
/// Pump-side failures reported to the coordinator instead of wedging
/// silently: the loop stops (Drop returns the rig) or the affected
/// stream is torn down by DesktopCore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PumpFault {
    WakeListener,
    CaptureFault,
}

pub struct SessionAudioRig {
    pub mic: PcmProducer,
    pub demand: rtrb::Consumer<Demand>,
    pub wake: Wake,
    pub reset: Arc<AtomicBool>,
    pub capture: Option<CaptureRoute>,
}

pub struct VoiceWarmSnapshot {
    pub history: std::collections::VecDeque<[f32; FRAME]>,
    pub level: Option<(f32, f32)>,
}

fn state_voice_runtime(runtime: omamic_core::protocol::VoiceRuntime) -> StateVoiceRuntime {
    match runtime {
        omamic_core::protocol::VoiceRuntime::Off => StateVoiceRuntime::Off,
        omamic_core::protocol::VoiceRuntime::Active => StateVoiceRuntime::Active,
        omamic_core::protocol::VoiceRuntime::Bypassed => StateVoiceRuntime::Bypassed,
        omamic_core::protocol::VoiceRuntime::Recovering => StateVoiceRuntime::Recovering,
    }
}

pub enum MediaPumpCmd {
    StartMic {
        r#gen: u64,
        epoch: Epoch,
        worker_op: OpId,
        worker: Box<Worker>,
        reply: oneshot::Sender<Result<(), Code>>,
    },
    StopMic {
        r#gen: u64,
    },
    StartPlayback {
        r#gen: u64,
        epoch: Epoch,
        reply: oneshot::Sender<Result<(), Code>>,
    },
    StopPlayback {
        r#gen: u64,
    },
    InstallVoiceWorker {
        op: OpId,
        worker: Option<Box<Worker>>,
    },
    ConfigureVoiceWorker {
        op: OpId,
        voice: VoiceSettings,
    },
    RetireVoiceWorker {
        op: OpId,
    },
    SnapshotVoiceWarmState {
        reply: oneshot::Sender<Option<VoiceWarmSnapshot>>,
    },
    SetCaptureRoute(Option<CaptureRoute>),
    Shutdown {
        ack: oneshot::Sender<SessionAudioRig>,
    },
}

pub struct MediaPumpArgs {
    pub conn: quinn::Connection,
    /// The lease session this pump belongs to; every fault carries it.
    pub session_op: OpId,
    /// The session audio hardware, moved in by value.
    pub rig: SessionAudioRig,
    /// If the pump task aborts or panics before Shutdown, the Drop guard
    /// returns the rig here instead of through the shutdown ack.
    pub rig_return: mpsc::UnboundedSender<SessionAudioRig>,
    pub ui: Arc<UiState>,
    /// Receives capture-fault notifications for DesktopCore.
    pub events: mpsc::UnboundedSender<CoordinatorInput>,
}

pub struct MediaPumpHandle {
    tx: mpsc::UnboundedSender<MediaPumpCmd>,
    task: Option<JoinHandle<()>>,
}

impl MediaPumpHandle {
    pub fn spawn(args: MediaPumpArgs) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        // Construct synchronously so the rig-return Drop guard already
        // owns the rig even if the task is aborted before its first poll.
        let mut pump = Pump::new(args, rx);
        let task = tokio::spawn(async move {
            pump.run().await;
        });
        Self {
            tx,
            task: Some(task),
        }
    }

    fn send(&self, cmd: MediaPumpCmd) -> bool {
        self.tx.send(cmd).is_ok()
    }

    pub(crate) fn command_sender(&self) -> mpsc::UnboundedSender<MediaPumpCmd> {
        self.tx.clone()
    }

    pub(crate) fn start_mic(
        tx: &mpsc::UnboundedSender<MediaPumpCmd>,
        r#gen: u64,
        epoch: Epoch,
        worker_op: OpId,
        worker: Box<Worker>,
        reply: oneshot::Sender<Result<(), Code>>,
    ) -> bool {
        match tx.send(MediaPumpCmd::StartMic {
            r#gen,
            epoch,
            worker_op,
            worker,
            reply,
        }) {
            Ok(()) => true,
            Err(error) => {
                if let MediaPumpCmd::StartMic { worker, .. } = error.0 {
                    retire_worker(*worker);
                }
                false
            }
        }
    }

    pub fn set_capture_route(&self, route: Option<CaptureRoute>) -> bool {
        self.send(MediaPumpCmd::SetCaptureRoute(route))
    }

    /// Stops all datagram I/O, flushes the reset flag, detaches the voice
    /// worker, and resolves only after the pump task has exited, so no
    /// hardware write can land after the caller releases the session.
    /// Aborts the pump task; the Drop guard returns the rig through the
    /// rig_return channel given at spawn.
    pub fn abort(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    /// A cloneable handle that can abort the pump task even after the handle
    /// itself has moved into a consume-on-shutdown future.
    pub fn abort_handle(&self) -> Option<tokio::task::AbortHandle> {
        self.task.as_ref().map(|task| task.abort_handle())
    }

    pub async fn shutdown(mut self) -> Option<SessionAudioRig> {
        let (ack, rx) = oneshot::channel();
        let rig = if self.send(MediaPumpCmd::Shutdown { ack }) {
            rx.await.ok()
        } else {
            None
        };
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        rig
    }
}

#[cfg(test)]
impl MediaPumpHandle {
    pub(crate) fn test_channel() -> (Self, mpsc::UnboundedReceiver<MediaPumpCmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx, task: None }, rx)
    }
}

/// Decoded microphone audio not yet written to the ring:
/// samples[offset..len].
struct MicBlock {
    samples: [f32; FRAME],
    offset: usize,
    len: usize,
}

impl Default for MicBlock {
    fn default() -> Self {
        Self {
            samples: [0.0; FRAME],
            offset: 0,
            len: 0,
        }
    }
}

impl MicBlock {
    fn clear(&mut self) {
        self.offset = 0;
        self.len = 0;
    }
}

struct Pump {
    conn: quinn::Connection,
    // Rig parts live in Options only so Shutdown/Drop can move them out
    // by value exactly once; while the pump runs they are always Some.
    mic: Option<PcmProducer>,
    demand: Option<rtrb::Consumer<Demand>>,
    wake: Option<Wake>,
    session_op: OpId,
    reset: Arc<AtomicBool>,
    rig_return: Option<mpsc::UnboundedSender<SessionAudioRig>>,
    ui: Arc<UiState>,
    events: mpsc::UnboundedSender<CoordinatorInput>,
    rx: mpsc::UnboundedReceiver<MediaPumpCmd>,
    receiver: Option<Receiver>,
    mic_gen: u64,
    voice: Option<Worker>,
    voice_op: Option<OpId>,
    last_voice_runtime: (Option<OpId>, StateVoiceRuntime),
    encoder: Option<Encoder>,
    playback_gen: u64,
    capture: Option<CaptureRoute>,
    sender: MediaSender,
    packet: [u8; MAX_DATAGRAM],
    mic_block: MicBlock,
    captured: [f32; FRAME * 2],
    captured_frames: usize,
    last_muted: bool,
    origin: Instant,
    last_demand_at: Option<Instant>,
    last_render_log: Option<Instant>,
    /// Drop guard arm: while true, dropping the pump (task abort or a
    /// closed command channel) flushes reset and detaches the worker.
    /// The Shutdown command disarms it after doing the same work itself
    /// and acknowledging, so the flush always precedes the ack.
    armed: bool,
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.rx.close();
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                MediaPumpCmd::StartMic { worker, .. } => retire_worker(*worker),
                MediaPumpCmd::InstallVoiceWorker {
                    worker: Some(worker),
                    ..
                } => retire_worker(*worker),
                _ => {}
            }
        }
        if self.armed {
            self.reset.store(true, Ordering::Release);
            retire_worker_blocking(self.voice.take());
            // Task aborted or panicked before Shutdown: hand the rig
            // back through the return channel so the caller reclaims
            // audio hardware ownership instead of leaking it.
            if let Some(rig) = self.take_rig()
                && let Some(tx) = self.rig_return.take()
            {
                let _ = tx.send(rig);
            }
            self.armed = false;
        }
    }
}

impl Pump {
    /// Moves the rig parts out by value. Parts are present for the
    /// pump's whole life; they are taken exactly once, by Shutdown or
    /// by the Drop guard, never both (Shutdown disarms the guard).
    fn take_rig(&mut self) -> Option<SessionAudioRig> {
        Some(SessionAudioRig {
            mic: self.mic.take()?,
            demand: self.demand.take()?,
            wake: self.wake.take()?,
            reset: self.reset.clone(),
            capture: self.capture.take(),
        })
    }

    fn new(args: MediaPumpArgs, rx: mpsc::UnboundedReceiver<MediaPumpCmd>) -> Self {
        let last_muted = args.ui.is_muted();
        let SessionAudioRig {
            mic,
            demand,
            wake,
            reset,
            capture,
        } = args.rig;
        Self {
            conn: args.conn,
            mic: Some(mic),
            demand: Some(demand),
            wake: Some(wake),
            session_op: args.session_op,
            reset,
            rig_return: Some(args.rig_return),
            ui: args.ui,
            events: args.events,
            rx,
            receiver: None,
            mic_gen: 0,
            voice: None,
            voice_op: None,
            last_voice_runtime: (None, StateVoiceRuntime::Off),
            encoder: None,
            playback_gen: 0,
            capture,
            sender: MediaSender::default(),
            packet: [0; MAX_DATAGRAM],
            mic_block: MicBlock::default(),
            captured: [0.0; FRAME * 2],
            captured_frames: 0,
            last_muted,
            origin: Instant::now(),
            last_demand_at: None,
            last_render_log: None,
            armed: true,
        }
    }

    fn fault(&self, fault: PumpFault) {
        let _ = self.events.send(CoordinatorInput::PumpFault {
            session_op: self.session_op,
            fault,
        });
    }

    fn sync_voice_runtime(&mut self) {
        let (worker_op, current) = match (self.receiver.is_some(), self.voice.as_ref()) {
            (true, Some(worker)) => (self.voice_op, state_voice_runtime(worker.runtime())),
            _ => (self.voice_op, StateVoiceRuntime::Off),
        };
        if current != self.last_voice_runtime.1
            || (current != StateVoiceRuntime::Off && worker_op != self.last_voice_runtime.0)
        {
            self.last_voice_runtime = (worker_op, current);
            let _ = self.events.send(CoordinatorInput::VoiceRuntimeChanged {
                session_op: self.session_op,
                worker_op,
                runtime: current,
            });
        }
    }

    fn receiver_lost(&mut self) {
        self.receiver = None;
        self.mic_block.clear();
        self.last_demand_at = None;
        self.sync_voice_runtime();
    }

    async fn run(&mut self) {
        let Some(wake) = self.wake.clone() else {
            self.fault(PumpFault::WakeListener);
            return;
        };
        let wake_listener = match WakeListener::try_new(wake) {
            Ok(listener) => listener,
            Err(error) => {
                warning!("media pump wake listener unavailable: {error}");
                self.fault(PumpFault::WakeListener);
                return;
            }
        };
        loop {
            tokio::select! {
                biased;
                cmd = self.rx.recv() => {
                    match cmd {
                        Some(MediaPumpCmd::Shutdown { ack }) => {
                            self.receiver = None;
                            self.encoder = None;
                            self.mic_block.clear();
                            self.captured_frames = 0;
                            retire_worker_blocking(self.voice.take());
                            self.voice_op = None;
                            self.reset.store(true, Ordering::Release);
                            // Move the rig out and disarm the Drop guard
                            // before acking: receiving it back proves no
                            // audio write can happen after the ack.
                            let rig = self.take_rig();
                            self.armed = false;
                            if let Some(rig) = rig
                                && let Err(rig) = ack.send(rig)
                                && let Some(tx) = self.rig_return.take()
                            {
                                // Ack receiver gone: forward the rig into
                                // the return channel instead of losing it.
                                let _ = tx.send(rig);
                            }
                            return;
                        }
                        Some(cmd) => self.command(cmd).await,
                        None => return,
                    }
                }
                datagram = self.conn.read_datagram(), if self.receiver.is_some() => {
                    match datagram {
                        Ok(packet) => self.datagram(&packet),
                        Err(error) => {
                            warning!("media datagram read failed: {error}");
                            self.receiver_lost();
                        }
                    }
                }
                ready = wake_listener.wait() => {
                    if ready.is_ok() {
                        self.audio_ready().await;
                    } else {
                        warning!("media pump wake listener failed; stopping pump loop");
                        self.fault(PumpFault::WakeListener);
                        break;
                    }
                }
                changed = omamic_core::optional(
                    self.capture.as_mut().map(|capture| capture.resolved.changed()),
                ), if self.encoder.is_some() => {
                    if changed.is_err() {
                        self.capture_faulted();
                    }
                }
            }
        }
    }

    async fn command(&mut self, cmd: MediaPumpCmd) {
        match cmd {
            MediaPumpCmd::StartMic {
                r#gen,
                epoch,
                worker_op,
                mut worker,
                reply,
            } => {
                if r#gen <= self.mic_gen || reply.is_closed() {
                    retire_worker(*worker);
                    let _ = reply.send(Err(Code::Busy));
                    return;
                }
                let config = Config {
                    stream: Stream::Mic,
                    epoch: epoch.get(),
                };
                match tokio::task::spawn_blocking(move || Receiver::try_new(config)).await {
                    Ok(Ok(new_rx)) => {
                        if reply.is_closed() {
                            drop_off_thread(new_rx);
                            retire_worker(*worker);
                            return;
                        }
                        if reply.send(Ok(())).is_err() {
                            drop_off_thread(new_rx);
                            retire_worker(*worker);
                            return;
                        }
                        // Atomic commit only after the caller accepted ownership.
                        self.mic_gen = r#gen;
                        self.mic_block.clear();
                        self.last_demand_at = None;
                        if let Some(old_voice) = self.voice.take() {
                            worker.transition_from(&old_voice);
                            retire_worker(old_voice);
                        }
                        self.voice = Some(*worker);
                        self.voice_op = Some(worker_op);
                        if let Some(old_rx) = self.receiver.replace(new_rx) {
                            drop_off_thread(old_rx);
                        }
                        self.reset.store(true, Ordering::Release);
                        self.sync_voice_runtime();
                    }
                    Ok(Err(error)) => {
                        warning!("microphone receiver setup failed: {error}");
                        retire_worker(*worker);
                        let _ = reply.send(Err(Code::Busy));
                    }
                    Err(error) => {
                        warning!("microphone receiver task failed: {error}");
                        retire_worker(*worker);
                        let _ = reply.send(Err(Code::Busy));
                    }
                }
            }
            MediaPumpCmd::StopMic { r#gen } => {
                if r#gen <= self.mic_gen {
                    return;
                }
                self.mic_gen = r#gen;
                if let Some(old) = self.receiver.take() {
                    drop_off_thread(old);
                }
                self.mic_block.clear();
                self.last_demand_at = None;
                self.reset.store(true, Ordering::Release);
                self.sync_voice_runtime();
            }
            MediaPumpCmd::StartPlayback {
                r#gen,
                epoch,
                reply,
            } => {
                if r#gen <= self.playback_gen {
                    let _ = reply.send(Err(Code::Busy));
                    return;
                }
                if reply.is_closed() {
                    return;
                }
                if self.capture.is_none() {
                    warning!("playback start requested without a capture route");
                    let _ = reply.send(Err(Code::RouteConflict));
                    return;
                }
                let config = Config {
                    stream: Stream::Playback,
                    epoch: epoch.get(),
                };
                // Opus allocates native encoder state off the async runtime.
                match tokio::task::spawn_blocking(move || Encoder::try_new(config)).await {
                    Ok(Ok(new_enc)) => {
                        if reply.is_closed() || self.capture.is_none() {
                            drop_off_thread(new_enc);
                            return;
                        }
                        if reply.send(Ok(())).is_err() {
                            drop_off_thread(new_enc);
                            return;
                        }
                        self.playback_gen = r#gen;
                        self.captured_frames = 0;
                        if let Some(old) = self.encoder.replace(new_enc) {
                            drop_off_thread(old);
                        }
                        if let Some(wake) = &self.wake {
                            // Drain queued capture samples immediately
                            // instead of waiting for the next callback.
                            wake.signal();
                        }
                    }
                    Ok(Err(error)) => {
                        warning!("playback encoder setup failed: {error}");
                        let _ = reply.send(Err(Code::Busy));
                    }
                    Err(error) => {
                        warning!("playback encoder task failed: {error}");
                        let _ = reply.send(Err(Code::Busy));
                    }
                }
            }
            MediaPumpCmd::StopPlayback { r#gen } => {
                if r#gen <= self.playback_gen {
                    return;
                }
                self.playback_gen = r#gen;
                if let Some(old) = self.encoder.take() {
                    drop_off_thread(old);
                }
                self.captured_frames = 0;
            }
            MediaPumpCmd::InstallVoiceWorker { op, worker } => {
                if let Some(current) = self.voice_op
                    && op.0 < current.0
                {
                    // Stale install superseded by the active worker:
                    // retire the incoming one off-thread, keep current.
                    retire_worker_blocking(worker.map(|boxed| *boxed));
                } else {
                    let incoming = worker.map(|boxed| *boxed);
                    match (self.voice.take(), incoming) {
                        (Some(old), Some(mut next)) => {
                            next.transition_from(&old);
                            retire_worker_blocking(Some(old));
                            self.voice = Some(next);
                            self.voice_op = Some(op);
                        }
                        (old, new) => {
                            retire_worker_blocking(old);
                            self.voice_op = new.is_some().then_some(op);
                            self.voice = new;
                        }
                    }
                }
                self.sync_voice_runtime();
            }
            MediaPumpCmd::ConfigureVoiceWorker { op, voice } => {
                if self.voice_op == Some(op)
                    && let Some(worker) = self.voice.as_mut()
                    && let Err(error) = worker.configure(voice)
                {
                    warning!("live voice configure failed: {error}");
                }
                self.sync_voice_runtime();
            }
            MediaPumpCmd::RetireVoiceWorker { op } => {
                // Op-aware: a stale retire must never touch a newer
                // session's worker.
                if self.voice_op == Some(op) {
                    self.voice_op = None;
                    retire_worker_blocking(self.voice.take());
                }
                self.sync_voice_runtime();
            }
            MediaPumpCmd::SnapshotVoiceWarmState { reply } => {
                let snapshot = self.voice.as_ref().map(|worker| {
                    let (history, level) = worker.warm_snapshot();
                    VoiceWarmSnapshot { history, level }
                });
                let _ = reply.send(snapshot);
            }
            MediaPumpCmd::SetCaptureRoute(route) => {
                self.capture = route;
                self.captured_frames = 0;
            }
            MediaPumpCmd::Shutdown { .. } => unreachable!("handled in run"),
        }
    }

    /// A faulted capture source or a closed resolved watch ends the route;
    /// DesktopCore decides what happens to the streams from StreamFaulted.
    fn capture_faulted(&mut self) {
        warning!("capture route faulted; notifying the coordinator");
        self.capture = None;
        self.captured_frames = 0;
        self.encoder = None;
        self.fault(PumpFault::CaptureFault);
    }

    fn datagram(&mut self, packet: &[u8]) {
        let Some(receiver) = &mut self.receiver else {
            return;
        };
        // Nobody has demanded microphone audio recently (the render
        // callback is paused): pushing would overflow the receiver ring
        // and reset it repeatedly, so drop until demand resumes.
        if self
            .last_demand_at
            .is_none_or(|at| at.elapsed() > Duration::from_millis(150))
        {
            return;
        }
        let generation = receiver.generation();
        if let Err(error) = receiver.push(packet, self.origin.elapsed().as_secs_f64()) {
            warning!("playback receiver push failed: {error}");
        }
        if receiver.generation() != generation {
            self.mic_block.clear();
            self.reset.store(true, Ordering::Release);
            if let Some(voice) = &mut self.voice
                && let Err(error) = voice.reset()
            {
                warning!("voice reset after receiver reset failed: {error}");
            }
            self.sync_voice_runtime();
        }
    }

    async fn audio_ready(&mut self) {
        self.fill_demand().await;
        self.send_capture().await;
    }

    async fn fill_demand(&mut self) {
        while let Ok(demand) = self
            .demand
            .as_mut()
            .expect("rig demand present while pump runs")
            .pop()
        {
            if demand.frames > 0 {
                self.last_demand_at = Some(Instant::now());
            }
            let stale = demand.at.elapsed() > Duration::from_millis(40);
            if stale || demand.reset {
                if let Some(receiver) = &mut self.receiver {
                    receiver.clear();
                }
                self.mic_block.clear();
                if let Some(voice) = &mut self.voice
                    && let Err(error) = voice.reset()
                {
                    warning!("voice reset on stale demand failed: {error}");
                }
                self.sync_voice_runtime();
            }
            if stale {
                self.reset.store(true, Ordering::Release);
                continue;
            }
            let now = demand.at.saturating_duration_since(self.origin);
            // No outer timeout here: Worker::process is the sole owner
            // of DSP deadlines (20 ms normal / 60 ms first-frame grace).
            self.fill_mic(demand.frames, now.as_secs_f64()).await;
        }
    }

    async fn fill_mic(&mut self, frames: usize, now: f64) {
        // Inline DSP needs no receiver lookahead; the background worker
        // consumes whole frames and keeps the deeper queue.
        let lookahead = if self.voice.as_ref().is_some_and(Worker::is_background) {
            FRAME
        } else {
            CHUNK
        };
        let ui = self.ui.clone();
        match &mut self.receiver {
            Some(receiver) => receiver.set_render_quantum(frames.max(lookahead)),
            None => return,
        }
        let mut remaining = frames.min(pcm::CAPACITY);
        let mut pushed_any = false;
        while remaining > 0 {
            if self.mic_block.offset == self.mic_block.len {
                let Some(receiver) = &mut self.receiver else {
                    return;
                };
                let generation = receiver.generation();
                let decode = if self.voice.is_some() {
                    FRAME
                } else {
                    lookahead
                };
                for chunk in self.mic_block.samples[..decode].as_chunks_mut::<CHUNK>().0 {
                    if let Err(error) = receiver.render(now, chunk) {
                        chunk.fill(0.0);
                        receiver.clear();
                        let at = Instant::now();
                        let due = self
                            .last_render_log
                            .is_none_or(|last| at.duration_since(last) >= Duration::from_secs(5));
                        if due {
                            self.last_render_log = Some(at);
                            warning!("receiver render failed; substituting silence ({error})");
                        }
                    }
                }
                if receiver.generation() != generation {
                    if let Some(voice) = &mut self.voice
                        && let Err(error) = voice.reset()
                    {
                        warning!("voice reset after receiver generation change failed: {error}");
                    }
                    self.mic_block.clear();
                    // Flush pre-change samples from the virtual mic ring:
                    // the reset flag makes the mic consumer clear its ring.
                    self.reset.store(true, Ordering::Release);
                    self.sync_voice_runtime();
                    // Never push the pre-reset block: loop back and
                    // re-render fresh post-reset audio instead.
                    continue;
                }
                let processed = match &mut self.voice {
                    Some(voice) => voice.process(&mut self.mic_block.samples).await,
                    None => Ok(()),
                };
                self.sync_voice_runtime();
                if let Err(error) = processed {
                    warning!("voice processing failed; dropping mic audio ({error})");
                    self.mic_block.clear();
                    return;
                }
                self.mic_block.offset = 0;
                self.mic_block.len = decode;
            }
            let muted = ui.is_muted();
            if muted && !self.last_muted {
                // Flush pre-mute samples so none reach the ring unmuted.
                self.reset.store(true, Ordering::Release);
            }
            self.last_muted = muted;
            let take = remaining
                .min(self.mic_block.len - self.mic_block.offset)
                .min(
                    self.mic
                        .as_ref()
                        .expect("rig mic present while pump runs")
                        .free_samples(),
                );
            if take == 0 {
                break;
            }
            let offset = self.mic_block.offset;
            let slice = &mut self.mic_block.samples[offset..offset + take];
            if push_mic_samples(
                &ui,
                self.mic.as_mut().expect("rig mic present while pump runs"),
                slice,
            ) > 0
            {
                pushed_any = true;
            }
            self.mic_block.offset += take;
            remaining -= take;
        }
        if pushed_any && let Some(wake) = &self.wake {
            wake.signal();
        }
    }

    async fn send_capture(&mut self) {
        if self
            .capture
            .as_ref()
            .is_some_and(|capture| capture.fault.swap(false, Ordering::AcqRel))
        {
            self.capture_faulted();
            return;
        }
        let mut popped = 0usize;
        while let Some(frame) = self
            .capture
            .as_mut()
            .and_then(|capture| capture.samples.pop().ok())
        {
            if frame.gap.swap(false, Ordering::AcqRel) {
                self.captured_frames = 0;
            }
            if popped == 0 && frame.at.elapsed() > Duration::from_millis(40) {
                if let Some(capture) = &mut self.capture {
                    while capture.samples.pop().is_ok() {}
                }
                self.captured_frames = 0;
                break;
            }
            popped += 1;
            let Some(encoder) = &mut self.encoder else {
                continue;
            };
            let at = self.captured_frames * 2;
            self.captured[at..at + 2].copy_from_slice(&frame.samples);
            self.captured_frames += 1;
            if self.captured_frames < FRAME {
                continue;
            }
            self.captured_frames = 0;
            let limit = self.conn.max_datagram_size().unwrap_or(0);
            if !encoder.fits(limit) {
                self.sender.note_oversized();
                if let Err(error) = encoder.adapt(false, Instant::now()) {
                    warning!("encoder adapt failed: {error}");
                }
                continue;
            }
            let size = match encoder.encode(&self.captured, &mut self.packet, limit) {
                Ok(size) => size,
                Err("codec frame/limit") => {
                    self.sender.note_oversized();
                    if let Err(error) = encoder.adapt(false, Instant::now()) {
                        warning!("encoder adapt failed: {error}");
                    }
                    continue;
                }
                Err(error) => {
                    warning!("playback encode failed: {error}");
                    continue;
                }
            };
            match self.sender.send(&self.conn, &self.packet[..size]).await {
                Ok(sent) => {
                    if let Err(error) = encoder.adapt(sent, Instant::now()) {
                        warning!("encoder adapt failed: {error}");
                    }
                }
                Err(error) => warning!("playback datagram send failed: {error}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::transport::{client_endpoint_v3, client_v3, server_endpoint_v3, server_v3};
    use std::sync::atomic::AtomicBool as TestAtomicBool;
    use tokio::sync::watch;

    fn identity() -> (Vec<u8>, Vec<u8>) {
        let generated =
            rcgen::generate_simple_self_signed(vec!["omamic.local".to_string()]).expect("identity");
        (
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        )
    }

    #[test]
    fn muted_ui_state_zeroes_mic_ring_output_and_level() {
        let ui = UiState::new(true);
        ui.set_muted(true);
        let (mut producer, mut consumer) = pcm::channel();
        let mut samples = [0.5f32; 8];
        assert_eq!(push_mic_samples(&ui, &mut producer, &mut samples), 8);
        assert!(
            samples.iter().all(|sample| *sample == 0.0),
            "muted samples are zeroed before the ring"
        );
        let mut bytes = [255u8; 32];
        assert_eq!(consumer.render(&mut bytes), 8);
        assert!(
            bytes.iter().all(|byte| *byte == 0),
            "muted ring output renders silence"
        );
        assert_eq!(ui.mic_level(), 0.0, "muted level reads zero");
        // Unmuted control: the same slice passes through at full level.
        ui.set_muted(false);
        let mut samples = [0.5f32; 4];
        assert_eq!(push_mic_samples(&ui, &mut producer, &mut samples), 4);
        let mut bytes = [0u8; 16];
        assert_eq!(consumer.render(&mut bytes), 4);
        assert!(bytes.iter().any(|byte| *byte != 0), "unmuted audio passes");
        assert_eq!(ui.mic_level(), 0.5);
    }

    #[tokio::test]
    async fn shutdown_flushes_reset_flag_and_acks_only_after_loop_exits() {
        let (desktop_cert, desktop_key) = identity();
        let (phone_cert, phone_key) = identity();
        let server_config = server_v3(desktop_cert.clone(), desktop_key).expect("server config");
        let server_ep = server_endpoint_v3(server_config, "127.0.0.1:0".parse().expect("addr"))
            .expect("server endpoint");
        let addr = server_ep.local_addr().expect("server addr");
        let server_task = tokio::spawn(async move {
            let incoming = server_ep.accept().await.expect("incoming");
            tokio::time::timeout(Duration::from_secs(5), incoming)
                .await
                .expect("server connect in time")
                .expect("server connection")
        });
        let mut client_ep =
            client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
        client_ep.set_default_client_config(
            client_v3(desktop_cert.clone(), phone_cert, phone_key).expect("client config"),
        );
        let client = client_ep
            .connect(addr, "omamic.local")
            .expect("connecting")
            .await
            .expect("client connection");
        let server_conn = server_task.await.expect("server task");
        let _ = client;

        let reset = Arc::new(TestAtomicBool::new(false));
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (demand_producer, demand_consumer) = rtrb::RingBuffer::new(8);
        let (events_tx, _events_rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let (rig_return_tx, _rig_return_rx) = mpsc::unbounded_channel::<SessionAudioRig>();
        let handle = MediaPumpHandle::spawn(MediaPumpArgs {
            conn: server_conn,
            session_op: OpId(1),
            rig: SessionAudioRig {
                mic: mic_producer,
                demand: demand_consumer,
                wake: Wake::try_new().expect("wake"),
                reset: reset.clone(),
                capture: None,
            },
            rig_return: rig_return_tx,
            ui: UiState::new(true),
            events: events_tx,
        });
        let _ = demand_producer;
        assert!(!reset.load(Ordering::Acquire), "reset starts clear");
        let (ack_tx, ack_rx) = oneshot::channel();
        assert!(
            handle
                .tx
                .send(MediaPumpCmd::Shutdown { ack: ack_tx })
                .is_ok(),
            "shutdown queued"
        );
        let returned_rig = tokio::time::timeout(Duration::from_secs(5), ack_rx)
            .await
            .expect("ack in time")
            .expect("ack sender alive");
        assert!(
            Arc::ptr_eq(&returned_rig.reset, &reset),
            "shutdown returns the rig by value through the ack"
        );
        // The reset flush is ordered strictly before the ack: when the
        // acknowledgement arrives the loop has already stopped I/O.
        assert!(
            reset.load(Ordering::Acquire),
            "shutdown must flush the reset flag before acking"
        );
        let mut handle = handle;
        let task = handle.task.take().expect("pump task");
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("pump exits after ack")
            .expect("pump task");
    }

    async fn loopback_conn() -> quinn::Connection {
        let (desktop_cert, desktop_key) = identity();
        let (phone_cert, phone_key) = identity();
        let server_config = server_v3(desktop_cert.clone(), desktop_key).expect("server config");
        let server_ep = server_endpoint_v3(server_config, "127.0.0.1:0".parse().expect("addr"))
            .expect("server endpoint");
        let addr = server_ep.local_addr().expect("server addr");
        let server_task = tokio::spawn(async move {
            let incoming = server_ep.accept().await.expect("incoming");
            tokio::time::timeout(Duration::from_secs(5), incoming)
                .await
                .expect("server connect in time")
                .expect("server connection")
        });
        let mut client_ep =
            client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
        client_ep.set_default_client_config(
            client_v3(desktop_cert, phone_cert, phone_key).expect("client config"),
        );
        let _client = client_ep
            .connect(addr, "omamic.local")
            .expect("connecting")
            .await
            .expect("client connection");
        server_task.await.expect("server task")
    }

    #[tokio::test]
    async fn abort_before_first_poll_still_returns_session_audio_rig() {
        let conn = loopback_conn().await;
        let reset = Arc::new(TestAtomicBool::new(false));
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (_demand_tx, demand_rx) = rtrb::RingBuffer::new(8);
        let (rig_return_tx, mut rig_return_rx) = mpsc::unbounded_channel();
        let (events_tx, _events_rx) = mpsc::unbounded_channel();
        let mut handle = MediaPumpHandle::spawn(MediaPumpArgs {
            conn,
            session_op: OpId(1),
            rig: SessionAudioRig {
                mic: mic_producer,
                demand: demand_rx,
                wake: Wake::try_new().expect("wake"),
                reset: reset.clone(),
                capture: None,
            },
            rig_return: rig_return_tx,
            ui: UiState::new(true),
            events: events_tx,
        });
        handle.abort();
        let returned = tokio::time::timeout(Duration::from_secs(5), rig_return_rx.recv())
            .await
            .expect("rig return in time")
            .expect("rig returned after abort");
        assert!(Arc::ptr_eq(&returned.reset, &reset));
    }

    #[tokio::test]
    async fn closed_reply_on_start_mic_and_playback_does_not_commit_stream() {
        let conn = loopback_conn().await;
        let reset = Arc::new(TestAtomicBool::new(false));
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (_demand_tx, demand_rx) = rtrb::RingBuffer::new(8);
        let (_producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (resolved_tx, resolved) = tokio::sync::watch::channel(Some("out".to_string()));
        let capture = CaptureRoute {
            samples,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved,
        };
        let (rig_return_tx, _rig_return_rx) = mpsc::unbounded_channel();
        let (events_tx, _events_rx) = mpsc::unbounded_channel();
        let (_pump_tx, pump_rx) = mpsc::unbounded_channel();
        let mut pump = Pump::new(
            MediaPumpArgs {
                conn,
                session_op: OpId(1),
                rig: SessionAudioRig {
                    mic: mic_producer,
                    demand: demand_rx,
                    wake: Wake::try_new().expect("wake"),
                    reset: reset.clone(),
                    capture: Some(capture),
                },
                rig_return: rig_return_tx,
                ui: UiState::new(true),
                events: events_tx,
            },
            pump_rx,
        );
        let epoch = Epoch::new(1).expect("epoch");
        let (reply, reply_rx) = oneshot::channel();
        drop(reply_rx);
        pump.command(MediaPumpCmd::StartMic {
            r#gen: 1,
            epoch,
            worker_op: OpId(1),
            worker: Box::new(Worker::try_new(VoiceSettings::default()).expect("closed worker")),
            reply,
        })
        .await;
        assert!(pump.receiver.is_none());
        assert!(
            !reset.load(Ordering::Acquire),
            "closed StartMic reply must not set reset"
        );

        // Establish an existing stream, then verify a closed-reply restart
        // drops the incoming worker without disturbing receiver/voice/op.
        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartMic {
            r#gen: 1,
            epoch,
            worker_op: OpId(1),
            worker: Box::new(Worker::try_new(VoiceSettings::default()).expect("existing worker")),
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("start reply"), Ok(()));
        assert!(pump.receiver.is_some());
        assert_eq!(pump.voice_op, Some(OpId(1)));
        let existing_voice = pump.voice.as_ref().map(|worker| worker as *const Worker);
        reset.store(false, Ordering::Release);
        let (reply, reply_rx) = oneshot::channel();
        drop(reply_rx);
        pump.command(MediaPumpCmd::StartMic {
            r#gen: 2,
            epoch,
            worker_op: OpId(2),
            worker: Box::new(
                Worker::try_new(VoiceSettings::default()).expect("replacement worker"),
            ),
            reply,
        })
        .await;
        assert!(pump.receiver.is_some(), "closed restart must keep receiver");
        assert_eq!(
            pump.voice_op,
            Some(OpId(1)),
            "closed restart must keep voice_op"
        );
        assert_eq!(
            pump.voice.as_ref().map(|worker| worker as *const Worker),
            existing_voice,
            "closed restart must keep existing worker"
        );
        assert!(
            !reset.load(Ordering::Acquire),
            "closed restart must not set reset"
        );
        let (reply, reply_rx) = oneshot::channel();
        drop(reply_rx);
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 1,
            epoch,
            reply,
        })
        .await;
        assert!(pump.encoder.is_none());
        assert_eq!(pump.captured_frames, 0);
        drop(resolved_tx);
    }

    fn test_capture() -> (CaptureRoute, watch::Sender<Option<String>>) {
        let (_producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (resolved_tx, resolved) = watch::channel(Some("out".to_string()));
        (
            CaptureRoute {
                samples,
                fault: Arc::new(TestAtomicBool::new(false)),
                resolved,
            },
            resolved_tx,
        )
    }

    fn test_pump(conn: quinn::Connection, capture: CaptureRoute) -> Pump {
        test_pump_with_events(conn, capture).0
    }

    fn test_pump_with_events(
        conn: quinn::Connection,
        capture: CaptureRoute,
    ) -> (Pump, mpsc::UnboundedReceiver<CoordinatorInput>) {
        let reset = Arc::new(TestAtomicBool::new(false));
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (_demand_tx, demand_rx) = rtrb::RingBuffer::new(8);
        let (rig_return_tx, _rig_return_rx) = mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let (_pump_tx, pump_rx) = mpsc::unbounded_channel();
        (
            Pump::new(
                MediaPumpArgs {
                    conn,
                    session_op: OpId(1),
                    rig: SessionAudioRig {
                        mic: mic_producer,
                        demand: demand_rx,
                        wake: Wake::try_new().expect("wake"),
                        reset,
                        capture: Some(capture),
                    },
                    rig_return: rig_return_tx,
                    ui: UiState::new(true),
                    events: events_tx,
                },
                pump_rx,
            ),
            events_rx,
        )
    }

    fn passthrough_voice_settings() -> VoiceSettings {
        VoiceSettings {
            suppression: omamic_core::protocol::Suppression::None,
            voice_chain: omamic_core::protocol::VoiceChainConfig {
                high_pass: false,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..Default::default()
        }
    }

    async fn start_mic_with_epoch(
        pump: &mut Pump,
        generation: u64,
        epoch: Epoch,
        worker_op: OpId,
        worker: Worker,
    ) {
        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartMic {
            r#gen: generation,
            epoch,
            worker_op,
            worker: Box::new(worker),
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("start reply"), Ok(()));
    }

    async fn start_mic(pump: &mut Pump, generation: u64, worker_op: OpId, worker: Worker) {
        let epoch = Epoch::new(1).expect("epoch");
        start_mic_with_epoch(pump, generation, epoch, worker_op, worker).await;
    }

    #[tokio::test]
    async fn stale_stop_generation_does_not_clear_newer_stream() {
        let conn = loopback_conn().await;
        let (capture, resolved_tx) = test_capture();
        let mut pump = test_pump(conn, capture);
        let epoch = Epoch::new(1).expect("epoch");
        for generation in [1, 2] {
            let (reply, reply_rx) = oneshot::channel();
            pump.command(MediaPumpCmd::StartPlayback {
                r#gen: generation,
                epoch,
                reply,
            })
            .await;
            assert_eq!(
                reply_rx.await.expect("start reply"),
                Ok(()),
                "generation {generation} start commits"
            );
        }
        assert!(pump.encoder.is_some());
        assert_eq!(pump.playback_gen, 2);
        pump.command(MediaPumpCmd::StopPlayback { r#gen: 1 }).await;
        assert!(
            pump.encoder.is_some(),
            "stale StopPlayback must not clear the newer encoder"
        );
        assert_eq!(pump.playback_gen, 2);
        drop(resolved_tx);
    }

    #[tokio::test]
    async fn closed_reply_on_restart_preserves_existing_stream() {
        let conn = loopback_conn().await;
        let (capture, resolved_tx) = test_capture();
        let mut pump = test_pump(conn, capture);
        let epoch = Epoch::new(1).expect("epoch");
        start_mic(
            &mut pump,
            1,
            OpId(1),
            Worker::try_new(VoiceSettings::default()).expect("mic worker"),
        )
        .await;
        assert!(pump.receiver.is_some());
        assert_eq!(pump.voice_op, Some(OpId(1)));
        assert_eq!(pump.mic_gen, 1);
        pump.reset.store(false, Ordering::Release);
        let (reply, reply_rx) = oneshot::channel();
        drop(reply_rx);
        pump.command(MediaPumpCmd::StartMic {
            r#gen: 2,
            epoch,
            worker_op: OpId(2),
            worker: Box::new(Worker::try_new(VoiceSettings::default()).expect("next worker")),
            reply,
        })
        .await;
        assert!(
            pump.receiver.is_some(),
            "closed mic restart reply must keep the existing receiver"
        );
        assert_eq!(pump.voice_op, Some(OpId(1)));
        assert_eq!(pump.mic_gen, 1);
        assert!(
            !pump.reset.load(Ordering::Acquire),
            "closed mic restart must not touch reset or stream state"
        );

        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 1,
            epoch,
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("playback start reply"), Ok(()));
        assert!(pump.encoder.is_some());
        assert_eq!(pump.playback_gen, 1);
        pump.captured_frames = 7;
        let (reply, reply_rx) = oneshot::channel();
        drop(reply_rx);
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 2,
            epoch,
            reply,
        })
        .await;
        assert!(
            pump.encoder.is_some(),
            "closed playback restart reply must keep the existing encoder"
        );
        assert_eq!(pump.playback_gen, 1);
        assert_eq!(pump.captured_frames, 7);
        drop(resolved_tx);
    }
    #[tokio::test]
    async fn configure_voice_worker_updates_live_worker_without_replacing_it() {
        let conn = loopback_conn().await;
        let (capture, _resolved_tx) = test_capture();
        let (mut pump, mut events) = test_pump_with_events(conn, capture);
        let settings = VoiceSettings {
            suppression: omamic_core::protocol::Suppression::None,
            voice_chain: omamic_core::protocol::VoiceChainConfig {
                high_pass: true,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            eq_db: [0, 0, 0],
            ..Default::default()
        };
        let worker = Worker::try_new(settings).expect("worker");
        start_mic(&mut pump, 1, OpId(1), worker).await;
        let event = events.try_recv().expect("runtime event queued");
        match event {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(1)));
                assert_eq!(runtime, StateVoiceRuntime::Active);
            }
            _ => panic!("expected VoiceRuntimeChanged"),
        }
        let pointer = pump.voice.as_ref().map(|worker| worker as *const Worker);
        let sine = |block: usize| -> [f32; FRAME] {
            std::array::from_fn(|i| {
                let phase = (block * FRAME + i) as f32 * std::f32::consts::TAU * 1200.0 / 48_000.0;
                0.05 * phase.sin()
            })
        };
        let rms =
            |frame: &[f32; FRAME]| (frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        let mut baseline_rms = 0.0f32;
        for block in 0..5 {
            let mut frame = sine(block);
            pump.voice
                .as_mut()
                .expect("live worker")
                .process(&mut frame)
                .await
                .expect("baseline process");
            baseline_rms = rms(&frame);
        }
        let boosted = VoiceSettings {
            eq_db: [0, 12, 0],
            ..settings
        };
        pump.command(MediaPumpCmd::ConfigureVoiceWorker {
            op: OpId(1),
            voice: boosted,
        })
        .await;
        assert_eq!(
            pointer,
            pump.voice.as_ref().map(|worker| worker as *const Worker),
            "live configure must keep the same worker allocation"
        );
        let (reply_tx, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::SnapshotVoiceWarmState { reply: reply_tx })
            .await;
        let snapshot = reply_rx
            .await
            .expect("snapshot reply")
            .expect("live snapshot");
        assert_eq!(snapshot.history.len(), 5);
        assert!(snapshot.level.is_some());
        assert!(
            matches!(
                events.try_recv(),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty)
            ),
            "in-place configure must not emit a spurious runtime change"
        );
        let mut boosted_rms = 0.0f32;
        for block in 5..17 {
            let mut frame = sine(block);
            pump.voice
                .as_mut()
                .expect("live worker")
                .process(&mut frame)
                .await
                .expect("boosted process");
            boosted_rms = rms(&frame);
        }
        assert!(
            boosted_rms > baseline_rms * 2.0,
            "live EQ configure did not take effect: baseline {baseline_rms} boosted {boosted_rms}"
        );
        let (reply_tx, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::SnapshotVoiceWarmState { reply: reply_tx })
            .await;
        let snapshot = reply_rx
            .await
            .expect("snapshot reply")
            .expect("live snapshot");
        assert_eq!(snapshot.history.len(), 17);
        assert!(snapshot.level.is_some());
    }

    #[tokio::test]
    async fn install_voice_worker_calls_transition_from_and_reports_runtime() {
        let conn = loopback_conn().await;
        let (capture, _resolved_tx) = test_capture();
        let (mut pump, mut events) = test_pump_with_events(conn, capture);
        let settings = passthrough_voice_settings();
        let mut old = Worker::try_new(settings).expect("old worker");
        let mut old_frame = [0.5; FRAME];
        old.process(&mut old_frame).await.expect("old frame");
        start_mic(&mut pump, 1, OpId(1), old).await;
        let next = Worker::try_new(settings).expect("next worker");
        pump.command(MediaPumpCmd::InstallVoiceWorker {
            op: OpId(2),
            worker: Some(Box::new(next)),
        })
        .await;
        let mut frame = [0.0; FRAME];
        pump.voice
            .as_mut()
            .expect("swapped worker")
            .process(&mut frame)
            .await
            .expect("swap frame");
        assert!(
            frame[0] > 0.4,
            "swap must crossfade from old last output: first {}",
            frame[0]
        );
        assert_eq!(frame[FRAME - 1], 0.0);
        let active = VoiceSettings {
            voice_chain: omamic_core::protocol::VoiceChainConfig {
                high_pass: true,
                ..settings.voice_chain
            },
            ..settings
        };
        let active_worker = Worker::try_new(active).expect("active worker");
        pump.command(MediaPumpCmd::InstallVoiceWorker {
            op: OpId(3),
            worker: Some(Box::new(active_worker)),
        })
        .await;
        let event = events.try_recv().expect("runtime event queued");
        match event {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(3)));
                assert_eq!(runtime, StateVoiceRuntime::Active);
            }
            _ => panic!("expected VoiceRuntimeChanged Active"),
        }
    }

    #[tokio::test]
    async fn worker_bypass_reports_voice_runtime_changed_from_pump() {
        let conn = loopback_conn().await;
        let (capture, _resolved_tx) = test_capture();
        let (mut pump, mut events) = test_pump_with_events(conn, capture);
        let settings = VoiceSettings {
            suppression: omamic_core::protocol::Suppression::DeepFilterNet,
            ..Default::default()
        };
        let worker = Worker::bypassed(settings).expect("bypassed worker");
        start_mic(&mut pump, 1, OpId(1), worker).await;
        let event = events.try_recv().expect("runtime event queued");
        match event {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(1)));
                assert_eq!(runtime, StateVoiceRuntime::Bypassed);
            }
            _ => panic!("expected VoiceRuntimeChanged Bypassed"),
        }
    }

    #[tokio::test]
    async fn datagram_read_error_syncs_voice_runtime_off() {
        let conn = loopback_conn().await;
        let (capture, _resolved_tx) = test_capture();
        let (mut pump, mut events) = test_pump_with_events(conn, capture);
        let settings = VoiceSettings {
            suppression: omamic_core::protocol::Suppression::None,
            voice_chain: omamic_core::protocol::VoiceChainConfig {
                high_pass: true,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..Default::default()
        };
        let worker = Worker::try_new(settings).expect("worker");
        start_mic(&mut pump, 1, OpId(1), worker).await;
        match events.try_recv().expect("runtime Active event") {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(1)));
                assert_eq!(runtime, StateVoiceRuntime::Active);
            }
            _ => panic!("expected VoiceRuntimeChanged Active"),
        }
        pump.receiver_lost();
        match events.try_recv().expect("runtime Off event") {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(1)));
                assert_eq!(runtime, StateVoiceRuntime::Off);
            }
            _ => panic!("expected VoiceRuntimeChanged Off"),
        }
    }

    #[tokio::test]
    async fn mic_restart_while_running_emits_voice_runtime_on_start_mic_commit() {
        let conn = loopback_conn().await;
        let (capture, _resolved_tx) = test_capture();
        let (mut pump, mut events) = test_pump_with_events(conn, capture);
        let settings = VoiceSettings {
            suppression: omamic_core::protocol::Suppression::None,
            voice_chain: omamic_core::protocol::VoiceChainConfig {
                high_pass: true,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..Default::default()
        };
        let epoch1 = Epoch::new(1).expect("epoch");
        let epoch2 = Epoch::new(2).expect("epoch");
        start_mic_with_epoch(
            &mut pump,
            1,
            epoch1,
            OpId(1),
            Worker::try_new(settings).expect("worker1"),
        )
        .await;
        match events.try_recv().expect("Active for op1") {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(1)));
                assert_eq!(runtime, StateVoiceRuntime::Active);
            }
            _ => panic!("expected VoiceRuntimeChanged Active op1"),
        }
        pump.command(MediaPumpCmd::RetireVoiceWorker { op: OpId(1) })
            .await;
        match events.try_recv().expect("Off after retire op1") {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, None);
                assert_eq!(runtime, StateVoiceRuntime::Off);
            }
            _ => panic!("expected VoiceRuntimeChanged Off after retire"),
        }
        start_mic_with_epoch(
            &mut pump,
            2,
            epoch2,
            OpId(2),
            Worker::try_new(settings).expect("worker2"),
        )
        .await;
        match events.try_recv().expect("Active for op2") {
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                assert_eq!(session_op, OpId(1));
                assert_eq!(worker_op, Some(OpId(2)));
                assert_eq!(runtime, StateVoiceRuntime::Active);
            }
            _ => panic!("expected VoiceRuntimeChanged Active op2"),
        }
    }
}
