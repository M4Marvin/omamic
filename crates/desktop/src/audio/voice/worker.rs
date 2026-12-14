use super::suppression;
use crate::log::warning;
use nnnoiseless::DenoiseState;
use omamic_core::protocol::{FRAME, Suppression, VoiceSettings};
use omamic_core::wake::{Wake, WakeListener};
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};

pub(super) type Result<T> = std::result::Result<T, String>;

const _: () = assert!(
    omamic_core::pcm::RATE == 48_000,
    "the time constants and filters below are designed at 48 kHz"
);

const LEVEL_RELEASE_FRAMES: u16 = (0.200 * 48000.0 / FRAME as f64) as u16;
/// Below the voice, where handling, wind and room rumble live.
pub(super) const HIGH_PASS_HZ: f64 = 80.0;
const COMPRESSOR_THRESHOLD_DB: f32 = -10.0;
const COMPRESSOR_RATIO: f32 = 2.5;
const COMPRESSOR_KNEE_DB: f32 = 6.0;
// One-pole time constants at 48 kHz: a 10 ms RMS window, then 5 ms attack
// and 150 ms release on the gain.
const COMPRESSOR_WINDOW: f32 = 1.0 / 480.0;
const COMPRESSOR_ATTACK: f32 = 1.0 / 720.0; // 15 ms
const COMPRESSOR_RELEASE: f32 = 1.0 / 7200.0;
const EXPANDER_FLOOR: f32 = 0.1259; // -18 dB
const EXPANDER_HOLD_FRAMES: u8 = 12; // 120 ms

/// Bounded RMS level adaptation, a compressor for what it is too slow to
/// follow, and a sample-peak envelope limiter. Gain rises slowly on periodic
/// voiced input; non-voiced noise cannot pump it, and the compressor only
/// lowers loud passages.
#[derive(Clone, Copy)]
struct Level {
    automatic: bool,
    gain_db: f32,
    power: f32,
    compressor: f32,
    limiter: f32,
    inactive_frames: u16,
}
impl Level {
    fn new(automatic: bool) -> Self {
        Self {
            automatic,
            gain_db: 0.0,
            power: 0.0,
            compressor: 1.0,
            limiter: 1.0,
            inactive_frames: 0,
        }
    }
    fn process(&mut self, samples: &mut [f32; FRAME], voiced: bool) {
        let rms = (samples.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        let speech = self.automatic && rms > 0.001 && voiced;
        if self.automatic && speech {
            self.inactive_frames = 0;
            let target = (-16.0 - 20.0 * rms.log10()).clamp(0.0, 18.0);
            // 3 dB/s increase, 12 dB/s decrease, at 100 blocks per second.
            self.gain_db += (target - self.gain_db).clamp(-0.12, 0.03);
        } else if self.automatic {
            self.inactive_frames = self.inactive_frames.saturating_add(1);
            if rms > 0.01 {
                let target = (-16.0 - 20.0 * rms.log10()).clamp(0.0, 18.0);
                self.gain_db += (target - self.gain_db).clamp(-0.12, 0.0);
            }
            if self.inactive_frames >= LEVEL_RELEASE_FRAMES {
                self.gain_db += (-self.gain_db).clamp(-0.06, 0.06);
            }
        }
        if !self.automatic {
            self.inactive_frames = 0;
            self.gain_db += (-self.gain_db).clamp(-0.3, 0.3);
        }
        let gain = 10f32.powf(self.gain_db / 20.0);
        for sample in samples {
            let x = *sample * gain;
            self.power += (x * x - self.power) * COMPRESSOR_WINDOW;
            let target = if self.automatic {
                compression(self.power)
            } else {
                1.0
            };
            let rate = if target < self.compressor {
                COMPRESSOR_ATTACK
            } else {
                COMPRESSOR_RELEASE
            };
            self.compressor += (target - self.compressor) * rate;
            let x = x * self.compressor;
            let required = (0.891 / x.abs().max(0.891)).min(1.0); // -1 dBFS ceiling
            self.limiter = required.min(self.limiter + (1.0 - self.limiter) * 0.0002);
            *sample = x * self.limiter;
        }
    }
}

/// Downward gain for an RMS power, on a soft knee.
fn compression(power: f32) -> f32 {
    let over = 10.0 * power.max(1e-12).log10() - COMPRESSOR_THRESHOLD_DB;
    let half = COMPRESSOR_KNEE_DB / 2.0;
    let slope = 1.0 - 1.0 / COMPRESSOR_RATIO;
    if over <= -half {
        return 1.0;
    }
    let reduction = if over < half {
        slope * (over + half).powi(2) / (2.0 * COMPRESSOR_KNEE_DB)
    } else {
        slope * over
    };
    10f32.powf(-reduction / 20.0)
}

/// VAD-driven downward expander: opens on voice activity, holds briefly so
/// word tails survive, then settles at an -18 dB floor (natural room tone,
/// no dead-air pumping). Output is delayed one frame so the gain move for a
/// new onset lands on the *previous* frame's audio, not mid-word.
struct Expander {
    previous: [f32; FRAME],
    ready: bool,
    open: bool,
    gain: f32,
    hold: u8,
}
impl Default for Expander {
    fn default() -> Self {
        Self {
            previous: [0.0; FRAME],
            ready: false,
            open: false,
            gain: EXPANDER_FLOOR,
            hold: 0,
        }
    }
}
impl Expander {
    /// Returns whether speech is considered active after this frame.
    fn process(&mut self, samples: &mut [f32; FRAME], vad: f32, enabled: bool) -> bool {
        if !enabled {
            *self = Self::default();
            return true;
        }
        if vad >= 0.55 {
            self.open = true;
            self.hold = EXPANDER_HOLD_FRAMES;
        } else if vad <= 0.30 && self.open {
            self.hold = self.hold.saturating_sub(1);
            self.open = self.hold != 0;
        }
        let current = *samples;
        if self.ready {
            *samples = self.previous;
        } else {
            samples.fill(0.0);
        }
        self.previous = current;
        self.ready = true;
        let release = EXPANDER_FLOOR.powf(1.0 / (0.200 * 48_000.0));
        for sample in samples.iter_mut() {
            if self.open {
                self.gain += (1.0 - self.gain) * (1.0 / 240.0);
            } else {
                self.gain = (self.gain * release).max(EXPANDER_FLOOR);
            }
            *sample *= self.gain;
        }
        self.open
    }
}
pub(super) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}
// W3C Audio EQ Cookbook designs at 48 kHz, Q = S = 1/sqrt(2).
impl Biquad {
    fn normalized(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b: b.map(|b| b / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [0.0; 2],
        }
    }
    fn omega(hz: f64) -> (f64, f64) {
        let omega = std::f64::consts::TAU * hz / 48000.0;
        (omega.cos(), omega.sin() / std::f64::consts::SQRT_2)
    }
    pub(super) fn high_pass(hz: f64) -> Self {
        let (cos, alpha) = Self::omega(hz);
        Self::normalized(
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
            [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
        )
    }
    fn peak(hz: f64, db: i8) -> Self {
        let a = 10f64.powf(f64::from(db) / 40.0);
        let (cos, alpha) = Self::omega(hz);
        Self::normalized(
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        )
    }
    fn low_shelf(hz: f64, db: i8) -> Self {
        let a = 10f64.powf(f64::from(db) / 40.0);
        let (cos, alpha) = Self::omega(hz);
        let k = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            [
                a * ((a + 1.0) - (a - 1.0) * cos + k),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - k),
            ],
            [
                (a + 1.0) + (a - 1.0) * cos + k,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - k,
            ],
        )
    }
    fn high_shelf(hz: f64, db: i8) -> Self {
        let a = 10f64.powf(f64::from(db) / 40.0);
        let (cos, alpha) = Self::omega(hz);
        let k = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            [
                a * ((a + 1.0) + (a - 1.0) * cos + k),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - k),
            ],
            [
                (a + 1.0) - (a - 1.0) * cos + k,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - k,
            ],
        )
    }
    pub(super) fn process(&mut self, input: f32) -> f32 {
        let x = f64::from(input);
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y as f32
    }
}

pub(super) struct Effects {
    high_pass: Biquad,
    eq: [Biquad; 3],
    level: Level,
    expander: Expander,
    /// RNNoise used only for its voice-activity probability when the active
    /// denoiser is not RNNoise itself.
    vad_state: Box<DenoiseState<'static>>,
    settings: VoiceSettings,
    eq_target: [Biquad; 3],
    settling: usize,
}
fn equalizer(db: [i8; 3]) -> [Biquad; 3] {
    [
        Biquad::low_shelf(200.0, db[0]),
        Biquad::peak(1200.0, db[1]),
        Biquad::high_shelf(5000.0, db[2]),
    ]
}
impl Effects {
    fn configure(&mut self, settings: VoiceSettings) {
        if settings.eq_db != self.settings.eq_db {
            self.eq_target = equalizer(settings.eq_db);
            self.settling = 2400; // 50 ms coefficient ramp; retain delay state.
        }
        self.level.automatic = settings.voice_chain.auto_leveling;
        self.settings = settings;
    }
    fn reset(&mut self, settings: VoiceSettings) {
        self.settings = settings;
        self.settling = 0;
        self.high_pass = Biquad::high_pass(HIGH_PASS_HZ);
        self.eq_target = equalizer(settings.eq_db);
        self.eq = equalizer(settings.eq_db);
        self.level = Level::new(settings.voice_chain.auto_leveling);
        self.expander = Expander::default();
        self.vad_state = DenoiseState::new();
    }
    fn try_new(settings: VoiceSettings) -> Self {
        Self {
            settings,
            settling: 0,
            high_pass: Biquad::high_pass(HIGH_PASS_HZ),
            eq_target: equalizer(settings.eq_db),
            eq: equalizer(settings.eq_db),
            level: Level::new(settings.voice_chain.auto_leveling),
            expander: Expander::default(),
            vad_state: DenoiseState::new(),
        }
    }
    fn process_with(
        &mut self,
        samples: &mut [f32; FRAME],
        noise: impl FnOnce(&mut [f32; FRAME]) -> Result<f32>,
    ) -> Result<()> {
        if samples.iter().any(|s| !s.is_finite() || s.abs() > 16.0) {
            return Err("Invalid microphone PCM".into());
        }
        if !self.settings.enabled() && self.settling == 0 && self.level.gain_db == 0.0 {
            self.high_pass.z = [0.0; 2];
            return Ok(());
        }
        if self.settings.voice_chain.high_pass {
            for sample in samples.iter_mut() {
                *sample = self.high_pass.process(*sample);
            }
        }
        let input = *samples;
        let denoiser_vad = noise(samples)?;
        if self.settling == 0 && self.settings.eq_db == [0; 3] {
            self.eq.iter_mut().for_each(|filter| filter.z = [0.0; 2]);
        } else {
            for sample in samples.iter_mut() {
                if self.settling > 0 {
                    for (filter, target) in self.eq.iter_mut().zip(&self.eq_target) {
                        for (value, goal) in filter.b.iter_mut().zip(target.b) {
                            *value += (goal - *value) / self.settling as f64;
                        }
                        for (value, goal) in filter.a.iter_mut().zip(target.a) {
                            *value += (goal - *value) / self.settling as f64;
                        }
                    }
                    self.settling -= 1;
                }
                for filter in &mut self.eq {
                    *sample = filter.process(*sample);
                }
            }
        }
        let vad = if self.settings.suppression == Suppression::Rnnoise {
            denoiser_vad
        } else if self.settings.voice_chain.voice_gate_expander {
            let scaled = input.map(|sample| sample * 32768.0);
            let mut scratch = [0.0; FRAME];
            self.vad_state.process_frame(&mut scratch, &scaled)
        } else {
            0.0
        };
        let open =
            self.expander
                .process(samples, vad, self.settings.voice_chain.voice_gate_expander);
        self.level.process(
            samples,
            !self.settings.voice_chain.voice_gate_expander || open,
        );
        if samples.iter().any(|s| !s.is_finite()) {
            return Err("Voice processor produced invalid PCM".into());
        }
        for sample in samples {
            *sample = sample.clamp(-1.0, 1.0);
        }
        Ok(())
    }
}
/// Full pipeline used only by the background denoiser thread.
pub(super) struct Pipeline {
    effects: Effects,
    noise: suppression::Processor,
}
impl std::ops::Deref for Pipeline {
    type Target = Effects;
    fn deref(&self) -> &Self::Target {
        &self.effects
    }
}
impl std::ops::DerefMut for Pipeline {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.effects
    }
}
impl Pipeline {
    pub(super) fn try_new(settings: VoiceSettings) -> Result<Self> {
        Ok(Self {
            effects: Effects::try_new(settings),
            noise: suppression::Processor::try_new(settings.suppression, settings.level)?,
        })
    }
    pub(super) fn reset(&mut self, settings: VoiceSettings) -> Result<()> {
        self.effects.reset(settings);
        self.noise.reset(settings.suppression, settings.level)
    }
    pub(super) fn configure(&mut self, settings: VoiceSettings) {
        self.effects.configure(settings);
        self.noise.set_level(settings.level);
    }
    pub(super) fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        let effects = &mut self.effects;
        let noise = &mut self.noise;
        effects.process_with(samples, |samples| noise.process(samples))
    }
}

/// Send pipeline kept directly on the decode task. It has no thread-affine
/// Tract state, so non-DFN effects never cross a thread boundary.
struct InlinePipeline {
    effects: Effects,
    noise: suppression::InlineProcessor,
}
impl std::ops::Deref for InlinePipeline {
    type Target = Effects;
    fn deref(&self) -> &Self::Target {
        &self.effects
    }
}
impl std::ops::DerefMut for InlinePipeline {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.effects
    }
}
impl InlinePipeline {
    fn try_new(settings: VoiceSettings) -> Result<Self> {
        Ok(Self {
            effects: Effects::try_new(settings),
            noise: suppression::InlineProcessor::try_new(settings.suppression)?,
        })
    }
    fn reset(&mut self, settings: VoiceSettings) -> Result<()> {
        self.effects.reset(settings);
        self.noise.reset(settings.suppression)
    }
    fn configure(&mut self, settings: VoiceSettings) {
        self.effects.configure(settings);
        self.noise.set_level(settings.level);
    }
    fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        let effects = &mut self.effects;
        let noise = &mut self.noise;
        effects.process_with(samples, |samples| noise.process(samples))
    }
}

struct Job {
    settings: VoiceSettings,
    generation: u64,
    seq: u64,
    at: Instant,
    samples: [f32; FRAME],
}
#[derive(Clone)]
struct Reply {
    generation: u64,
    seq: u64,
    result: Result<([f32; FRAME], Level)>,
}

/// The pipeline on its own thread, and what it knows about the jobs so far.
struct Voice {
    pipeline: Pipeline,
    generation: u64,
    /// When replayed history warmed the pipeline; cleared by the first job.
    warmed_at: Option<Instant>,
}

fn warm_voice(
    settings: VoiceSettings,
    history: VecDeque<[f32; FRAME]>,
    previous_level: Option<(f32, f32)>,
    passthrough: bool,
) -> Result<Voice> {
    #[cfg(not(test))]
    let _ = passthrough;
    #[cfg(test)]
    if passthrough {
        // Test-only passthrough noise processor inside the real
        // background thread: exact sample passthrough with no model
        // cost, so wakeup behavior is exercised deterministically.
        let warmed_at = (!history.is_empty()).then(Instant::now);
        let mut pipeline = Pipeline {
            effects: Effects::try_new(settings),
            noise: suppression::Processor::None,
        };
        for mut frame in history {
            pipeline.process(&mut frame)?;
        }
        if let Some((gain_db, limiter)) = previous_level {
            pipeline.level.gain_db = gain_db;
            pipeline.level.limiter = limiter;
        }
        return Ok(Voice {
            pipeline,
            generation: 0,
            warmed_at,
        });
    }
    Voice::warm(settings, history, previous_level)
}

impl Voice {
    fn warm(
        settings: VoiceSettings,
        history: VecDeque<[f32; FRAME]>,
        previous_level: Option<(f32, f32)>,
    ) -> Result<Self> {
        let warmed_at = (!history.is_empty()).then(Instant::now);
        let mut pipeline = Pipeline::try_new(settings)?;
        for mut frame in history {
            pipeline.process(&mut frame)?;
        }
        if let Some((gain_db, limiter)) = previous_level {
            pipeline.level.gain_db = gain_db;
            pipeline.level.limiter = limiter;
        }
        Ok(Self {
            pipeline,
            generation: 0,
            warmed_at,
        })
    }

    /// Processes the job's samples in place. History older than one frame
    /// period no longer continues the stream, so it is dropped but the level
    /// it reached is kept.
    fn answer(&mut self, job: &mut Job) -> Result<Level> {
        let obsolete_history = self
            .warmed_at
            .take()
            .is_some_and(|at| job.at.saturating_duration_since(at) > Duration::from_millis(20));
        let mut started = job.at;
        if job.generation != self.generation {
            self.pipeline.reset(job.settings)?;
            self.generation = job.generation;
            started = Instant::now();
        } else if obsolete_history {
            let (gain_db, limiter) = (self.pipeline.level.gain_db, self.pipeline.level.limiter);
            self.pipeline.reset(job.settings)?;
            self.pipeline.level.gain_db = gain_db;
            self.pipeline.level.limiter = limiter;
            started = Instant::now();
        }
        if started.elapsed() > Duration::from_millis(20) {
            return Err("Voice processing deadline missed".into());
        }
        self.pipeline.configure(job.settings);
        self.pipeline.process(&mut job.samples)?;
        Ok(self.pipeline.level)
    }
}

const VOICE_RING: usize = 8;

struct Background {
    input: rtrb::Producer<Job>,
    output: rtrb::Consumer<Reply>,
    thread: Option<thread::JoinHandle<()>>,
    /// Caller-to-thread wake (job pushed / stopping): the worker
    /// thread's listener waits on this.
    job_wake: Wake,
    /// Thread-to-caller wake (reply pushed): the caller's listener in
    /// process_background waits on this. Never shared with job_wake,
    /// so a reply wakeup can never be stolen by the job wait (H5).
    reply_wake: Wake,
    desired_generation: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}
impl Background {
    fn alive(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }
}

enum Engine {
    Inline(Box<InlinePipeline>),
    Background(Background),
}

pub struct Worker {
    settings: VoiceSettings,
    history: VecDeque<[f32; FRAME]>,
    engine: Engine,
    generation: u64,
    /// Generation last applied to the inline pipeline.
    applied_generation: u64,
    /// Generation of the last background reply; drives the reset grace.
    last_reply_generation: u64,
    /// Monotonic per-job sequence; a reply is only ever accepted for the
    /// exact (generation, seq) that was submitted, so a timed-out frame's
    /// late reply can never be misattributed to the next frame.
    next_seq: u64,
    disabled: bool,
    retry_at: Instant,
    retry_attempt: u32,
    restarting: Option<tokio::task::JoinHandle<Result<Worker>>>,
    level: Option<Level>,
    last_output: Option<f32>,
    transition: bool,
    warmed_at: Option<Instant>,
    wake_listener: Option<WakeListener>,
}
impl Worker {
    /// Call from spawn_blocking before acknowledging a new microphone epoch.
    pub fn try_new(settings: VoiceSettings) -> Result<Self> {
        Self::warm(settings, VecDeque::new(), None)
    }
    pub fn runtime(&self) -> omamic_core::protocol::VoiceRuntime {
        use omamic_core::protocol::VoiceRuntime;
        if !self.settings.enabled() {
            VoiceRuntime::Off
        } else if self.disabled && self.restarting.is_some() {
            VoiceRuntime::Recovering
        } else if self.disabled {
            VoiceRuntime::Bypassed
        } else {
            VoiceRuntime::Active
        }
    }
    pub fn transition_from(&mut self, previous: &Self) {
        self.last_output = previous.last_output;
        self.transition = true;
    }
    fn finish(&mut self, samples: &mut [f32; FRAME]) {
        if self.transition
            && let Some(previous) = self.last_output
        {
            for (i, sample) in samples[..240].iter_mut().enumerate() {
                let amount = (i + 1) as f32 / 240.0;
                *sample = previous * (1.0 - amount) + *sample * amount;
            }
        }
        self.last_output = Some(samples[FRAME - 1]);
        self.transition = false;
    }
    pub fn level(&self) -> Option<(f32, f32)> {
        self.level.map(|level| (level.gain_db, level.limiter))
    }
    pub fn warm(
        settings: VoiceSettings,
        history: VecDeque<[f32; FRAME]>,
        previous_level: Option<(f32, f32)>,
    ) -> Result<Self> {
        let retained_history = history.clone();
        let warmed_at = (!history.is_empty()).then(Instant::now);
        if suppression::is_background(settings.suppression) {
            return Self::warm_background(
                settings,
                history,
                previous_level,
                retained_history,
                false,
            );
        }
        let mut pipeline = InlinePipeline::try_new(settings)?;
        for mut frame in history {
            pipeline.process(&mut frame)?;
        }
        if let Some((gain_db, limiter)) = previous_level {
            pipeline.level.gain_db = gain_db;
            pipeline.level.limiter = limiter;
        }
        Ok(Self {
            settings,
            history: retained_history,
            engine: Engine::Inline(Box::new(pipeline)),
            generation: 0,
            applied_generation: 0,
            last_reply_generation: 0,
            next_seq: 0,
            disabled: false,
            retry_at: Instant::now(),
            retry_attempt: 0,
            restarting: None,
            last_output: None,
            transition: false,
            level: previous_level.map(|(gain_db, limiter)| Level {
                automatic: settings.voice_chain.auto_leveling,
                gain_db,
                power: 0.0,
                compressor: 1.0,
                limiter,
                inactive_frames: 0,
            }),
            warmed_at,
            wake_listener: None,
        })
    }
    fn warm_background(
        settings: VoiceSettings,
        history: VecDeque<[f32; FRAME]>,
        previous_level: Option<(f32, f32)>,
        retained_history: VecDeque<[f32; FRAME]>,
        passthrough: bool,
    ) -> Result<Self> {
        let (input_tx, mut input_rx) = rtrb::RingBuffer::<Job>::new(VOICE_RING);
        let (mut output_tx, output_rx) = rtrb::RingBuffer::<Reply>::new(VOICE_RING);
        let job_wake = Wake::try_new().map_err(|error| error.to_string())?;
        let reply_wake = Wake::try_new().map_err(|error| error.to_string())?;
        let desired_generation = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_generation = desired_generation.clone();
        let thread_stop = stop.clone();
        let thread_job_wake = job_wake.clone();
        let thread_reply_wake = reply_wake.clone();
        let (ready, initialized) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("omamic-voice".into())
            .spawn(move || {
                // Tract owns thread-local inference state. Build and use it on
                // this worker rather than asserting Send for upstream objects.
                let mut voice = match warm_voice(settings, history, previous_level, passthrough) {
                    Ok(voice) => voice,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        return;
                    }
                };
                let listener =
                    match runtime.block_on(async { WakeListener::try_new(thread_job_wake) }) {
                        Ok(listener) => listener,
                        Err(error) => {
                            let _ = ready.send(Err(error.to_string()));
                            return;
                        }
                    };
                if ready.send(Ok::<(), String>(())).is_err() {
                    return;
                }
                let result = runtime.block_on(async move {
                    loop {
                        while let Ok(mut job) = input_rx.pop() {
                            if job.generation != thread_generation.load(Ordering::Acquire) {
                                continue;
                            }
                            let result = voice.answer(&mut job).map(|level| (job.samples, level));
                            let reply = Reply {
                                generation: job.generation,
                                seq: job.seq,
                                result,
                            };
                            if output_tx.push(reply.clone()).is_err() {
                                // The reply ring is full; drop this stale result.
                                let _ = reply;
                            } else {
                                thread_reply_wake.signal();
                            }
                        }
                        if thread_stop.load(Ordering::Acquire) {
                            break;
                        }
                        listener.wait().await?;
                    }
                    Ok::<(), std::io::Error>(())
                });
                if let Err(error) = result {
                    warning!("voice worker stopped: {error}");
                }
            })
            .map_err(|error| error.to_string())?;
        initialized.recv().map_err(|error| error.to_string())??;
        Ok(Self {
            settings,
            history: retained_history,
            engine: Engine::Background(Background {
                input: input_tx,
                output: output_rx,
                thread: Some(thread),
                job_wake,
                reply_wake,
                desired_generation,
                stop,
            }),
            generation: 0,
            applied_generation: 0,
            last_reply_generation: 0,
            next_seq: 0,
            disabled: false,
            retry_at: Instant::now(),
            retry_attempt: 0,
            restarting: None,
            last_output: None,
            transition: false,
            level: previous_level.map(|(gain_db, limiter)| Level {
                automatic: settings.voice_chain.auto_leveling,
                gain_db,
                power: 0.0,
                compressor: 1.0,
                limiter,
                inactive_frames: 0,
            }),
            warmed_at: None,
            wake_listener: None,
        })
    }
    /// Test-only: a real background thread running the passthrough
    /// pipeline (no model cost), exercising the actual job/reply wake
    /// plumbing end to end.
    #[cfg(test)]
    fn new_background_for_test(settings: VoiceSettings) -> Result<Self> {
        Self::warm_background(settings, VecDeque::new(), None, VecDeque::new(), true)
    }

    pub fn is_background(&self) -> bool {
        matches!(self.engine, Engine::Background(_))
    }
    pub fn reset(&mut self) -> Result<()> {
        self.history.clear();
        self.level = None;
        self.last_output = None;
        self.transition = false;
        self.warmed_at = None;
        if let Some(restarting) = self.restarting.take() {
            restarting.abort();
            self.back_off();
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("Voice generation exhausted")?;
        self.publish_generation();
        if let Engine::Background(background) = &mut self.engine {
            while background.output.pop().is_ok() {}
        }
        Ok(())
    }
    pub async fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        if samples.iter().any(|x| !x.is_finite() || x.abs() > 16.0) {
            samples.fill(0.0);
            self.reset()?;
            return Ok(());
        }
        // With every effect off, keep the PCM on this task. No worker or
        // lookahead is needed when the signal is an exact bypass.
        if !self.settings.enabled() {
            self.remember(samples);
            self.finish(samples);
            return Ok(());
        }
        if self.disabled {
            if let Some(task) = self.restarting.take_if(|task| task.is_finished()) {
                if let Ok(Ok(mut next)) = task.await {
                    next.transition_from(self);
                    next.history = self.history.clone();
                    let old = std::mem::replace(self, next);
                    tokio::task::spawn_blocking(move || drop(old));
                } else {
                    self.back_off();
                }
            }
            if self.restarting.is_none() && Instant::now() >= self.retry_at && self.alive() {
                self.disabled = false;
                self.advance_generation();
            }
            if self.disabled {
                self.remember(samples);
                if self.restarting.is_none() && Instant::now() >= self.retry_at {
                    let settings = self.settings;
                    let history = self.history.clone();
                    let level = self.level();
                    self.restarting = Some(tokio::task::spawn_blocking(move || {
                        Worker::warm(settings, history, level)
                    }));
                }
                self.finish(samples);
                return Ok(());
            }
        }
        let dry = *samples;
        let result = if self.is_background() {
            self.process_background(samples).await
        } else {
            self.process_inline(samples)
        };
        if let Err(error) = result {
            warning!("voice processing bypassed ({error}); retrying automatically");
            *samples = dry;
            self.disabled = true;
            self.transition = true;
            self.back_off();
        } else if self.retry_attempt > 0 && self.retry_at.elapsed() > Duration::from_secs(30) {
            self.retry_attempt = 0;
        }
        self.finish(samples);
        Ok(())
    }
    fn process_inline(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        let at = Instant::now();
        self.remember(samples);
        let obsolete_history = self
            .warmed_at
            .take()
            .is_some_and(|warmed| at.saturating_duration_since(warmed) > Duration::from_millis(20));
        let settings = self.settings;
        let generation = self.generation;
        let Engine::Inline(pipeline) = &mut self.engine else {
            return Err("inline voice state".into());
        };
        let mut started = at;
        if self.applied_generation != generation {
            pipeline.reset(settings)?;
            self.applied_generation = generation;
            started = Instant::now();
        } else if obsolete_history {
            let (gain_db, limiter) = (pipeline.level.gain_db, pipeline.level.limiter);
            pipeline.reset(settings)?;
            pipeline.level.gain_db = gain_db;
            pipeline.level.limiter = limiter;
            started = Instant::now();
        }
        if started.elapsed() > Duration::from_millis(20) {
            return Err("Voice processing deadline missed".into());
        }
        pipeline.configure(settings);
        pipeline.process(samples)?;
        self.level = Some(pipeline.level);
        Ok(())
    }
    async fn process_background(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        let at = Instant::now();
        self.remember(samples);
        if self.wake_listener.is_none() {
            let wake = match &self.engine {
                Engine::Background(background) => background.reply_wake.clone(),
                Engine::Inline(_) => return Err("background voice state".into()),
            };
            self.wake_listener =
                Some(WakeListener::try_new(wake).map_err(|error| error.to_string())?);
        }
        let generation = self.generation;
        self.next_seq = self.next_seq.wrapping_add(1);
        let expected_seq = self.next_seq;
        let settings = self.settings;
        let (processed, level) = {
            let Engine::Background(background) = &mut self.engine else {
                return Err("background voice state".into());
            };
            if background
                .input
                .push(Job {
                    settings,
                    generation,
                    seq: expected_seq,
                    at,
                    samples: *samples,
                })
                .is_err()
            {
                return Err("Voice worker overloaded or stopped".into());
            }
            background.job_wake.signal();
            // Generation-change frames pay a one-shot model reset on the
            // worker thread; the first reply of a new generation gets a
            // grace allowance instead of counting reset time as inference.
            let allowance = if generation != self.last_reply_generation {
                Duration::from_millis(60)
            } else {
                Duration::from_millis(20)
            };
            let deadline = tokio::time::Instant::now() + allowance;
            loop {
                match background.output.pop() {
                    Ok(reply) if reply.generation == generation && reply.seq == expected_seq => {
                        let (processed, level) = reply.result?;
                        self.last_reply_generation = generation;
                        break (processed, level);
                    }
                    // Stale reply from a timed-out frame or an old
                    // generation: discard it instead of returning it
                    // as this frame's processed audio.
                    Ok(reply) if reply.generation != generation || reply.seq < expected_seq => {
                        continue;
                    }
                    _ => {}
                }
                if !background.alive() {
                    return Err("Voice worker stopped".into());
                }
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                let wait = self
                    .wake_listener
                    .as_mut()
                    .ok_or("missing voice wake listener")?
                    .wait();
                match tokio::time::timeout(remaining, wait).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => return Err(error.to_string()),
                    Err(_) => {
                        // Final check: the reply may have landed right
                        // at the deadline.
                        match background.output.pop() {
                            Ok(reply)
                                if reply.generation == generation && reply.seq == expected_seq =>
                            {
                                let (processed, level) = reply.result?;
                                self.last_reply_generation = generation;
                                break (processed, level);
                            }
                            _ => return Err("Voice processing deadline missed".into()),
                        }
                    }
                }
            }
        };
        *samples = processed;
        self.level = Some(level);
        Ok(())
    }
    fn alive(&self) -> bool {
        match &self.engine {
            Engine::Inline(_) => true,
            Engine::Background(background) => background.alive(),
        }
    }
    fn publish_generation(&mut self) {
        if let Engine::Background(background) = &mut self.engine {
            background
                .desired_generation
                .store(self.generation, Ordering::Release);
        }
    }
    fn advance_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.publish_generation();
        // Drain dead replies from the prior generation so they never
        // sit in the reply ring (the seq check discards them anyway;
        // draining keeps the small ring from filling with corpses).
        if let Engine::Background(background) = &mut self.engine {
            while background.output.pop().is_ok() {}
        }
    }
    fn back_off(&mut self) {
        self.retry_at = Instant::now() + Duration::from_secs(2u64 << self.retry_attempt);
        self.retry_attempt = (self.retry_attempt + 1).min(4);
    }
    fn remember(&mut self, samples: &[f32; FRAME]) {
        if self.history.len() == 20 {
            self.history.pop_front();
        }
        self.history.push_back(*samples);
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Engine::Background(background) = &mut self.engine {
            background.stop.store(true, Ordering::Release);
            background.job_wake.signal();
            if let Some(thread) = background.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::protocol::VoiceChainConfig;
    #[test]
    fn expander_holds_short_pauses_and_floors_at_minus_18db() {
        let mut expander = Expander::default();
        // First frame primes the lookahead delay with silence.
        let mut frame = [0.1; FRAME];
        assert!(expander.process(&mut frame, 0.9, true));
        assert_eq!(frame, [0.0; FRAME]);
        // Speech opens; the previous frame's audio passes at rising gain.
        let mut frame = [0.1; FRAME];
        assert!(expander.process(&mut frame, 0.9, true));
        assert!(frame.iter().all(|sample| *sample > 0.05));
        // Short pause: hold keeps it open.
        for _ in 0..EXPANDER_HOLD_FRAMES - 1 {
            let mut pause = [0.1; FRAME];
            expander.process(&mut pause, 0.0, true);
        }
        assert!(expander.open);
        let mut pause = [0.1; FRAME];
        expander.process(&mut pause, 0.0, true);
        assert!(!expander.open);
        // Long pause: gain settles at the -18 dB floor, not silence.
        for _ in 0..100 {
            let mut pause = [0.1; FRAME];
            expander.process(&mut pause, 0.0, true);
        }
        assert!((expander.gain - EXPANDER_FLOOR).abs() < 0.01);
        // Disabled: exact passthrough with no lookahead delay.
        let mut dry = [0.2; FRAME];
        assert!(expander.process(&mut dry, 0.0, false));
        assert_eq!(dry, [0.2; FRAME]);
    }
    #[test]
    fn room_reduction_does_not_gate_tones_across_pitch_range() {
        for pitch in [100.0f32, 120.0, 300.0, 380.0, 500.0] {
            let mut pipeline = Pipeline::try_new(VoiceSettings {
                voice_chain: VoiceChainConfig {
                    auto_leveling: true,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
            let (mut before, mut after) = (0.0f64, 0.0f64);
            for block in 0..120 {
                let mut frame = std::array::from_fn(|i| {
                    let phase =
                        (block * FRAME + i) as f32 * std::f32::consts::TAU * pitch / 48000.0;
                    0.08 * phase.sin() + 0.04 * (2.0 * phase).sin()
                });
                if block >= 80 {
                    before += frame.iter().map(|x| f64::from(x * x)).sum::<f64>();
                }
                pipeline.process(&mut frame).unwrap();
                if block >= 80 {
                    after += frame.iter().map(|x| f64::from(x * x)).sum::<f64>();
                }
            }
            assert!(
                after > before * 0.4,
                "room gated {pitch} Hz voice: {before} -> {after}"
            );
        }
    }
    #[test]
    fn live_eq_and_level_edits_preserve_history_and_ramp() {
        let settings = VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pipeline = Pipeline::try_new(settings).unwrap();
        for _ in 0..100 {
            pipeline.process(&mut [0.02; FRAME]).unwrap();
        }
        let previous_gain = pipeline.level.gain_db;
        let previous_state = pipeline.eq[0].z;
        pipeline.configure(VoiceSettings {
            eq_db: [12, -12, 6],
            ..settings
        });
        assert_eq!(pipeline.level.gain_db, previous_gain);
        assert_eq!(pipeline.eq[0].z, previous_state);
        assert_eq!(pipeline.settling, 2400);
        for _ in 0..5 {
            let mut frame = [0.02; FRAME];
            pipeline.process(&mut frame).unwrap();
            assert!(frame.iter().all(|v| v.is_finite() && v.abs() < 0.5));
        }
        assert_eq!(pipeline.settling, 0);
        assert_eq!(pipeline.eq[0].b, pipeline.eq_target[0].b);
        let previous_gain = pipeline.level.gain_db;
        let settings = pipeline.settings;
        pipeline.configure(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: false,
                ..Default::default()
            },
            ..settings
        });
        assert_eq!(pipeline.level.gain_db, previous_gain);
        pipeline.process(&mut [0.02; FRAME]).unwrap();
        assert!((pipeline.level.gain_db - previous_gain).abs() <= 0.301);
    }
    #[test]
    fn rapid_extreme_eq_edits_do_not_create_spikes_or_invalid_pcm() {
        let mut pipeline = Pipeline::try_new(VoiceSettings {
            eq_db: [12, -12, 12],
            ..Default::default()
        })
        .unwrap();
        let mut previous = 0.0f32;
        for block in 0..300 {
            if block % 3 == 0 {
                pipeline.configure(VoiceSettings {
                    eq_db: if block % 2 == 0 {
                        [-12, 12, -12]
                    } else {
                        [12, -12, 12]
                    },
                    ..Default::default()
                });
            }
            let mut frame = std::array::from_fn(|i| {
                let phase = (block * FRAME + i) as f32 * std::f32::consts::TAU / 48000.0;
                0.05 * (200.0 * phase).sin() + 0.05 * (1200.0 * phase).sin()
            });
            pipeline.process(&mut frame).unwrap();
            assert!(frame.iter().all(|x| x.is_finite() && x.abs() < 0.8));
            assert!(
                (frame[0] - previous).abs() < 0.2,
                "EQ edit clicked at frame {block}"
            );
            previous = frame[FRAME - 1];
        }
    }

    #[tokio::test]
    async fn worker_history_accumulates_and_clears_on_reset() {
        let settings = VoiceSettings {
            suppression: omamic_core::protocol::Suppression::Rnnoise,
            ..Default::default()
        };
        let mut worker = Worker::try_new(settings).unwrap();
        worker.process(&mut [0.1; FRAME]).await.unwrap();
        worker.process(&mut [0.1; FRAME]).await.unwrap();
        assert_eq!(worker.generation, 0);
        assert_eq!(worker.history.len(), 2);
        worker.reset().unwrap();
        assert!(worker.history.is_empty());
    }
    #[tokio::test]
    async fn replacement_warms_from_history_without_gating_the_stream() {
        let mut old = Worker::try_new(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        for _ in 0..25 {
            let mut voice = std::array::from_fn(|i| {
                let phase = i as f32 * std::f32::consts::TAU * 200.0 / 48000.0;
                0.028 * phase.sin()
            });
            old.process(&mut voice).await.unwrap();
        }
        assert_eq!(old.history.len(), 20);
        let previous_level = old.level().unwrap();
        assert!(previous_level.0 > 0.0);
        let settings = VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut next = Worker::warm(settings, old.history.clone(), old.level()).unwrap();
        assert_eq!(next.level().unwrap(), previous_level);
        tokio::task::spawn_blocking(move || drop(old));
        let mut frame = [0.1; FRAME];
        next.process(&mut frame).await.unwrap();
        assert!(frame.iter().all(|sample| sample.is_finite()));
        next.reset().unwrap();
        let mut silence = [0.0; FRAME];
        next.process(&mut silence).await.unwrap();
        assert_eq!(silence, [0.0; FRAME]);
    }
    #[tokio::test]
    async fn missed_deadline_resumes_the_loaded_effect_on_its_thread() {
        let mut worker = Worker::try_new(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        worker.disabled = true;
        worker.retry_at = Instant::now();
        for _ in 0..100 {
            worker.retry_at = Instant::now();
            worker.process(&mut [0.1; FRAME]).await.unwrap();
            assert!(worker.restarting.is_none());
            if !worker.disabled {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!worker.disabled);
        assert_eq!(worker.generation, 1);
    }
    #[tokio::test]
    async fn stream_resets_do_not_cut_the_retry_backoff_short() {
        let mut worker = Worker::try_new(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        worker.disabled = true;
        worker.back_off();
        for _ in 0..10 {
            worker.reset().unwrap();
            let mut frame = [0.1; FRAME];
            worker.process(&mut frame).await.unwrap();
            assert!(worker.disabled);
            assert!(worker.restarting.is_none());
            assert_eq!(frame, [0.1; FRAME]);
        }
    }
    #[tokio::test]
    async fn overloaded_effect_recovers_without_settings_change() {
        let mut worker = Worker::try_new(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        worker.disabled = true;
        worker.retry_at = Instant::now();
        for _ in 0..100 {
            let mut frame = [0.1; FRAME];
            worker.process(&mut frame).await.unwrap();
            if !worker.disabled {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("effect did not recover");
    }
    #[tokio::test]
    async fn disabled_effects_preserve_pcm_without_waiting_for_worker() {
        let settings = VoiceSettings {
            voice_chain: VoiceChainConfig {
                high_pass: false,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..Default::default()
        };
        let mut worker = Worker::try_new(settings).unwrap();
        for n in 0..25 {
            let mut frame = [n as f32 / 100.0; FRAME];
            worker.process(&mut frame).await.unwrap();
            assert_eq!(frame, [n as f32 / 100.0; FRAME]);
        }
        assert!(!worker.disabled);
        assert_eq!(worker.history.len(), 20);
    }
    #[test]
    fn automatic_level_is_bounded_slow_and_does_not_raise_silence() {
        let mut level = Level::new(true);
        for _ in 0..1000 {
            level.process(&mut [0.0001; FRAME], false);
        }
        assert_eq!(level.gain_db, 0.0);
        let voice = std::array::from_fn(|i| {
            let phase = i as f32 * std::f32::consts::TAU * 200.0 / 48000.0;
            0.02 * phase.sin()
        });
        let mut frame = voice;
        level.process(&mut frame, true);
        assert!((level.gain_db - 0.03).abs() < 1e-6);
        for _ in 0..1000 {
            let mut frame = voice;
            level.process(&mut frame, true);
        }
        assert!(level.gain_db <= 18.0);
        let mut loud = [16.0; FRAME];
        level.process(&mut loud, false);
        assert!(loud.iter().all(|v| v.abs() <= 0.951));
    }
    #[test]
    fn compressor_lowers_only_loud_passages_with_automatic_level() {
        let sine = |amplitude: f32, block: usize| -> [f32; FRAME] {
            std::array::from_fn(|i| {
                let phase = (block * FRAME + i) as f32 * std::f32::consts::TAU * 220.0 / 48000.0;
                amplitude * phase.sin()
            })
        };
        let rms =
            |frame: &[f32; FRAME]| (frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        for (amplitude, automatic, expected) in
            [(0.1, true, 0.0707), (0.7, true, 0.367), (0.7, false, 0.495)]
        {
            let mut level = Level::new(automatic);
            let mut output = [0.0; FRAME];
            for block in 0..100 {
                output = sine(amplitude, block);
                level.process(&mut output, false);
            }
            assert_eq!(level.gain_db, 0.0);
            assert!(
                (rms(&output) - expected).abs() < 0.01,
                "{amplitude} {automatic}"
            );
        }
    }
    #[test]
    fn automatic_level_preserves_an_already_loud_voice() {
        let mut level = Level::new(true);
        let mut output = [0.0; FRAME];
        for block in 0..100 {
            output = std::array::from_fn(|i| {
                let phase = (block * FRAME + i) as f32 * std::f32::consts::TAU * 220.0 / 48000.0;
                0.3 * phase.sin()
            });
            level.process(&mut output, true);
        }
        let rms = (output.iter().map(|sample| sample * sample).sum::<f32>() / FRAME as f32).sqrt();
        assert!(level.gain_db >= 0.0);
        assert!(
            rms > 0.2,
            "automatic level attenuated an already clear voice"
        );
    }
    #[test]
    fn automatic_level_lifts_quiet_voiced_sound_without_pumping_room_noise() {
        let mut level = Level::new(true);
        let mut seed = 19u32;
        for _ in 0..100 {
            let mut noise = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.04
            });
            level.process(&mut noise, false);
        }
        assert_eq!(level.gain_db, 0.0);
        for block in 0..100 {
            let mut voice = std::array::from_fn(|i| {
                let phase = (block * FRAME + i) as f32 * std::f32::consts::TAU * 200.0 / 48000.0;
                0.003 * phase.sin()
            });
            level.process(&mut voice, true);
        }
        assert!(level.gain_db > 2.0, "quiet voice was not raised");
        for _ in 0..100 {
            let mut noise = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.04
            });
            level.process(&mut noise, false);
        }
        assert!(level.gain_db < 0.1, "noise retained the voice gain");
    }
    #[tokio::test]
    async fn worker_reset_discards_filter_history() {
        let settings = VoiceSettings {
            eq_db: [12, 12, 12],
            ..Default::default()
        };
        let mut worker = Worker::try_new(settings).unwrap();
        worker.process(&mut [0.5; FRAME]).await.unwrap();
        worker.reset().unwrap();
        let mut silent = [0.0; FRAME];
        worker.process(&mut silent).await.unwrap();
        assert!(silent.iter().all(|v| *v == 0.0));
    }
    #[test]
    fn eq_has_requested_center_gain_and_flat_bypass() {
        for db in -12..=12 {
            let mut filter = Biquad::peak(1200.0, db);
            let mut input = 0.0f64;
            let mut output = 0.0f64;
            for i in 0..48000 {
                let x = (std::f32::consts::TAU * 1200.0 * i as f32 / 48000.0).sin() * 0.05;
                let y = filter.process(x);
                if i > 24000 {
                    input += f64::from(x * x);
                    output += f64::from(y * y);
                }
            }
            assert!((10.0 * (output / input).log10() - f64::from(db)).abs() < 0.02);
        }
    }
    fn response_db(mut filter: Biquad, hz: f64) -> f64 {
        let (mut input, mut output) = (0.0f64, 0.0f64);
        for i in 0..96000 {
            let x = (std::f64::consts::TAU * hz * f64::from(i) / 48000.0).sin() as f32 * 0.05;
            let y = filter.process(x);
            if i > 48000 {
                input += f64::from(x * x);
                output += f64::from(y * y);
            }
        }
        10.0 * (output / input).log10()
    }
    #[test]
    fn high_pass_removes_rumble_and_keeps_the_voice() {
        assert!(response_db(Biquad::high_pass(HIGH_PASS_HZ), 30.0) < -15.0);
        assert!((response_db(Biquad::high_pass(HIGH_PASS_HZ), 80.0) + 3.0).abs() < 0.1);
        assert!(response_db(Biquad::high_pass(HIGH_PASS_HZ), 300.0).abs() < 0.1);
    }
    #[test]
    fn shelves_reach_their_gain_beyond_the_corner_and_leave_the_rest() {
        for db in [-12, -6, 6, 12] {
            let half = f64::from(db) / 2.0;
            assert!((response_db(Biquad::low_shelf(200.0, db), 20.0) - f64::from(db)).abs() < 0.5);
            assert!((response_db(Biquad::low_shelf(200.0, db), 200.0) - half).abs() < 0.1);
            assert!(response_db(Biquad::low_shelf(200.0, db), 5000.0).abs() < 0.1);
            assert!(
                (response_db(Biquad::high_shelf(5000.0, db), 20000.0) - f64::from(db)).abs() < 0.5
            );
            assert!((response_db(Biquad::high_shelf(5000.0, db), 5000.0) - half).abs() < 0.1);
            assert!(response_db(Biquad::high_shelf(5000.0, db), 300.0).abs() < 0.1);
        }
    }
    #[test]
    fn silence_and_invalid_pcm_do_not_escape() {
        let mut p = Pipeline::try_new(VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            eq_db: [12; 3],
            ..Default::default()
        })
        .unwrap();
        for _ in 0..30 {
            let mut frame = [0.0; FRAME];
            p.process(&mut frame).unwrap();
            assert!(frame.iter().all(|x| x.is_finite() && x.abs() < 1e-5));
        }
        assert!(p.process(&mut [f32::NAN; FRAME]).is_err());
    }
    #[tokio::test]
    async fn unavailable_worker_bypasses_effect_without_stopping_audio() {
        let settings = VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut worker = Worker {
            settings,
            history: VecDeque::new(),
            engine: Engine::Inline(Box::new(InlinePipeline::try_new(settings).unwrap())),
            generation: 0,
            applied_generation: 0,
            last_reply_generation: 0,
            next_seq: 0,
            disabled: true,
            retry_at: Instant::now() + Duration::from_secs(10),
            retry_attempt: 0,
            restarting: None,
            level: None,
            last_output: None,
            transition: false,
            warmed_at: None,
            wake_listener: None,
        };
        let mut frame = [0.5; FRAME];
        worker.process(&mut frame).await.unwrap();
        assert_eq!(frame, [0.5; FRAME]);
        assert!(worker.disabled);
    }

    #[tokio::test]
    async fn stale_reply_from_timed_out_frame_is_discarded_not_shifted() {
        // Distinct sentinels: frame 1's late reply carries 0.25, frame 2's
        // own reply carries 0.75, and both inputs are dry 0.1. Frame 2
        // must return exactly its own (generation, seq) reply.
        let settings = VoiceSettings {
            voice_chain: VoiceChainConfig {
                auto_leveling: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let (input_tx, _input_rx) = rtrb::RingBuffer::<Job>::new(VOICE_RING);
        let (mut output_tx, output_rx) = rtrb::RingBuffer::<Reply>::new(VOICE_RING);
        let job_wake = Wake::try_new().expect("job wake");
        let reply_wake = Wake::try_new().expect("reply wake");
        let mut worker = Worker {
            settings,
            history: VecDeque::new(),
            engine: Engine::Background(Background {
                input: input_tx,
                output: output_rx,
                thread: None,
                job_wake,
                reply_wake,
                desired_generation: Arc::new(AtomicU64::new(0)),
                stop: Arc::new(AtomicBool::new(false)),
            }),
            generation: 0,
            applied_generation: 0,
            last_reply_generation: 0,
            next_seq: 0,
            disabled: false,
            retry_at: Instant::now(),
            retry_attempt: 0,
            restarting: None,
            level: None,
            last_output: None,
            transition: false,
            warmed_at: None,
            wake_listener: None,
        };

        // Frame 1: no worker thread answers, so it misses its deadline
        // and dry-bypasses with backoff, exactly like a timed-out frame.
        let mut frame1 = [0.1; FRAME];
        worker.process(&mut frame1).await.unwrap();
        assert_eq!(frame1, [0.1; FRAME], "frame 1 dry-bypasses");
        assert_eq!(worker.next_seq, 1);
        assert!(worker.disabled, "frame 1 timeout disables with backoff");

        // Frame 1's reply lands late, ahead of frame 2's own reply.
        worker.disabled = false;
        worker.retry_at = Instant::now();
        let generation = worker.generation;
        output_tx
            .push(Reply {
                generation,
                seq: 1,
                result: Ok(([0.25; FRAME], Level::new(true))),
            })
            .expect("stale reply queued");
        output_tx
            .push(Reply {
                generation,
                seq: 2,
                result: Ok(([0.75; FRAME], Level::new(true))),
            })
            .expect("fresh reply queued");

        let mut frame2 = [0.1; FRAME];
        worker.process(&mut frame2).await.unwrap();
        assert_eq!(
            frame2, [0.75; FRAME],
            "frame 2 must return its own reply, never frame 1 stale 0.25"
        );
        assert_eq!(worker.next_seq, 2);
    }

    #[tokio::test]
    async fn background_worker_thread_signals_reply_wake_without_timeout() {
        // Real background thread + split job/reply wakes (H5): every
        // frame must complete via the reply wakeup, never by timeout
        // (a stolen/shared wakeup would trip the 20 ms deadline, dry
        // bypass, and disable the worker).
        let settings = VoiceSettings {
            suppression: Suppression::Rnnoise,
            voice_chain: VoiceChainConfig {
                high_pass: false,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..Default::default()
        };
        let mut worker = Worker::new_background_for_test(settings).expect("background test worker");
        assert!(worker.is_background());
        let started = Instant::now();
        for _ in 0..20 {
            let mut frame = [0.1f32; FRAME];
            worker
                .process(&mut frame)
                .await
                .expect("frame processed by background thread");
            assert_eq!(frame, [0.1f32; FRAME], "passthrough must not alter samples");
            assert!(!worker.disabled, "frame must not time out into bypass");
        }
        // Correct wakeup routing completes every frame almost
        // immediately; a stolen/missing reply wakeup would burn the
        // full 20 ms deadline on every frame (final-pop rescue only).
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "20 passthrough frames took {:?}; reply wakeup is not firing",
            started.elapsed()
        );
        assert_eq!(
            worker.runtime(),
            omamic_core::protocol::VoiceRuntime::Active
        );
    }
}
