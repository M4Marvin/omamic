//! Serialized owner of the Oboe device and the real-time media pump.
//!
//! One actor task owns `Option<Audio>`; every open, close, gain change and
//! receiver swap executes inside this task (opens and closes on blocking
//! threads), so the Tokio control loop in `engine` never blocks on audio
//! hardware and audio operations never race each other.

use crate::audio::{Audio, AudioInfo, Captured, ListeningStats};
use omamic_core::media::codec::Encoder;
use omamic_core::media::receiver::Receiver;
use omamic_core::protocol::{Config as MediaConfig, FRAME, MAX_DATAGRAM, Stream as MediaStream};
use omamic_core::transport::MediaSender;
use omamic_state::phone::PhoneEvent;
use omamic_state::types::{Epoch, Failure as StateFailure, OpId, Stream};
use omamic_state::wire::RunningStreams;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// A poisoned lock is stale state, never a reason to abort the process.
pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Live readings the engine publishes without owning the device.
#[derive(Default)]
pub struct OboeShared {
    pub level: AtomicU32,
    pub capture_drops: AtomicU64,
    pub callback_frames: AtomicU64,
    pub transport_drops: AtomicU64,
    pub info: Mutex<Option<AudioInfo>>,
    pub listening: Mutex<ListeningStats>,
    #[cfg(test)]
    pub audio_opens: AtomicU64,
}

/// Local Oboe hardware preferences (shell-owned, per app settings).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalAudioPrefs {
    pub input: i32,
    pub source: i32,
    pub output: i32,
    pub raw_supported: bool,
    pub playback_gain: f32,
}
impl Default for LocalAudioPrefs {
    fn default() -> Self {
        Self {
            input: 0,
            source: 0,
            output: 0,
            raw_supported: false,
            playback_gain: 1.0,
        }
    }
}

pub enum OboeCmd {
    Open {
        op: OpId,
        generation: u64,
        want_mic: bool,
        want_playback: bool,
        prefs: LocalAudioPrefs,
    },
    Close {
        op: OpId,
    },
    SetGain(f32),
    SetMuted(bool),
    SetStreams {
        conn: Option<quinn::Connection>,
        running: RunningStreams,
    },
    Shutdown,
}

enum Backend {
    Real(Audio),
    /// Synthetic device used only by host unit tests (no Oboe on host).
    #[cfg(test)]
    Null {
        source: i32,
        capture_drops: u64,
    },
}

impl Backend {
    fn set_gain(&self, gain: f32) {
        match self {
            Backend::Real(audio) => audio.set_playback_gain(gain),
            #[cfg(test)]
            Backend::Null { .. } => {}
        }
    }
    fn fault(&self) -> bool {
        match self {
            Backend::Real(audio) => audio.fault(),
            #[cfg(test)]
            Backend::Null { .. } => false,
        }
    }
    fn info(&self) -> AudioInfo {
        match self {
            Backend::Real(audio) => audio.info(),
            #[cfg(test)]
            Backend::Null { source, .. } => AudioInfo {
                source: *source,
                ..AudioInfo::default()
            },
        }
    }
    fn capture(&mut self) -> Option<Captured> {
        match self {
            Backend::Real(audio) => audio.capture(),
            #[cfg(test)]
            Backend::Null { .. } => None,
        }
    }
    fn capture_drops(&self) -> u64 {
        match self {
            Backend::Real(audio) => audio.capture_drops(),
            #[cfg(test)]
            Backend::Null { capture_drops, .. } => *capture_drops,
        }
    }
    fn collect(&mut self) {
        match self {
            Backend::Real(audio) => audio.collect(),
            #[cfg(test)]
            Backend::Null { .. } => {}
        }
    }
    fn callback_frames(&self) -> u64 {
        match self {
            Backend::Real(audio) => audio.callback_frames(),
            #[cfg(test)]
            Backend::Null { .. } => 0,
        }
    }
    fn listening(&self) -> ListeningStats {
        match self {
            Backend::Real(audio) => audio.listening(),
            #[cfg(test)]
            Backend::Null { .. } => ListeningStats::default(),
        }
    }
}

/// Capture-source fallback chain: an explicit source wins; `0` lets the
/// engine choose raw (`9`) when supported, then voice recognition (`6`),
/// then the default source (`1`).
fn capture_sources(prefs: &LocalAudioPrefs) -> Vec<i32> {
    if prefs.source == 0 {
        if prefs.raw_supported {
            vec![9, 6, 1]
        } else {
            vec![6, 1]
        }
    } else {
        vec![prefs.source]
    }
}

fn open_started(
    prefs: LocalAudioPrefs,
    mic: bool,
    playback: bool,
    source: i32,
    silenced: Arc<AtomicBool>,
) -> Option<Backend> {
    let mut audio = Audio::open(mic, playback, prefs.input, prefs.output, source, silenced).ok()?;
    if audio.start().is_err() {
        // Dropped here, still inside the blocking open closure.
        return None;
    }
    audio.set_playback_gain(prefs.playback_gain);
    Some(Backend::Real(audio))
}

/// Opens and starts the device for the wanted directions, falling back
/// through the capture sources and then to whichever single direction
/// opens, reporting exactly what opened. Runs on a blocking thread; a
/// failed start drops the opened device on that same blocking thread.
fn open_and_start(
    prefs: LocalAudioPrefs,
    want_mic: bool,
    want_playback: bool,
    silenced: Arc<AtomicBool>,
) -> Result<(Backend, bool, bool), StateFailure> {
    open_and_start_with(prefs, want_mic, want_playback, |mic, playback, source| {
        open_started(prefs, mic, playback, source, silenced.clone())
    })
}

fn open_and_start_with(
    prefs: LocalAudioPrefs,
    want_mic: bool,
    want_playback: bool,
    mut open: impl FnMut(bool, bool, i32) -> Option<Backend>,
) -> Result<(Backend, bool, bool), StateFailure> {
    let sources = capture_sources(&prefs);
    for &source in &sources {
        if let Some(backend) = open(want_mic, want_playback, source) {
            return Ok((backend, want_mic, want_playback));
        }
    }
    if want_mic && want_playback {
        for &source in &sources {
            if let Some(backend) = open(true, false, source) {
                return Ok((backend, true, false));
            }
        }
        if let Some(backend) = open(false, true, sources[0]) {
            return Ok((backend, false, true));
        }
    }
    #[cfg(test)]
    return Ok((
        Backend::Null {
            source: sources[0],
            capture_drops: 0,
        },
        want_mic,
        want_playback,
    ));
    #[cfg(not(test))]
    Err(StateFailure::AudioUnavailable)
}

struct Actor {
    rx: mpsc::UnboundedReceiver<OboeCmd>,
    playback_rx: mpsc::Receiver<Vec<u8>>,
    playback_open: bool,
    events: mpsc::UnboundedSender<PhoneEvent>,
    shared: Arc<OboeShared>,
    backend: Option<Backend>,
    has_mic: bool,
    has_playback: bool,
    accumulated_capture_drops: u64,
    encoder: Option<Encoder>,
    mic_epoch: Option<Epoch>,
    playback_epoch: Option<Epoch>,
    installed_epoch: Option<Epoch>,
    #[cfg(test)]
    null_receiver: Option<Box<Receiver>>,
    conn: Option<quinn::Connection>,
    muted: bool,
    prefs: LocalAudioPrefs,
    pending: Vec<f32>,
    sender: MediaSender,
    fault_reported: bool,
    silenced: Arc<AtomicBool>,
    audio_gen: Arc<AtomicU64>,
    latest_audio_op: Arc<AtomicU64>,
    #[cfg(test)]
    null_phase: f32,
    #[cfg(test)]
    started_at: Instant,
}

impl Actor {
    fn report(&self, event: PhoneEvent) {
        let _ = self.events.send(event);
    }

    async fn close_backend(&mut self) {
        if let Some(backend) = self.backend.take() {
            self.accumulated_capture_drops = self
                .accumulated_capture_drops
                .saturating_add(backend.capture_drops());
            self.shared
                .capture_drops
                .store(self.accumulated_capture_drops, Ordering::Relaxed);
            self.installed_epoch = None;
            self.has_mic = false;
            self.has_playback = false;
            #[cfg(test)]
            {
                self.null_receiver = None;
            }
            let _ = tokio::task::spawn_blocking(move || drop(backend)).await;
        }
        self.pending.clear();
        self.encoder = None;
        self.mic_epoch = None;
        self.playback_epoch = None;
        self.fault_reported = false;
        self.shared.level.store(0, Ordering::Relaxed);
        self.shared.callback_frames.store(0, Ordering::Relaxed);
        *lock_unpoisoned(&self.shared.info) = None;
        *lock_unpoisoned(&self.shared.listening) = ListeningStats::default();
        while self.playback_rx.try_recv().is_ok() {}
    }

    fn audio_op_is_stale(&self, op: OpId, generation: u64) -> bool {
        op.0 < self.latest_audio_op.load(Ordering::Acquire)
            || generation != self.audio_gen.load(Ordering::Acquire)
            || self.silenced.load(Ordering::Acquire)
    }

    async fn uninstall_receiver(&mut self) {
        if self.installed_epoch.take().is_none() {
            return;
        }
        #[cfg(test)]
        {
            self.null_receiver = None;
        }
        if let Some(Backend::Real(audio)) = &mut self.backend {
            let _ = audio.listen(None);
        }
    }

    async fn install_receiver(&mut self) {
        if self.installed_epoch.is_some() || self.backend.is_none() {
            return;
        }
        let Some(epoch) = self.playback_epoch else {
            return;
        };
        let config = MediaConfig {
            stream: MediaStream::Playback,
            epoch: epoch.get(),
        };
        match Receiver::try_new(config) {
            Ok(receiver) => {
                let installed = match &mut self.backend {
                    Some(Backend::Real(audio)) => audio.listen(Some(Box::new(receiver))).is_ok(),
                    #[cfg(test)]
                    Some(Backend::Null { .. }) => {
                        self.null_receiver = Some(Box::new(receiver));
                        true
                    }
                    None => false,
                };
                if installed {
                    self.installed_epoch = Some(epoch);
                } else {
                    self.report(PhoneEvent::AudioFault {
                        direction: Stream::Playback,
                    });
                }
            }
            Err(_) => self.report(PhoneEvent::AudioFault {
                direction: Stream::Playback,
            }),
        }
    }

    async fn pump_samples(&mut self, samples: &[f32]) {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FRAME {
            let frame: Vec<f32> = self.pending.drain(..FRAME).collect();
            self.pump_frame(&frame).await;
        }
    }

    async fn pump_frame(&mut self, frame: &[f32]) {
        if self.silenced.load(Ordering::Acquire) {
            self.pending.clear();
            self.shared.level.store(0, Ordering::Relaxed);
            return;
        }
        let zeroed;
        let samples: &[f32] = if self.muted {
            zeroed = vec![0.0; frame.len()];
            &zeroed
        } else {
            frame
        };
        let sumsq: f32 = samples.iter().map(|sample| sample * sample).sum();
        let rms = (sumsq / samples.len().max(1) as f32).sqrt();
        self.shared.level.store(rms.to_bits(), Ordering::Relaxed);
        let (Some(encoder), Some(conn)) = (self.encoder.as_mut(), self.conn.as_ref()) else {
            return;
        };
        if self.mic_epoch.is_none() {
            return;
        }
        let limit = conn.max_datagram_size().unwrap_or(0).min(MAX_DATAGRAM);
        if !encoder.fits(limit) {
            self.sender.note_oversized();
            let _ = encoder.adapt(false, Instant::now());
            self.shared
                .transport_drops
                .store(self.sender.dropped(), Ordering::Relaxed);
            return;
        }
        let mut packet = [0u8; MAX_DATAGRAM];
        match encoder.encode(samples, &mut packet, limit) {
            Ok(size) => {
                let sent = self
                    .sender
                    .send(conn, &packet[..size])
                    .await
                    .unwrap_or(false);
                let _ = encoder.adapt(sent, Instant::now());
            }
            Err(_) => {
                let _ = encoder.adapt(false, Instant::now());
            }
        }
        self.shared
            .transport_drops
            .store(self.sender.dropped(), Ordering::Relaxed);
    }

    async fn drain_capture(&mut self) {
        let Some(backend) = &mut self.backend else {
            return;
        };
        let mut blocks = Vec::new();
        while let Some(captured) = backend.capture() {
            blocks.push(captured);
        }
        if self.silenced.load(Ordering::Acquire) {
            self.pending.clear();
            self.shared.level.store(0, Ordering::Relaxed);
            return;
        }
        for captured in blocks {
            if self.silenced.load(Ordering::Acquire) {
                self.pending.clear();
                self.shared.level.store(0, Ordering::Relaxed);
                return;
            }
            if captured.gap {
                self.pending.clear();
            }
            self.pump_samples(&captured.samples[..captured.len]).await;
        }
    }

    async fn on_tick(&mut self) {
        let mut faults = Vec::new();
        if let Some(backend) = &mut self.backend {
            backend.collect();
            if backend.fault() && !self.fault_reported {
                let info = backend.info();
                let mut matched = false;
                if info.error & 1 != 0 && self.has_mic {
                    faults.push(Stream::Mic);
                    matched = true;
                }
                if info.error & 2 != 0 && self.has_playback {
                    faults.push(Stream::Playback);
                    matched = true;
                }
                if !matched {
                    if self.has_mic {
                        faults.push(Stream::Mic);
                    }
                    if self.has_playback {
                        faults.push(Stream::Playback);
                    }
                }
                if !faults.is_empty() {
                    self.fault_reported = true;
                }
            }
            self.shared.capture_drops.store(
                self.accumulated_capture_drops
                    .saturating_add(backend.capture_drops()),
                Ordering::Relaxed,
            );
            self.shared
                .callback_frames
                .store(backend.callback_frames(), Ordering::Relaxed);
            *lock_unpoisoned(&self.shared.info) = Some(backend.info());
            #[cfg(test)]
            let listening = if matches!(backend, Backend::Null { .. }) {
                match &self.null_receiver {
                    Some(receiver) => ListeningStats {
                        buffer_ms: receiver.buffer_ms(),
                        late: receiver.late_packets(),
                        concealed: receiver.concealed_frames(),
                    },
                    None => ListeningStats::default(),
                }
            } else {
                backend.listening()
            };
            #[cfg(not(test))]
            let listening = backend.listening();
            *lock_unpoisoned(&self.shared.listening) = listening;
        }
        for direction in faults {
            self.report(PhoneEvent::AudioFault { direction });
        }
        #[cfg(test)]
        if matches!(self.backend, Some(Backend::Null { .. }))
            && self.encoder.is_some()
            && self.conn.is_some()
            && self.mic_epoch.is_some()
            && !self.silenced.load(Ordering::Acquire)
        {
            let mut frame = [0.0f32; FRAME];
            for sample in &mut frame {
                self.null_phase += std::f32::consts::TAU * 440.0 / 48_000.0;
                *sample = 0.25 * self.null_phase.sin();
            }
            self.pump_samples(&frame).await;
        }
    }

    async fn handle(&mut self, cmd: OboeCmd) -> bool {
        match cmd {
            OboeCmd::Shutdown => {
                self.close_backend().await;
                false
            }
            OboeCmd::Open {
                op,
                generation,
                want_mic,
                want_playback,
                prefs,
            } => {
                self.close_backend().await;
                if self.audio_op_is_stale(op, generation) {
                    return true;
                }
                self.prefs = prefs;
                let silenced = self.silenced.clone();
                let opened = tokio::task::spawn_blocking(move || {
                    open_and_start(prefs, want_mic, want_playback, silenced)
                })
                .await;
                match opened {
                    Ok(Ok((backend, has_mic, has_playback))) => {
                        if self.audio_op_is_stale(op, generation) {
                            let _ = tokio::task::spawn_blocking(move || drop(backend)).await;
                            return true;
                        }
                        self.backend = Some(backend);
                        self.has_mic = has_mic;
                        self.has_playback = has_playback;
                        self.fault_reported = false;
                        self.install_receiver().await;
                        #[cfg(test)]
                        self.shared.audio_opens.fetch_add(1, Ordering::Relaxed);
                        self.report(PhoneEvent::AudioOpened {
                            op,
                            has_mic,
                            has_playback,
                        });
                    }
                    Ok(Err(failure)) => {
                        self.report(PhoneEvent::AudioOpenFailed { op, failure });
                    }
                    Err(_) => {
                        self.report(PhoneEvent::AudioOpenFailed {
                            op,
                            failure: StateFailure::AudioUnavailable,
                        });
                    }
                }
                true
            }
            OboeCmd::Close { op } => {
                self.close_backend().await;
                self.report(PhoneEvent::AudioClosed { op });
                true
            }
            OboeCmd::SetGain(gain) => {
                self.prefs.playback_gain = gain;
                if let Some(backend) = &self.backend {
                    backend.set_gain(gain);
                }
                true
            }
            OboeCmd::SetMuted(muted) => {
                self.muted = muted;
                if muted {
                    self.shared.level.store(0, Ordering::Relaxed);
                }
                true
            }
            OboeCmd::SetStreams { conn, running } => {
                self.conn = conn;
                if running.mic != self.mic_epoch {
                    self.mic_epoch = running.mic;
                    self.pending.clear();
                    self.encoder = match running.mic {
                        Some(epoch) => Encoder::try_new(MediaConfig {
                            stream: MediaStream::Mic,
                            epoch: epoch.get(),
                        })
                        .ok(),
                        None => None,
                    };
                    if running.mic.is_none() {
                        self.shared.level.store(0, Ordering::Relaxed);
                    }
                }
                if running.playback != self.playback_epoch {
                    self.playback_epoch = running.playback;
                    self.uninstall_receiver().await;
                    self.install_receiver().await;
                }
                true
            }
        }
    }

    fn push_playback(&mut self, bytes: &[u8]) {
        match &mut self.backend {
            Some(Backend::Real(audio)) => audio.push_packet(bytes),
            #[cfg(test)]
            Some(Backend::Null { .. }) => {
                if let Some(receiver) = &mut self.null_receiver {
                    let now = self.started_at.elapsed().as_secs_f64();
                    let _ = receiver.push(bytes, now);
                }
            }
            None => {}
        }
    }

    async fn run(mut self) {
        let mut tick = tokio::time::interval(Duration::from_millis(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                cmd = self.rx.recv() => {
                    match cmd {
                        Some(cmd) => {
                            if !self.handle(cmd).await {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                _ = tick.tick() => {
                    for _ in 0..16 {
                        match self.playback_rx.try_recv() {
                            Ok(bytes) => self.push_playback(&bytes),
                            Err(_) => break,
                        }
                    }
                    self.drain_capture().await;
                    self.on_tick().await;
                }
                packet = self.playback_rx.recv(), if self.playback_open => {
                    match packet {
                        Some(bytes) => self.push_playback(&bytes),
                        None => self.playback_open = false,
                    }
                }
            }
        }
        self.close_backend().await;
    }
}

/// Engine-side handle to the actor: command sender, shared telemetry, join.
pub struct OboeHandle {
    tx: mpsc::UnboundedSender<OboeCmd>,
    playback: mpsc::Sender<Vec<u8>>,
    pub shared: Arc<OboeShared>,
    silenced: Arc<AtomicBool>,
    audio_gen: Arc<AtomicU64>,
    latest_audio_op: Arc<AtomicU64>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl OboeHandle {
    pub fn spawn(events: mpsc::UnboundedSender<PhoneEvent>) -> Self {
        Self::spawn_with_shared(events, Arc::new(OboeShared::default()))
    }

    pub fn spawn_with_shared(
        events: mpsc::UnboundedSender<PhoneEvent>,
        shared: Arc<OboeShared>,
    ) -> Self {
        Self::spawn_with_controls(
            events,
            shared,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
        )
    }

    pub fn spawn_with_controls(
        events: mpsc::UnboundedSender<PhoneEvent>,
        shared: Arc<OboeShared>,
        silenced: Arc<AtomicBool>,
        audio_gen: Arc<AtomicU64>,
        latest_audio_op: Arc<AtomicU64>,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (playback, playback_rx) = mpsc::channel::<Vec<u8>>(64);
        let actor = Actor {
            rx,
            playback_rx,
            playback_open: true,
            events,
            shared: shared.clone(),
            backend: None,
            has_mic: false,
            has_playback: false,
            accumulated_capture_drops: 0,
            encoder: None,
            mic_epoch: None,
            playback_epoch: None,
            installed_epoch: None,
            #[cfg(test)]
            null_receiver: None,
            conn: None,
            muted: false,
            prefs: LocalAudioPrefs::default(),
            pending: Vec::new(),
            sender: MediaSender::default(),
            fault_reported: false,
            silenced: silenced.clone(),
            audio_gen: audio_gen.clone(),
            latest_audio_op: latest_audio_op.clone(),
            #[cfg(test)]
            null_phase: 0.0,
            #[cfg(test)]
            started_at: Instant::now(),
        };
        let join = tokio::spawn(actor.run());
        Self {
            tx,
            playback,
            shared,
            silenced,
            audio_gen,
            latest_audio_op,
            join: Some(join),
        }
    }

    pub fn silence_immediately(&self) {
        self.silenced.store(true, Ordering::Release);
    }

    pub fn silence_and_invalidate(&self) {
        self.silenced.store(true, Ordering::Release);
        self.audio_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_latest_op(&self, op: OpId) {
        self.latest_audio_op.fetch_max(op.0, Ordering::AcqRel);
    }

    pub fn send(&self, cmd: OboeCmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn cmd_sender(&self) -> mpsc::UnboundedSender<OboeCmd> {
        self.tx.clone()
    }

    pub fn playback_sender(&self) -> mpsc::Sender<Vec<u8>> {
        self.playback.clone()
    }

    pub async fn shutdown(&mut self) {
        self.silence_and_invalidate();
        let _ = self.tx.send(OboeCmd::Shutdown);
        if let Some(join) = self.join.take() {
            match tokio::time::timeout(Duration::from_secs(2), join).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    crate::platform::log_warning(&format!("oboe actor join failed: {error}"));
                }
                Err(_) => crate::platform::log_warning("oboe actor shutdown timed out"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_actor() -> Actor {
        let (_cmds, rx) = mpsc::unbounded_channel();
        let (_playback, playback_rx) = mpsc::channel(4);
        let (events, _events_rx) = mpsc::unbounded_channel();
        Actor {
            rx,
            playback_rx,
            playback_open: true,
            events,
            shared: Arc::new(OboeShared::default()),
            backend: None,
            has_mic: false,
            has_playback: false,
            accumulated_capture_drops: 0,
            encoder: None,
            mic_epoch: None,
            playback_epoch: None,
            installed_epoch: None,
            null_receiver: None,
            conn: None,
            muted: false,
            prefs: LocalAudioPrefs::default(),
            pending: Vec::new(),
            sender: MediaSender::default(),
            fault_reported: false,
            silenced: Arc::new(AtomicBool::new(false)),
            audio_gen: Arc::new(AtomicU64::new(0)),
            latest_audio_op: Arc::new(AtomicU64::new(0)),
            null_phase: 0.0,
            started_at: Instant::now(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_drops_stays_monotonic_across_reopen() {
        let mut actor = test_actor();
        actor.backend = Some(Backend::Null {
            source: 9,
            capture_drops: 5,
        });
        actor.on_tick().await;
        assert_eq!(actor.shared.capture_drops.load(Ordering::Relaxed), 5);
        actor.close_backend().await;
        assert_eq!(actor.shared.capture_drops.load(Ordering::Relaxed), 5);

        actor.backend = Some(Backend::Null {
            source: 9,
            capture_drops: 2,
        });
        actor.on_tick().await;
        assert_eq!(
            actor.shared.capture_drops.load(Ordering::Relaxed),
            7,
            "reopen drops add to the accumulated total"
        );
        actor.close_backend().await;

        actor.backend = Some(Backend::Null {
            source: 9,
            capture_drops: 4,
        });
        actor.on_tick().await;
        assert_eq!(actor.shared.capture_drops.load(Ordering::Relaxed), 11);
        actor.close_backend().await;

        actor.backend = Some(Backend::Null {
            source: 9,
            capture_drops: 0,
        });
        actor.on_tick().await;
        assert_eq!(
            actor.shared.capture_drops.load(Ordering::Relaxed),
            11,
            "reopen never rewinds capture drops"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn bounded_playback_packet_channel_never_starves_control_commands() {
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let mut handle = OboeHandle::spawn(events_tx);
        let playback = handle.playback_sender();
        let mut accepted = 0;
        for _ in 0..512 {
            if playback.try_send(vec![0u8; 32]).is_ok() {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 64, "playback datagrams are bounded to 64 slots");

        handle.send(OboeCmd::Open {
            op: OpId(1),
            generation: 0,
            want_mic: true,
            want_playback: true,
            prefs: LocalAudioPrefs::default(),
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let event = tokio::time::timeout_at(deadline, events_rx.recv())
                .await
                .expect("playback flood must not starve Open")
                .expect("events channel open");
            if matches!(event, PhoneEvent::AudioOpened { op: OpId(1), .. }) {
                break;
            }
        }
        handle.send(OboeCmd::Close { op: OpId(2) });
        loop {
            let event = tokio::time::timeout_at(deadline, events_rx.recv())
                .await
                .expect("playback flood must not starve Close")
                .expect("events channel open");
            if matches!(event, PhoneEvent::AudioClosed { op: OpId(2) }) {
                break;
            }
        }
        handle.shutdown().await;
    }

    #[test]
    fn capture_sources_fallback_chain_matches_raw_and_explicit_modes() {
        let raw = LocalAudioPrefs {
            source: 0,
            raw_supported: true,
            ..LocalAudioPrefs::default()
        };
        assert_eq!(capture_sources(&raw), vec![9, 6, 1]);
        let normal = LocalAudioPrefs {
            source: 0,
            raw_supported: false,
            ..LocalAudioPrefs::default()
        };
        assert_eq!(capture_sources(&normal), vec![6, 1]);
        let explicit = LocalAudioPrefs {
            source: 4,
            raw_supported: true,
            ..LocalAudioPrefs::default()
        };
        assert_eq!(capture_sources(&explicit), vec![4]);
    }

    #[test]
    fn mic_only_fallback_tries_second_source_when_first_fails() {
        let prefs = LocalAudioPrefs {
            source: 0,
            raw_supported: true,
            ..LocalAudioPrefs::default()
        };
        let mut attempts = Vec::new();
        let (backend, has_mic, has_playback) =
            open_and_start_with(prefs, true, true, |mic, playback, source| {
                attempts.push((mic, playback, source));
                if mic && playback {
                    None
                } else if mic && source == 6 {
                    Some(Backend::Null {
                        source,
                        capture_drops: 0,
                    })
                } else {
                    None
                }
            })
            .expect("mic-only fallback opens");
        assert_eq!(
            attempts,
            vec![
                (true, true, 9),
                (true, true, 6),
                (true, true, 1),
                (true, false, 9),
                (true, false, 6),
            ]
        );
        assert!(has_mic);
        assert!(!has_playback);
        match backend {
            Backend::Null { source, .. } => assert_eq!(source, 6),
            Backend::Real(_) => panic!("test opener must return the null backend"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn silenced_actor_drops_buffered_capture_and_pending_samples_without_sending() {
        let mut actor = test_actor();
        actor.silenced.store(true, Ordering::Release);
        actor.pending = vec![1.0; 32];
        actor
            .shared
            .level
            .store(0.5f32.to_bits(), Ordering::Relaxed);
        let before = actor.shared.transport_drops.load(Ordering::Relaxed);
        actor.pump_samples(&[0.8f32; FRAME]).await;
        assert!(
            actor.pending.is_empty(),
            "pending residual samples must be dropped"
        );
        assert_eq!(actor.shared.level.load(Ordering::Relaxed), 0);
        assert_eq!(actor.shared.transport_drops.load(Ordering::Relaxed), before);
        actor
            .shared
            .level
            .store(0.25f32.to_bits(), Ordering::Relaxed);
        actor.pump_frame(&[0.8f32; FRAME]).await;
        assert_eq!(actor.shared.level.load(Ordering::Relaxed), 0);
        assert_eq!(actor.shared.transport_drops.load(Ordering::Relaxed), before);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn close_backend_clears_shared_info_listening_callback_frames_and_level() {
        let mut actor = test_actor();
        actor.backend = Some(Backend::Null {
            source: 9,
            capture_drops: 1,
        });
        *lock_unpoisoned(&actor.shared.info) = Some(AudioInfo {
            source: 9,
            ..AudioInfo::default()
        });
        *lock_unpoisoned(&actor.shared.listening) = ListeningStats {
            buffer_ms: 20.0,
            late: 3,
            concealed: 4,
        };
        actor.shared.callback_frames.store(77, Ordering::Relaxed);
        actor
            .shared
            .level
            .store(0.25f32.to_bits(), Ordering::Relaxed);
        actor.encoder = Encoder::try_new(MediaConfig {
            stream: MediaStream::Mic,
            epoch: Epoch::new(1).unwrap().get(),
        })
        .ok();
        actor.mic_epoch = Some(Epoch::new(1).unwrap());
        actor.playback_epoch = Some(Epoch::new(2).unwrap());
        actor.fault_reported = true;
        actor.pending = vec![1.0; 4];
        actor.close_backend().await;
        assert!(lock_unpoisoned(&actor.shared.info).is_none());
        assert_eq!(
            *lock_unpoisoned(&actor.shared.listening),
            ListeningStats::default()
        );
        assert_eq!(actor.shared.callback_frames.load(Ordering::Relaxed), 0);
        assert_eq!(actor.shared.level.load(Ordering::Relaxed), 0);
        assert!(actor.pending.is_empty());
        assert!(actor.encoder.is_none());
        assert!(actor.mic_epoch.is_none());
        assert!(actor.playback_epoch.is_none());
        assert!(!actor.fault_reported);
        assert_eq!(
            actor.shared.capture_drops.load(Ordering::Relaxed),
            1,
            "capture drops remain monotonic"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn queued_open_from_old_generation_does_not_clear_silenced_after_stop() {
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let silenced = Arc::new(AtomicBool::new(false));
        let audio_gen = Arc::new(AtomicU64::new(0));
        let latest_audio_op = Arc::new(AtomicU64::new(0));
        let mut handle = OboeHandle::spawn_with_controls(
            events_tx,
            Arc::new(OboeShared::default()),
            silenced.clone(),
            audio_gen,
            latest_audio_op,
        );
        handle.silence_and_invalidate();
        handle.send(OboeCmd::Open {
            op: OpId(1),
            generation: 0,
            want_mic: true,
            want_playback: false,
            prefs: LocalAudioPrefs::default(),
        });
        handle.set_latest_op(OpId(2));
        handle.send(OboeCmd::Close { op: OpId(2) });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let event = tokio::time::timeout_at(deadline, events_rx.recv())
                .await
                .expect("actor must process queued commands")
                .expect("events channel open");
            match event {
                PhoneEvent::AudioOpened { .. } => {
                    panic!("stale-generation Open must not emit AudioOpened")
                }
                PhoneEvent::AudioClosed { op: OpId(2) } => break,
                _ => {}
            }
        }
        assert!(
            silenced.load(Ordering::Acquire),
            "Open must never clear silenced"
        );
        handle.shutdown().await;
    }

    #[test]
    fn silence_immediately_flips_atomic_flag_without_actor_turn() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (playback, _playback_rx) = mpsc::channel(1);
        let silenced = Arc::new(AtomicBool::new(false));
        let handle = OboeHandle {
            tx,
            playback,
            shared: Arc::new(OboeShared::default()),
            silenced: silenced.clone(),
            audio_gen: Arc::new(AtomicU64::new(0)),
            latest_audio_op: Arc::new(AtomicU64::new(0)),
            join: None,
        };
        assert!(!silenced.load(Ordering::Acquire));
        handle.silence_immediately();
        assert!(silenced.load(Ordering::Acquire));
        assert!(handle.silenced.load(Ordering::Acquire));
    }
}
