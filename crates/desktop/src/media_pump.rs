use crate::audio::voice::Worker;
use crate::coordinator::CoordinatorInput;
use crate::log::warning;
use crate::server::{CaptureRoute, Demand};
use crate::ui_state::UiState;
use omamic_core::media::clock_skew::{
    ClockSkewConfig, ClockSkewController, FractionalResampler, SoftCrossfade,
};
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

fn drop_off_thread<T: Send + 'static>(value: T) {
    drop(tokio::task::spawn_blocking(move || drop(value)));
}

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
        ack: oneshot::Sender<()>,
    },
}

pub struct MediaPumpArgs {
    pub conn: quinn::Connection,
    pub session_op: OpId,
    pub rig: SessionAudioRig,
    pub rig_return: mpsc::UnboundedSender<SessionAudioRig>,
    pub ui: Arc<UiState>,
    pub events: mpsc::UnboundedSender<CoordinatorInput>,
}

pub struct MediaPumpHandle {
    tx: mpsc::UnboundedSender<MediaPumpCmd>,
    task: Option<JoinHandle<()>>,
}

impl MediaPumpHandle {
    pub fn spawn(args: MediaPumpArgs) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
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

    pub fn abort(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    pub fn abort_handle(&self) -> Option<tokio::task::AbortHandle> {
        self.task.as_ref().map(|task| task.abort_handle())
    }

    pub async fn shutdown(mut self) -> bool {
        let (ack, rx) = oneshot::channel();
        let acknowledged = if self.send(MediaPumpCmd::Shutdown { ack }) {
            rx.await.is_ok()
        } else {
            false
        };
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        acknowledged
    }
}

#[cfg(test)]
impl MediaPumpHandle {
    pub(crate) fn test_channel() -> (Self, mpsc::UnboundedReceiver<MediaPumpCmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx, task: None }, rx)
    }
}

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

const CAPTURE_SAMPLE_RATE: u32 = 48_000;
const CAPTURE_TARGET_FILL_FRAMES: f64 = 320.0;
const CAPTURE_DEADBAND_FRAMES: f64 = 256.0;
const CAPTURE_STALL_THRESHOLD: Duration = Duration::from_millis(120);
const SKEW_PUBLISH_INTERVAL: Duration = Duration::from_millis(250);

struct CapturePullOutcome {
    produced_frames: usize,
    gap: bool,
    stalled: bool,
    dropped: u64,
    first_frame_after_gap: Option<[f32; 2]>,
    publish_ppm: Option<f64>,
}

struct CaptureClockSkew {
    controller: ClockSkewController,
    resampler: FractionalResampler<2>,
    crossfade: SoftCrossfade,
    pending_fade_in: bool,
    last_observe_at: Option<Instant>,
    last_publish_at: Option<Instant>,
}

impl CaptureClockSkew {
    fn new() -> Self {
        let target_fill_frames = CAPTURE_TARGET_FILL_FRAMES.min(crate::audio::CAPACITY as f64);
        let config = ClockSkewConfig {
            sample_rate: CAPTURE_SAMPLE_RATE,
            target_fill_frames,
            deadband_frames: CAPTURE_DEADBAND_FRAMES,
            ..ClockSkewConfig::default()
        };
        Self {
            controller: ClockSkewController::new(config),
            resampler: FractionalResampler::<2>::new(),
            crossfade: SoftCrossfade::for_sample_rate(CAPTURE_SAMPLE_RATE),
            pending_fade_in: false,
            last_observe_at: None,
            last_publish_at: None,
        }
    }

    fn reset(&mut self, fade_in: bool) {
        self.controller.reset();
        self.resampler.reset();
        self.pending_fade_in = fade_in;
        self.last_observe_at = None;
    }

    fn observe_and_pull(
        &mut self,
        capture: &mut CaptureRoute,
        out: &mut [[f32; 2]],
        now: Instant,
    ) -> CapturePullOutcome {
        let stale = capture
            .samples
            .peek()
            .is_ok_and(|frame| now.saturating_duration_since(frame.at) > CAPTURE_STALL_THRESHOLD);
        if stale {
            let mut dropped = 0u64;
            while capture.samples.pop().is_ok() {
                dropped += 1;
            }
            self.reset(true);
            let publish_ppm = self.take_due_ppm(now);
            return CapturePullOutcome {
                produced_frames: 0,
                gap: false,
                stalled: true,
                dropped,
                first_frame_after_gap: None,
                publish_ppm,
            };
        }

        let fill = capture.samples.slots().min(crate::audio::CAPACITY) as f64;
        let ratio = match self.last_observe_at.replace(now) {
            Some(prev) => {
                let dt_secs = now.saturating_duration_since(prev).as_secs_f64();
                self.controller.observe(fill, dt_secs)
            }
            None => self.controller.ratio(),
        };

        let mut gap = false;
        let mut first_frame_after_gap = None;
        let produced_frames = self.resampler.resample_into(
            || match capture.samples.pop() {
                Ok(frame) => {
                    if frame.gap.swap(false, Ordering::AcqRel) {
                        gap = true;
                        first_frame_after_gap = Some(frame.samples);
                        None
                    } else {
                        Some(frame.samples)
                    }
                }
                Err(_) => None,
            },
            ratio,
            out,
        );

        if gap {
            self.reset(true);
            if let Some(first) = first_frame_after_gap {
                self.resampler.push_input(first);
            }
        }

        let publish_ppm = self.take_due_ppm(now);
        CapturePullOutcome {
            produced_frames,
            gap,
            stalled: false,
            dropped: 0,
            first_frame_after_gap,
            publish_ppm,
        }
    }

    fn take_due_ppm(&mut self, now: Instant) -> Option<f64> {
        let due = self
            .last_publish_at
            .is_none_or(|last| now.saturating_duration_since(last) >= SKEW_PUBLISH_INTERVAL);
        if due {
            self.last_publish_at = Some(now);
            Some(self.controller.ppm())
        } else {
            None
        }
    }

    fn apply_fade_out(&self, frames: &mut [[f32; 2]]) {
        self.crossfade.fade_out_stereo(frames);
    }

    fn apply_pending_fade_in(&mut self, frames: &mut [[f32; 2]]) {
        if self.pending_fade_in {
            self.crossfade.fade_in_stereo(frames);
            self.pending_fade_in = false;
        }
    }

    fn finish_output_frame(&mut self, frames: &mut [[f32; 2]], gap: bool) {
        if !gap {
            self.apply_pending_fade_in(frames);
        }
    }
}

struct Pump {
    conn: quinn::Connection,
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
    capture_skew: CaptureClockSkew,
    sender: MediaSender,
    packet: [u8; MAX_DATAGRAM],
    mic_block: MicBlock,
    captured: [f32; FRAME * 2],
    captured_frames: usize,
    last_muted: bool,
    origin: Instant,
    last_demand_at: Option<Instant>,
    last_render_log: Option<Instant>,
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
            self.ui.set_mic_live(false);
            self.ui.set_pc_listening(false);
            self.ui.set_active_endpoint(None);
            self.ui.set_skew_ppm(0.0);
            self.reset.store(true, Ordering::Release);
            retire_worker_blocking(self.voice.take());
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
            capture_skew: CaptureClockSkew::new(),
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

    fn active_endpoint_label(&self) -> Option<String> {
        let capture = self.capture.as_ref()?;
        capture
            .resolved
            .borrow()
            .clone()
            .filter(|name| !name.is_empty())
            .or_else(|| Some("System default".to_owned()))
    }

    fn sync_playback_telemetry(&self) {
        let active = self.encoder.is_some() && self.capture.is_some();
        self.ui.set_pc_listening(active);
        let endpoint = active.then(|| self.active_endpoint_label()).flatten();
        self.ui.set_active_endpoint(endpoint);
    }

    fn receiver_lost(&mut self) {
        self.receiver = None;
        self.mic_block.clear();
        self.last_demand_at = None;
        self.ui.set_mic_live(false);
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
                            self.capture_skew.reset(false);
                            self.ui.set_mic_live(false);
                            self.ui.set_pc_listening(false);
                            self.ui.set_active_endpoint(None);
                            self.ui.set_skew_ppm(0.0);
                            retire_worker_blocking(self.voice.take());
                            self.voice_op = None;
                            self.reset.store(true, Ordering::Release);
                            let rig = self.take_rig();
                            self.armed = false;
                            if let Some(rig) = rig
                                && let Some(tx) = self.rig_return.take()
                            {
                                let _ = tx.send(rig);
                            }
                            let _ = ack.send(());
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
                    } else {
                        self.sync_playback_telemetry();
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
                        self.ui.set_mic_live(true);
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
                self.ui.set_mic_live(false);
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
                        self.capture_skew.reset(false);
                        if let Some(old) = self.encoder.replace(new_enc) {
                            drop_off_thread(old);
                        }
                        self.sync_playback_telemetry();
                        if let Some(wake) = &self.wake {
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
                self.capture_skew.reset(false);
                self.sync_playback_telemetry();
                self.ui.set_skew_ppm(0.0);
            }
            MediaPumpCmd::InstallVoiceWorker { op, worker } => {
                if let Some(current) = self.voice_op
                    && op.0 < current.0
                {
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
                self.capture_skew.reset(true);
                self.sync_playback_telemetry();
            }
            MediaPumpCmd::Shutdown { .. } => unreachable!("handled in run"),
        }
    }

    fn capture_faulted(&mut self) {
        warning!("capture route faulted; notifying the coordinator");
        self.capture = None;
        self.captured_frames = 0;
        self.capture_skew.reset(false);
        self.encoder = None;
        self.sync_playback_telemetry();
        self.ui.set_skew_ppm(0.0);
        self.fault(PumpFault::CaptureFault);
    }

    fn datagram(&mut self, packet: &[u8]) {
        let Some(receiver) = &mut self.receiver else {
            return;
        };
        if self
            .last_demand_at
            .is_none_or(|at| at.elapsed() > Duration::from_millis(150))
        {
            return;
        }
        let generation = receiver.generation();
        if let Err(error) = receiver.push(packet, self.origin.elapsed().as_secs_f64()) {
            self.ui.record_drop(1);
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
                self.ui.record_drop(1);
                self.reset.store(true, Ordering::Release);
                continue;
            }
            let now = demand.at.saturating_duration_since(self.origin);
            self.fill_mic(demand.frames, now.as_secs_f64()).await;
        }
    }

    async fn fill_mic(&mut self, frames: usize, now: f64) {
        let lookahead = if self.voice.as_ref().is_some_and(Worker::is_background) {
            FRAME
        } else {
            CHUNK
        };
        let ui = self.ui.clone();
        match &mut self.receiver {
            Some(receiver) => receiver.set_render_quantum(frames.max(lookahead)),
            None => {
                ui.set_mic_live(false);
                return;
            }
        }
        let mut remaining = frames.min(pcm::CAPACITY);
        let mut pushed_any = false;
        while remaining > 0 {
            if self.mic_block.offset == self.mic_block.len {
                let Some(receiver) = &mut self.receiver else {
                    ui.set_mic_live(false);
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
                        ui.record_underrun(1);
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
                    self.reset.store(true, Ordering::Release);
                    self.sync_voice_runtime();
                    continue;
                }
                let processed = match &mut self.voice {
                    Some(voice) => voice.process(&mut self.mic_block.samples).await,
                    None => Ok(()),
                };
                self.sync_voice_runtime();
                if let Err(error) = processed {
                    warning!("voice processing failed; dropping mic audio ({error})");
                    ui.record_drop(1);
                    self.mic_block.clear();
                    return;
                }
                self.mic_block.offset = 0;
                self.mic_block.len = decode;
            }
            let muted = ui.is_muted();
            if muted && !self.last_muted {
                self.reset.store(true, Ordering::Release);
            }
            self.last_muted = muted;
            let free = self
                .mic
                .as_ref()
                .expect("rig mic present while pump runs")
                .free_samples();
            if free == 0 {
                ui.record_overrun(1);
                break;
            }
            let take = remaining
                .min(self.mic_block.len - self.mic_block.offset)
                .min(free);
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
        if pushed_any {
            ui.set_mic_live(true);
            if let Some(wake) = &self.wake {
                wake.signal();
            }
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
        if self.encoder.is_none() || self.capture.is_none() {
            self.ui.set_pc_listening(false);
            self.ui.set_active_endpoint(None);
            if let Some(capture) = &mut self.capture {
                let mut saw_gap = false;
                while let Ok(frame) = capture.samples.pop() {
                    if frame.gap.swap(false, Ordering::AcqRel) {
                        saw_gap = true;
                    }
                }
                if saw_gap {
                    self.capture_skew.reset(true);
                }
            }
            self.captured_frames = 0;
            return;
        }
        self.ui.set_pc_listening(true);

        loop {
            let now = Instant::now();
            let outcome = {
                let Some(capture) = &mut self.capture else {
                    break;
                };
                let target = &mut self.captured[self.captured_frames * 2..]
                    .as_chunks_mut::<2>()
                    .0;
                self.capture_skew.observe_and_pull(capture, target, now)
            };
            if let Some(ppm) = outcome.publish_ppm {
                self.ui.set_skew_ppm(ppm);
            }
            if outcome.stalled {
                if self.captured_frames > 0 {
                    let stereo = &mut self.captured[..self.captured_frames * 2]
                        .as_chunks_mut::<2>()
                        .0;
                    self.capture_skew.apply_fade_out(stereo);
                }
                self.captured_frames = 0;
                self.ui.record_overrun(1);
                if outcome.dropped > 0 {
                    self.ui.record_drop(outcome.dropped);
                }
                break;
            }
            self.captured_frames += outcome.produced_frames;
            if outcome.gap {
                self.ui.record_underrun(1);
                let _ = outcome.first_frame_after_gap;
                if self.captured_frames > 0 {
                    let valid = self.captured_frames;
                    let stereo = &mut self.captured[..valid * 2].as_chunks_mut::<2>().0;
                    self.capture_skew.apply_fade_out(stereo);
                    self.captured[valid * 2..].fill(0.0);
                    self.captured_frames = FRAME;
                } else {
                    continue;
                }
            } else if self.captured_frames < FRAME {
                break;
            }
            let stereo = self.captured.as_chunks_mut::<2>().0;
            self.capture_skew.finish_output_frame(stereo, outcome.gap);
            self.captured_frames = 0;
            let Some(encoder) = &mut self.encoder else {
                break;
            };
            let limit = self.conn.max_datagram_size().unwrap_or(0);
            if !encoder.fits(limit) {
                self.sender.note_oversized();
                self.ui.record_drop(1);
                if let Err(error) = encoder.adapt(false, Instant::now()) {
                    warning!("encoder adapt failed: {error}");
                }
                continue;
            }
            let size = match encoder.encode(&self.captured, &mut self.packet, limit) {
                Ok(size) => size,
                Err("codec frame/limit") => {
                    self.sender.note_oversized();
                    self.ui.record_drop(1);
                    if let Err(error) = encoder.adapt(false, Instant::now()) {
                        warning!("encoder adapt failed: {error}");
                    }
                    continue;
                }
                Err(error) => {
                    self.ui.record_drop(1);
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
                Err(error) => {
                    self.ui.record_drop(1);
                    warning!("playback datagram send failed: {error}");
                }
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
        let (rig_return_tx, mut rig_return_rx) = mpsc::unbounded_channel::<SessionAudioRig>();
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
        tokio::time::timeout(Duration::from_secs(5), ack_rx)
            .await
            .expect("ack in time")
            .expect("ack sender alive");
        let returned_rig = tokio::time::timeout(Duration::from_secs(5), rig_return_rx.recv())
            .await
            .expect("rig return in time")
            .expect("rig returned through the shared channel");
        assert!(
            Arc::ptr_eq(&returned_rig.reset, &reset),
            "shutdown returns the rig through the shared return channel"
        );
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
    async fn forced_abort_during_shutdown_returns_rig_through_channel() {
        let conn = loopback_conn().await;
        let reset = Arc::new(TestAtomicBool::new(false));
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (_demand_tx, demand_rx) = rtrb::RingBuffer::new(8);
        let (rig_return_tx, mut rig_return_rx) = mpsc::unbounded_channel();
        let (events_tx, _events_rx) = mpsc::unbounded_channel();
        let handle = MediaPumpHandle::spawn(MediaPumpArgs {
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
        let (ack_tx, _ack_rx) = oneshot::channel();
        assert!(
            handle
                .tx
                .send(MediaPumpCmd::Shutdown { ack: ack_tx })
                .is_ok(),
            "shutdown queued"
        );
        if let Some(abort) = handle.abort_handle() {
            abort.abort();
        }
        let returned = tokio::time::timeout(Duration::from_secs(5), rig_return_rx.recv())
            .await
            .expect("rig return in time")
            .expect("rig returned after forced abort");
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

    #[test]
    fn capture_clock_skew_adapts_without_purging_moderate_latency() {
        let (mut producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (_resolved_tx, resolved) = watch::channel(Some("out".to_string()));
        let mut capture = CaptureRoute {
            samples,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved,
        };
        let mut skew = CaptureClockSkew::new();
        let base = Instant::now();
        let old_but_not_stalled = base - Duration::from_millis(60);
        let gap = Arc::new(TestAtomicBool::new(false));
        for i in 0..1_200 {
            let s = (i as f32 * 0.01).sin();
            producer
                .push(crate::audio::Captured::new(
                    [s, -s],
                    old_but_not_stalled,
                    gap.clone(),
                ))
                .expect("push frame");
        }

        let mut out = [[0.0f32; 2]; FRAME];
        let first = skew.observe_and_pull(&mut capture, &mut out, base);
        assert!(!first.stalled, "60ms must not purge capture ring");
        assert!(!first.gap);
        assert_eq!(first.produced_frames, FRAME);
        assert!(first.publish_ppm.is_some());

        // Refill above target so the PI controller slews positively (> 0 ppm).
        while !producer.is_full() {
            let _ = producer.push(crate::audio::Captured::new(
                [0.25, -0.25],
                base,
                gap.clone(),
            ));
        }
        let mut second_ppm = None;
        for step in 1..=30 {
            while producer.slots() < 1_800 && !producer.is_full() {
                let _ = producer.push(crate::audio::Captured::new(
                    [0.25, -0.25],
                    base + Duration::from_millis(step * 10),
                    gap.clone(),
                ));
            }
            let outcome = skew.observe_and_pull(
                &mut capture,
                &mut out,
                base + Duration::from_millis(step * 10),
            );
            assert!(!outcome.stalled);
            if let Some(ppm) = outcome.publish_ppm {
                second_ppm = Some(ppm);
            }
        }
        assert!(
            skew.controller.ppm() > 0.0,
            "excess fill should drive positive skew ppm, got {}",
            skew.controller.ppm()
        );
        assert!(
            second_ppm.is_some(),
            "ppm should republish after 250ms interval"
        );
    }

    #[test]
    fn capture_clock_skew_handles_stall_and_gap_with_soft_crossfade() {
        let (mut producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (_resolved_tx, resolved) = watch::channel(Some("out".to_string()));
        let mut capture = CaptureRoute {
            samples,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved,
        };
        let mut skew = CaptureClockSkew::new();
        let now = Instant::now();
        let stalled_at = now - Duration::from_millis(150);
        let gap_flag = Arc::new(TestAtomicBool::new(false));
        for _ in 0..10 {
            producer
                .push(crate::audio::Captured::new(
                    [0.5, -0.5],
                    stalled_at,
                    gap_flag.clone(),
                ))
                .expect("push stalled");
        }
        let stalled = skew.observe_and_pull(&mut capture, &mut [[0.0f32; 2]; FRAME], now);
        assert!(stalled.stalled);
        assert_eq!(stalled.dropped, 10);
        assert!(skew.pending_fade_in);

        // Fresh frames with a gap marker mid-stream: fade out pre-gap and fade in post-gap.
        let clean_gap = Arc::new(TestAtomicBool::new(false));
        let marked_gap = Arc::new(TestAtomicBool::new(true));
        for _ in 0..250 {
            producer
                .push(crate::audio::Captured::new(
                    [1.0, -1.0],
                    now,
                    clean_gap.clone(),
                ))
                .expect("push pre-gap");
        }
        producer
            .push(crate::audio::Captured::new([0.8, -0.8], now, marked_gap))
            .expect("push gap frame");
        for _ in 0..FRAME {
            producer
                .push(crate::audio::Captured::new(
                    [0.8, -0.8],
                    now,
                    clean_gap.clone(),
                ))
                .expect("push post-gap");
        }

        let mut pre_buf = [[0.0f32; 2]; FRAME];
        let outcome =
            skew.observe_and_pull(&mut capture, &mut pre_buf, now + Duration::from_millis(10));
        assert!(outcome.gap);
        assert!(!outcome.stalled);
        assert!(outcome.produced_frames > 0);
        assert!(skew.pending_fade_in);

        skew.apply_fade_out(&mut pre_buf[..outcome.produced_frames]);
        assert_eq!(pre_buf[outcome.produced_frames - 1], [0.0, 0.0]);
        // The zero-filled gap frame must not consume the pending fade-in.
        skew.finish_output_frame(&mut pre_buf, true);
        assert!(skew.pending_fade_in);

        let mut post_buf = [[0.0f32; 2]; FRAME];
        let next =
            skew.observe_and_pull(&mut capture, &mut post_buf, now + Duration::from_millis(20));
        assert!(!next.gap);
        assert_eq!(next.produced_frames, FRAME);
        skew.finish_output_frame(&mut post_buf, false);
        assert_eq!(
            post_buf[0],
            [0.0, 0.0],
            "post-gap audio must fade in from 0"
        );
        assert!(!skew.pending_fade_in);
    }

    #[tokio::test]
    async fn idle_mic_datagrams_do_not_record_drops_and_mic_live_tracks_stream() {
        let conn = loopback_conn().await;
        let (capture, resolved_tx) = test_capture();
        let mut pump = test_pump(conn, capture);
        assert!(!pump.ui.mic_active());
        assert!(!pump.ui.mic_live());

        start_mic(
            &mut pump,
            1,
            OpId(1),
            Worker::try_new(VoiceSettings::default()).expect("mic worker"),
        )
        .await;
        assert!(pump.ui.mic_active());
        assert!(pump.ui.mic_live());

        // No desktop consumer yet (last_demand_at is None): discard cleanly without drops.
        pump.last_demand_at = None;
        pump.datagram(&[0u8; 64]);
        assert_eq!(pump.ui.status_telemetry().drops, 0);

        // Consumer paused (> 150ms since last pull): discard cleanly without drops.
        pump.last_demand_at = Some(Instant::now() - Duration::from_millis(250));
        pump.datagram(&[0u8; 64]);
        assert_eq!(pump.ui.status_telemetry().drops, 0);

        // Muting while stream is active gates mic_live while keeping mic_active set.
        pump.ui.set_muted(true);
        assert!(pump.ui.mic_active());
        assert!(!pump.ui.mic_live());
        pump.ui.set_muted(false);
        assert!(pump.ui.mic_active());
        assert!(pump.ui.mic_live());

        // StopMic clears both mic_active and mic_live.
        pump.command(MediaPumpCmd::StopMic { r#gen: 2 }).await;
        assert!(!pump.ui.mic_active());
        assert!(!pump.ui.mic_live());

        // Restarting while muted sets mic_active without marking mic_live.
        pump.ui.set_muted(true);
        start_mic(
            &mut pump,
            3,
            OpId(2),
            Worker::try_new(VoiceSettings::default()).expect("mic worker"),
        )
        .await;
        assert!(pump.ui.mic_active());
        assert!(!pump.ui.mic_live());

        // receiver_lost clears both mic_active and mic_live.
        pump.receiver_lost();
        assert!(!pump.ui.mic_active());
        assert!(!pump.ui.mic_live());
        drop(resolved_tx);
    }

    #[tokio::test]
    async fn playback_lifecycle_updates_active_endpoint_and_clears_on_stop_or_fault() {
        let conn = loopback_conn().await;
        let (_producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (resolved_tx, resolved) = watch::channel(Some("alsa_output.test".to_owned()));
        let capture = CaptureRoute {
            samples,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved,
        };
        let mut pump = test_pump(conn, capture);
        assert_eq!(pump.ui.status_telemetry().active_endpoint, None);

        let epoch = Epoch::new(1).expect("epoch");
        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 1,
            epoch,
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("start reply"), Ok(()));
        assert!(pump.ui.pc_listening());
        assert_eq!(
            pump.ui.status_telemetry().active_endpoint.as_deref(),
            Some("alsa_output.test")
        );

        // Switching to a route without a resolved name falls back to "System default".
        let (_producer2, samples2) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (default_tx, default_resolved) = watch::channel(None);
        pump.command(MediaPumpCmd::SetCaptureRoute(Some(CaptureRoute {
            samples: samples2,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved: default_resolved,
        })))
        .await;
        assert_eq!(
            pump.ui.status_telemetry().active_endpoint.as_deref(),
            Some("System default")
        );

        // Resolving the default sink updates active_endpoint when sync_playback_telemetry runs.
        default_tx.send_replace(Some("alsa_output.next".to_owned()));
        pump.sync_playback_telemetry();
        assert_eq!(
            pump.ui.status_telemetry().active_endpoint.as_deref(),
            Some("alsa_output.next")
        );

        // StopPlayback clears pc_listening and active_endpoint.
        pump.command(MediaPumpCmd::StopPlayback { r#gen: 2 }).await;
        assert!(!pump.ui.pc_listening());
        assert_eq!(pump.ui.status_telemetry().active_endpoint, None);

        // Capture fault clears pc_listening and active_endpoint.
        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 3,
            epoch,
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("restart reply"), Ok(()));
        assert_eq!(
            pump.ui.status_telemetry().active_endpoint.as_deref(),
            Some("alsa_output.next")
        );
        pump.capture_faulted();
        assert!(!pump.ui.pc_listening());
        assert_eq!(pump.ui.status_telemetry().active_endpoint, None);

        drop(resolved_tx);
        drop(default_tx);
    }

    #[tokio::test]
    async fn capture_clock_skew_stays_near_zero_on_512_frame_quanta_and_resets_on_stop() {
        let (mut producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let (_resolved_tx, resolved) = watch::channel(Some("out".to_string()));
        let mut capture = CaptureRoute {
            samples,
            fault: Arc::new(TestAtomicBool::new(false)),
            resolved,
        };
        let mut skew = CaptureClockSkew::new();
        let base = Instant::now();
        let gap = Arc::new(TestAtomicBool::new(false));
        let mut buf = [[0.0f32; 2]; FRAME];
        let mut buffered = 0usize;

        for quantum in 0..1_000u64 {
            let quantum_at = base + Duration::from_nanos(quantum * 512 * 1_000_000_000 / 48_000);
            for i in 0..512 {
                let s = ((quantum * 512 + i) as f32 * 0.01).sin();
                producer
                    .push(crate::audio::Captured::new(
                        [s, -s],
                        quantum_at,
                        gap.clone(),
                    ))
                    .expect("push 512-frame quantum");
            }
            let mut pull_step = 0u64;
            loop {
                let pull_at = quantum_at + Duration::from_micros(pull_step * 5);
                pull_step += 1;
                let outcome = skew.observe_and_pull(&mut capture, &mut buf[buffered..], pull_at);
                assert!(!outcome.stalled);
                assert!(!outcome.gap);
                buffered += outcome.produced_frames;
                if buffered < FRAME {
                    break;
                }
                buffered = 0;
            }
            let ppm = skew.controller.ppm();
            assert!(
                ppm.abs() < 50.0,
                "normal 512-frame quantum sawtooth must not wind up skew_ppm (quantum {quantum}: {ppm})"
            );
        }

        let conn = loopback_conn().await;
        let (pump_capture, pump_resolved_tx) = test_capture();
        let mut pump = test_pump(conn, pump_capture);
        let epoch = Epoch::new(1).expect("epoch");
        let (reply, reply_rx) = oneshot::channel();
        pump.command(MediaPumpCmd::StartPlayback {
            r#gen: 1,
            epoch,
            reply,
        })
        .await;
        assert_eq!(reply_rx.await.expect("start reply"), Ok(()));

        pump.ui.set_skew_ppm(-420.5);
        assert_eq!(pump.ui.status_telemetry().skew_ppm, -420.5);

        pump.command(MediaPumpCmd::StopPlayback { r#gen: 2 }).await;
        assert_eq!(pump.ui.status_telemetry().skew_ppm, 0.0);

        drop(pump_resolved_tx);
    }
}
