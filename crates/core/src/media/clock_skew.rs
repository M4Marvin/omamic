//! Adaptive clock-skew compensation, fractional resampling, and glitch crossfading.
//!
//! All components are 100% safe, deterministic, and allocation-free on the audio
//! hot path (aside from `FractionalResampler::process` appending into a caller-owned `Vec`).

use std::f64::consts::PI;

/// Default sample rate in Hz.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
/// Default target jitter-buffer fill in frames (20 ms @ 48 kHz).
pub const DEFAULT_TARGET_FILL_FRAMES: f64 = 960.0;
/// Default EMA time constant in seconds (200 ms).
pub const DEFAULT_EMA_TAU_SECS: f64 = 0.200;
/// Default deadband around target fill in frames (0.5 ms @ 48 kHz).
pub const DEFAULT_DEADBAND_FRAMES: f64 = 24.0;
/// Default maximum absolute rate deviation (±1500 ppm).
pub const DEFAULT_MAX_RATIO_DEV: f64 = 0.0015;
/// Default maximum rate slew in ppm per second.
pub const DEFAULT_MAX_SLEW_PPM_PER_SEC: f64 = 20.0;
/// Default proportional gain (ratio deviation per effective frame of error).
pub const DEFAULT_KP: f64 = 1.0e-5;
/// Default integral gain (ratio deviation per effective frame-second of error).
pub const DEFAULT_KI: f64 = 1.2e-6;
/// Default cosine crossfade length in frames (5 ms @ 48 kHz).
pub const DEFAULT_CROSSFADE_FRAMES: usize = 240;

#[inline]
fn sanitize_f32(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[inline]
fn sanitize_ratio(ratio: f64) -> f64 {
    if ratio.is_finite() && ratio > 0.0 {
        ratio.clamp(0.01, 100.0)
    } else {
        1.0
    }
}

/// Configuration for [`ClockSkewController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockSkewConfig {
    /// Nominal audio sample rate in Hz (default: `48_000`).
    pub sample_rate: u32,
    /// Desired ring-buffer fill level in frames (default: `960.0`, 20 ms @ 48 kHz).
    pub target_fill_frames: f64,
    /// Exponential moving-average smoothing window in seconds (default: `0.200`).
    pub ema_tau_secs: f64,
    /// Symmetric deadband around `target_fill_frames` in frames (default: `24.0`, 0.5 ms @ 48 kHz).
    pub deadband_frames: f64,
    /// Proportional gain (ratio deviation per frame of error outside deadband).
    pub kp: f64,
    /// Integral gain (ratio deviation per frame-second of error outside deadband).
    pub ki: f64,
    /// Maximum allowed absolute deviation from `1.0` (default: `0.0015` = ±1500 ppm).
    pub max_ratio_dev: f64,
    /// Maximum allowed rate-of-change in ppm/sec (default: `20.0`).
    pub max_slew_ppm_per_sec: f64,
}

impl Default for ClockSkewConfig {
    fn default() -> Self {
        Self {
            sample_rate: DEFAULT_SAMPLE_RATE,
            target_fill_frames: DEFAULT_TARGET_FILL_FRAMES,
            ema_tau_secs: DEFAULT_EMA_TAU_SECS,
            deadband_frames: DEFAULT_DEADBAND_FRAMES,
            kp: DEFAULT_KP,
            ki: DEFAULT_KI,
            max_ratio_dev: DEFAULT_MAX_RATIO_DEV,
            max_slew_ppm_per_sec: DEFAULT_MAX_SLEW_PPM_PER_SEC,
        }
    }
}

/// Single-owner deterministic PI controller that tracks buffer fill and computes
/// a smooth resampling ratio.
///
/// A ratio `> 1.0` means consume input faster (speed up) to drain excess fill;
/// a ratio `< 1.0` means consume input slower to rebuild fill.
#[derive(Debug, Clone)]
pub struct ClockSkewController {
    config: ClockSkewConfig,
    fill_ema: f64,
    integral: f64,
    ratio: f64,
}

impl ClockSkewController {
    /// Creates a new controller initialized at nominal `1.0` ratio and target fill.
    pub fn new(config: ClockSkewConfig) -> Self {
        let target = if config.target_fill_frames.is_finite() && config.target_fill_frames >= 0.0 {
            config.target_fill_frames
        } else {
            DEFAULT_TARGET_FILL_FRAMES
        };
        Self {
            config,
            fill_ema: target,
            integral: 0.0,
            ratio: 1.0,
        }
    }

    /// Returns a copy of the active configuration.
    pub fn config(&self) -> ClockSkewConfig {
        self.config
    }

    /// Updates the proportional and integral gains (ignores non-finite or negative values).
    pub fn set_gains(&mut self, kp: f64, ki: f64) {
        if kp.is_finite() && kp >= 0.0 {
            self.config.kp = kp;
        }
        if ki.is_finite() && ki >= 0.0 {
            self.config.ki = ki;
        }
    }

    /// Updates the target fill level in frames (ignores non-finite or negative values).
    pub fn set_target_fill(&mut self, target_fill_frames: f64) {
        if target_fill_frames.is_finite() && target_fill_frames >= 0.0 {
            self.config.target_fill_frames = target_fill_frames;
        }
    }

    /// Feeds a new fill observation and elapsed duration, returning the updated rate ratio.
    pub fn observe(&mut self, current_fill_frames: f64, dt_secs: f64) -> f64 {
        if !current_fill_frames.is_finite() || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return self.ratio;
        }

        // Exact continuous-time EMA smoothing coefficient.
        if self.config.ema_tau_secs.is_finite() && self.config.ema_tau_secs > 0.0 {
            let alpha = (-(-dt_secs / self.config.ema_tau_secs).exp_m1()).clamp(0.0, 1.0);
            self.fill_ema += alpha * (current_fill_frames - self.fill_ema);
        } else {
            self.fill_ema = current_fill_frames;
        }

        let error = self.fill_ema - self.config.target_fill_frames;
        let deadband = if self.config.deadband_frames.is_finite() {
            self.config.deadband_frames.max(0.0)
        } else {
            0.0
        };

        // Smooth deadband: zero inside [-deadband, +deadband], continuous ramp outside.
        let effective_error = if error.abs() <= deadband {
            0.0
        } else {
            error - deadband.copysign(error)
        };

        let max_dev = if self.config.max_ratio_dev.is_finite() {
            self.config.max_ratio_dev.max(0.0)
        } else {
            DEFAULT_MAX_RATIO_DEV
        };

        let p_term = self.config.kp * effective_error;
        let candidate_integral =
            (self.integral + self.config.ki * effective_error * dt_secs).clamp(-max_dev, max_dev);
        let candidate_raw = p_term + candidate_integral;

        let current_dev = self.ratio - 1.0;
        let max_slew = if self.config.max_slew_ppm_per_sec.is_finite() {
            self.config.max_slew_ppm_per_sec.max(0.0)
        } else {
            DEFAULT_MAX_SLEW_PPM_PER_SEC
        };
        let max_delta = (max_slew * 1.0e-6) * dt_secs;
        let hi_limit = (current_dev + max_delta).min(max_dev);
        let lo_limit = (current_dev - max_delta).max(-max_dev);

        // Conditional integration anti-windup against both amplitude clamping and slew limiting.
        let saturating_high = candidate_raw > hi_limit && effective_error > 0.0;
        let saturating_low = candidate_raw < lo_limit && effective_error < 0.0;
        if !saturating_high && !saturating_low {
            self.integral = candidate_integral;
        }

        let target_dev = (p_term + self.integral).clamp(-max_dev, max_dev);
        let limited_dev = target_dev.clamp(lo_limit, hi_limit);

        self.ratio = (1.0 + limited_dev).clamp(1.0 - max_dev, 1.0 + max_dev);
        self.ratio
    }

    /// Returns the current resampling ratio (`1.0` nominal).
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Returns the current rate deviation in parts per million.
    pub fn ppm(&self) -> f64 {
        (self.ratio - 1.0) * 1_000_000.0
    }

    /// Returns the current smoothed buffer fill estimate in frames.
    pub fn fill_ema(&self) -> f64 {
        self.fill_ema
    }

    /// Resets the EMA estimate, integrator, and ratio back to nominal initial state.
    pub fn reset(&mut self) {
        self.fill_ema = self.config.target_fill_frames;
        self.integral = 0.0;
        self.ratio = 1.0;
    }
}

/// Zero-allocation cubic Hermite (Catmull-Rom) fractional resampler.
///
/// Maintains a 4-frame sliding history window and fractional phase cursor so
/// consecutive calls preserve exact sample continuity across block boundaries.
#[derive(Debug, Clone)]
pub struct FractionalResampler<const CHANNELS: usize> {
    history: [[f32; CHANNELS]; 4],
    phase: f64,
}

impl<const CHANNELS: usize> Default for FractionalResampler<CHANNELS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CHANNELS: usize> FractionalResampler<CHANNELS> {
    /// Creates a new resampler with zeroed history and initial phase.
    pub fn new() -> Self {
        Self {
            history: [[0.0; CHANNELS]; 4],
            // Starting at 1.0 ensures the first call pulls an input frame
            // before emitting output, avoiding spurious frames on empty input.
            phase: 1.0,
        }
    }

    /// Clears history and resets phase to the initial state.
    pub fn reset(&mut self) {
        self.history = [[0.0; CHANNELS]; 4];
        self.phase = 1.0;
    }

    /// Shifts a single frame into the 4-frame history window, sanitizing non-finite values.
    #[inline]
    pub fn push_input(&mut self, frame: [f32; CHANNELS]) {
        self.history[0] = self.history[1];
        self.history[1] = self.history[2];
        self.history[2] = self.history[3];
        let mut sanitized = [0.0; CHANNELS];
        for ch in 0..CHANNELS {
            sanitized[ch] = sanitize_f32(frame[ch]);
        }
        self.history[3] = sanitized;
    }

    /// Evaluates the Catmull-Rom cubic Hermite polynomial at `self.phase` in `[0.0, 1.0)`.
    #[inline]
    fn interpolate(&self) -> [f32; CHANNELS] {
        let t = self.phase;
        let mut out = [0.0; CHANNELS];
        for (ch, slot) in out.iter_mut().enumerate() {
            let y0 = f64::from(self.history[0][ch]);
            let y1 = f64::from(self.history[1][ch]);
            let y2 = f64::from(self.history[2][ch]);
            let y3 = f64::from(self.history[3][ch]);

            let c0 = y1;
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);

            let val = (((c3 * t + c2) * t + c1) * t + c0) as f32;
            *slot = sanitize_f32(val);
        }
        out
    }

    /// Resamples `input` at fractional `ratio`, appending output frames to `output`.
    pub fn process(
        &mut self,
        input: &[[f32; CHANNELS]],
        ratio: f64,
        output: &mut Vec<[f32; CHANNELS]>,
    ) {
        let safe_ratio = sanitize_ratio(ratio);
        let mut idx = 0;
        loop {
            while self.phase >= 1.0 {
                let Some(&frame) = input.get(idx) else {
                    return;
                };
                self.push_input(frame);
                idx += 1;
                self.phase -= 1.0;
            }
            output.push(self.interpolate());
            self.phase += safe_ratio;
        }
    }

    /// Pulls input frames on demand to fill up to `out.len()` resampled frames at `ratio`.
    ///
    /// Returns the exact number of output frames written into `out`.
    pub fn resample_into(
        &mut self,
        mut input_pull: impl FnMut() -> Option<[f32; CHANNELS]>,
        ratio: f64,
        out: &mut [[f32; CHANNELS]],
    ) -> usize {
        let safe_ratio = sanitize_ratio(ratio);
        let mut produced = 0;
        while produced < out.len() {
            while self.phase >= 1.0 {
                let Some(frame) = input_pull() else {
                    return produced;
                };
                self.push_input(frame);
                self.phase -= 1.0;
            }
            out[produced] = self.interpolate();
            produced += 1;
            self.phase += safe_ratio;
        }
        produced
    }
}

/// Raised-cosine fade-out / fade-in / crossfade helper for glitch concealment.
///
/// Defaults to 240 frames (5 ms @ 48 kHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftCrossfade {
    frames: usize,
}

impl Default for SoftCrossfade {
    fn default() -> Self {
        Self::new(DEFAULT_CROSSFADE_FRAMES)
    }
}

impl SoftCrossfade {
    /// Creates a crossfade helper with an explicit fade length in frames.
    pub fn new(frames: usize) -> Self {
        Self { frames }
    }

    /// Creates a 5 ms crossfade helper sized for `sample_rate`.
    pub fn for_sample_rate(sample_rate: u32) -> Self {
        let frames = ((u64::from(sample_rate) * 5) / 1000) as usize;
        Self { frames }
    }

    /// Returns the configured fade length in frames.
    pub fn frames(&self) -> usize {
        self.frames
    }

    #[inline]
    fn fade_out_gain(index: usize, len: usize) -> f32 {
        if len <= 1 {
            return 0.0;
        }
        let t = index as f64 / (len - 1) as f64;
        (0.5 * (1.0 + (PI * t).cos())) as f32
    }

    #[inline]
    fn fade_in_gain(index: usize, len: usize) -> f32 {
        if len <= 1 {
            return 1.0;
        }
        let t = index as f64 / (len - 1) as f64;
        (0.5 * (1.0 - (PI * t).cos())) as f32
    }

    /// Applies a raised-cosine fade-out (`1.0 -> 0.0`) to the tail of a mono buffer.
    pub fn fade_out_mono(&self, samples: &mut [f32]) {
        let n = samples.len().min(self.frames);
        if n == 0 {
            return;
        }
        let start = samples.len() - n;
        for (i, sample) in samples[start..].iter_mut().enumerate() {
            *sample = sanitize_f32(*sample) * Self::fade_out_gain(i, n);
        }
    }

    /// Applies a raised-cosine fade-in (`0.0 -> 1.0`) to the head of a mono buffer.
    pub fn fade_in_mono(&self, samples: &mut [f32]) {
        let n = samples.len().min(self.frames);
        if n == 0 {
            return;
        }
        for (i, sample) in samples[..n].iter_mut().enumerate() {
            *sample = sanitize_f32(*sample) * Self::fade_in_gain(i, n);
        }
    }

    /// Applies a raised-cosine fade-out (`1.0 -> 0.0`) to the tail of a stereo buffer.
    pub fn fade_out_stereo(&self, frames: &mut [[f32; 2]]) {
        let n = frames.len().min(self.frames);
        if n == 0 {
            return;
        }
        let start = frames.len() - n;
        for (i, frame) in frames[start..].iter_mut().enumerate() {
            let g = Self::fade_out_gain(i, n);
            frame[0] = sanitize_f32(frame[0]) * g;
            frame[1] = sanitize_f32(frame[1]) * g;
        }
    }

    /// Applies a raised-cosine fade-in (`0.0 -> 1.0`) to the head of a stereo buffer.
    pub fn fade_in_stereo(&self, frames: &mut [[f32; 2]]) {
        let n = frames.len().min(self.frames);
        if n == 0 {
            return;
        }
        for (i, frame) in frames[..n].iter_mut().enumerate() {
            let g = Self::fade_in_gain(i, n);
            frame[0] = sanitize_f32(frame[0]) * g;
            frame[1] = sanitize_f32(frame[1]) * g;
        }
    }

    /// Crossfades `outgoing` (`1.0 -> 0.0`) into `incoming` (`0.0 -> 1.0`) into `out`.
    ///
    /// Returns the number of crossfaded frames written.
    pub fn crossfade_stereo(
        &self,
        outgoing: &[[f32; 2]],
        incoming: &[[f32; 2]],
        out: &mut [[f32; 2]],
    ) -> usize {
        let n = self
            .frames
            .min(outgoing.len())
            .min(incoming.len())
            .min(out.len());
        for i in 0..n {
            let g_out = Self::fade_out_gain(i, n);
            let g_in = Self::fade_in_gain(i, n);
            out[i][0] = sanitize_f32(outgoing[i][0]) * g_out + sanitize_f32(incoming[i][0]) * g_in;
            out[i][1] = sanitize_f32(outgoing[i][1]) * g_out + sanitize_f32(incoming[i][1]) * g_in;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct SimResult {
        overruns: usize,
        underruns: usize,
        max_fill_err_after_10s: f64,
        min_ratio: f64,
        max_ratio: f64,
        final_ratio: f64,
        max_slew_ppm_per_sec: f64,
        avg_ratio_last_60s: f64,
    }

    fn run_30min_simulation(skew_ppm: f64) -> SimResult {
        const SAMPLE_RATE: f64 = 48_000.0;
        const BLOCK_FRAMES: usize = 480; // 10 ms
        const DT_SECS: f64 = BLOCK_FRAMES as f64 / SAMPLE_RATE;
        const TOTAL_SECS: usize = 1800; // 30 minutes
        const TOTAL_TICKS: usize = TOTAL_SECS * 100; // 180,000 ticks
        const CAPACITY: usize = 4096;
        const TARGET_FILL: f64 = 960.0;
        const CONVERGENCE_TICK: usize = 1000; // 10 seconds

        let config = ClockSkewConfig {
            sample_rate: 48_000,
            target_fill_frames: TARGET_FILL,
            ..ClockSkewConfig::default()
        };
        let mut controller = ClockSkewController::new(config);
        let mut resampler = FractionalResampler::<2>::new();
        let mut ring: VecDeque<[f32; 2]> = VecDeque::with_capacity(CAPACITY);

        // Pre-fill ring buffer at exact target.
        for i in 0..TARGET_FILL as usize {
            let phase = 2.0 * PI * 440.0 * (i as f64) / SAMPLE_RATE;
            let s = phase.sin() as f32 * 0.25;
            ring.push_back([s, -s]);
        }

        let skew_ratio = 1.0 + skew_ppm * 1.0e-6;
        let mut produced_frac = 0.0f64;
        let mut sample_idx = TARGET_FILL as u64;
        let mut overruns = 0usize;
        let mut underruns = 0usize;
        let mut max_fill_err_after_10s = 0.0f64;
        let mut min_ratio = f64::INFINITY;
        let mut max_ratio = f64::NEG_INFINITY;
        let mut max_slew_ppm_per_sec = 0.0f64;
        let mut prev_ratio = controller.ratio();
        let mut ratio_sum_last_60s = 0.0f64;
        let mut ratio_count_last_60s = 0usize;
        let mut out_block = [[0.0f32; 2]; BLOCK_FRAMES];

        // Deterministic PRNG (xorshift64) for ±0.25 ms (±12 frames) arrival jitter.
        let mut rng_state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_jitter = || -> f64 {
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 7;
            rng_state ^= rng_state << 17;
            let unit = (rng_state as f64) / (u64::MAX as f64);
            (unit * 2.0 - 1.0) * 12.0
        };
        let mut prev_jitter = 0.0f64;

        for tick in 0..TOTAL_TICKS {
            // Observe steady-state fill level before the next 10 ms arrival burst.
            let fill = ring.len() as f64;
            let ratio = controller.observe(fill, DT_SECS);
            let slew = ((ratio - prev_ratio).abs() * 1.0e6) / DT_SECS;
            max_slew_ppm_per_sec = max_slew_ppm_per_sec.max(slew);
            prev_ratio = ratio;

            min_ratio = min_ratio.min(ratio);
            max_ratio = max_ratio.max(ratio);

            if tick >= TOTAL_TICKS - 6000 {
                ratio_sum_last_60s += ratio;
                ratio_count_last_60s += 1;
            }

            // Network arrival with bounded ±12-frame zero-mean timing jitter (delta keeps long-term mean exact).
            let jitter = if tick + 1 == TOTAL_TICKS {
                0.0
            } else {
                next_jitter()
            };
            let delta_jitter = jitter - prev_jitter;
            prev_jitter = jitter;

            produced_frac += (BLOCK_FRAMES as f64) * skew_ratio + delta_jitter;
            let produce_count = produced_frac.round().max(0.0) as usize;
            produced_frac -= produce_count as f64;

            for _ in 0..produce_count {
                if ring.len() >= CAPACITY {
                    overruns += 1;
                    break;
                }
                let phase = 2.0 * PI * 440.0 * (sample_idx as f64) / SAMPLE_RATE;
                let s = phase.sin() as f32 * 0.25;
                ring.push_back([s, -s]);
                sample_idx += 1;
            }

            let emitted = resampler.resample_into(|| ring.pop_front(), ratio, &mut out_block);
            if emitted < BLOCK_FRAMES {
                underruns += BLOCK_FRAMES - emitted;
            }
            for frame in &out_block[..emitted] {
                assert!(frame[0].is_finite() && frame[1].is_finite());
            }

            if tick >= CONVERGENCE_TICK {
                let err = (ring.len() as f64 - TARGET_FILL).abs();
                max_fill_err_after_10s = max_fill_err_after_10s.max(err);
            }
        }

        SimResult {
            overruns,
            underruns,
            max_fill_err_after_10s,
            min_ratio,
            max_ratio,
            final_ratio: controller.ratio(),
            max_slew_ppm_per_sec,
            avg_ratio_last_60s: ratio_sum_last_60s / ratio_count_last_60s as f64,
        }
    }

    #[test]
    fn simulation_30min_positive_80ppm_skew() {
        let res = run_30min_simulation(80.0);
        assert_eq!(res.overruns, 0, "unexpected overruns");
        assert_eq!(res.underruns, 0, "unexpected underruns");
        assert!(
            res.max_fill_err_after_10s <= 144.0,
            "fill error exceeded ±144 frames (±3 ms): {}",
            res.max_fill_err_after_10s
        );
        assert!(
            res.min_ratio >= 0.9995 && res.max_ratio <= 1.0005,
            "ratio exited [0.9995, 1.0005]: [{}, {}]",
            res.min_ratio,
            res.max_ratio
        );
        assert!(
            (res.avg_ratio_last_60s - 1.000080).abs() < 25.0e-6,
            "did not converge close to 1.000080: avg={}, final={}",
            res.avg_ratio_last_60s,
            res.final_ratio
        );
        assert!(
            res.max_slew_ppm_per_sec <= 20.0 + 1e-6,
            "slew exceeded 20 ppm/s: {}",
            res.max_slew_ppm_per_sec
        );
    }

    #[test]
    fn simulation_30min_negative_80ppm_skew() {
        let res = run_30min_simulation(-80.0);
        assert_eq!(res.overruns, 0, "unexpected overruns");
        assert_eq!(res.underruns, 0, "unexpected underruns");
        assert!(
            res.max_fill_err_after_10s <= 144.0,
            "fill error exceeded ±144 frames (±3 ms): {}",
            res.max_fill_err_after_10s
        );
        assert!(
            res.min_ratio >= 0.9995 && res.max_ratio <= 1.0005,
            "ratio exited [0.9995, 1.0005]: [{}, {}]",
            res.min_ratio,
            res.max_ratio
        );
        assert!(
            (res.avg_ratio_last_60s - 0.999920).abs() < 25.0e-6,
            "did not converge close to 0.999920: avg={}, final={}",
            res.avg_ratio_last_60s,
            res.final_ratio
        );
        assert!(
            res.max_slew_ppm_per_sec <= 20.0 + 1e-6,
            "slew exceeded 20 ppm/s: {}",
            res.max_slew_ppm_per_sec
        );
    }

    #[test]
    fn deadband_prevents_pitch_wobble() {
        let mut controller = ClockSkewController::new(ClockSkewConfig::default());
        for i in 0..500 {
            let jitter = if i % 2 == 0 { 20.0 } else { -20.0 };
            let ratio = controller.observe(960.0 + jitter, 0.010);
            assert_eq!(ratio, 1.0, "expected zero deviation inside deadband");
            assert_eq!(controller.ppm(), 0.0);
        }
        // Boundary check: exactly ±deadband also produces zero deviation.
        let mut boundary = ClockSkewController::new(ClockSkewConfig {
            ema_tau_secs: 0.0,
            ..ClockSkewConfig::default()
        });
        assert_eq!(boundary.observe(960.0 + 24.0, 0.010), 1.0);
        assert_eq!(boundary.observe(960.0 - 24.0, 0.010), 1.0);
    }

    #[test]
    fn controller_clamps_ratio_and_ignores_non_finite() {
        let mut controller = ClockSkewController::new(ClockSkewConfig {
            ema_tau_secs: 0.0,
            max_slew_ppm_per_sec: 100_000.0,
            ..ClockSkewConfig::default()
        });
        let high = controller.observe(1_000_000.0, 1.0);
        assert_eq!(high, 1.0015);
        assert_eq!(controller.observe(f64::NAN, 0.010), high);
        assert_eq!(controller.observe(960.0, 0.0), high);
        assert_eq!(controller.observe(960.0, -0.5), high);

        let low = controller.observe(0.0, 1.0);
        assert_eq!(low, 0.9985);

        controller.reset();
        assert_eq!(controller.ratio(), 1.0);
        assert_eq!(controller.fill_ema(), 960.0);
    }

    #[test]
    fn hermite_resampler_1khz_accuracy_and_block_continuity() {
        const SAMPLE_RATE: f64 = 48_000.0;
        const FREQ: f64 = 1_000.0;
        const RATIO: f64 = 1.000080;
        const TOTAL_IN: usize = 4_800;

        let input: Vec<[f32; 2]> = (0..TOTAL_IN)
            .map(|i| {
                let p = 2.0 * PI * FREQ * (i as f64) / SAMPLE_RATE;
                [p.sin() as f32, p.cos() as f32]
            })
            .collect();

        // Single-shot processing.
        let mut whole_resampler = FractionalResampler::<2>::new();
        let mut whole_out = Vec::with_capacity(TOTAL_IN);
        whole_resampler.process(&input, RATIO, &mut whole_out);

        // Chunked processing with irregular block sizes (must be bit-for-bit identical).
        let mut chunk_resampler = FractionalResampler::<2>::new();
        let mut chunk_out = Vec::with_capacity(TOTAL_IN);
        let sizes = [1, 7, 13, 128, 257, 480, 999];
        let mut pos = 0;
        let mut s_idx = 0;
        while pos < input.len() {
            let len = sizes[s_idx % sizes.len()].min(input.len() - pos);
            chunk_resampler.process(&input[pos..pos + len], RATIO, &mut chunk_out);
            pos += len;
            s_idx += 1;
        }
        assert_eq!(whole_out.len(), chunk_out.len());
        for (a, b) in whole_out.iter().zip(chunk_out.iter()) {
            assert_eq!(a, b, "chunk boundary discontinuity detected");
        }

        // Check accuracy against analytical resampled 1 kHz sine/cosine after priming history.
        let mut max_err = 0.0f64;
        let mut signal_pow = 0.0f64;
        let mut noise_pow = 0.0f64;
        for (n, frame) in whole_out.iter().enumerate().skip(4) {
            let t = (n as f64) * RATIO - 2.0;
            if t < 1.0 || t > (TOTAL_IN - 3) as f64 {
                continue;
            }
            let p = 2.0 * PI * FREQ * t / SAMPLE_RATE;
            let expected_l = p.sin();
            let expected_r = p.cos();
            let err_l = f64::from(frame[0]) - expected_l;
            let err_r = f64::from(frame[1]) - expected_r;
            max_err = max_err.max(err_l.abs()).max(err_r.abs());
            signal_pow += expected_l * expected_l + expected_r * expected_r;
            noise_pow += err_l * err_l + err_r * err_r;
        }
        let snr_db = 10.0 * (signal_pow / noise_pow).log10();
        assert!(max_err < 1.0e-3, "max error too large: {max_err}");
        assert!(snr_db > 70.0, "SNR too low: {snr_db} dB");
    }

    #[test]
    fn hermite_resampler_sanitizes_non_finite_and_handles_empty() {
        let mut mono = FractionalResampler::<1>::new();
        let mut out = Vec::new();
        mono.process(&[], 1.0, &mut out);
        assert!(out.is_empty());

        let dirty = [
            [f32::NAN],
            [f32::INFINITY],
            [f32::NEG_INFINITY],
            [0.5],
            [0.5],
            [0.5],
        ];
        mono.process(&dirty, 1.0, &mut out);
        assert!(out.iter().all(|f| f[0].is_finite()));
        assert_eq!(out.len(), dirty.len());

        let mut pull_out = [[0.0f32; 1]; 4];
        mono.reset();
        assert_eq!(mono.resample_into(|| None, 1.0, &mut pull_out), 0);
    }

    #[test]
    fn soft_crossfade_cosine_envelope_continuity() {
        let xfade = SoftCrossfade::default();
        assert_eq!(xfade.frames(), 240);
        assert_eq!(SoftCrossfade::for_sample_rate(48_000).frames(), 240);

        // Mono fade-out: monotonic [1.0 -> 0.0].
        let mut mono_out = vec![1.0f32; 300];
        mono_out[299] = f32::NAN;
        xfade.fade_out_mono(&mut mono_out);
        assert!(mono_out[..60].iter().all(|&s| s == 1.0));
        assert!((mono_out[60] - 1.0).abs() < 1e-6);
        assert_eq!(mono_out[299], 0.0);
        for pair in mono_out[60..].windows(2) {
            assert!(pair[0].is_finite() && pair[1].is_finite());
            assert!(pair[1] <= pair[0] + 1e-6);
        }

        // Mono fade-in: monotonic [0.0 -> 1.0].
        let mut mono_in = vec![1.0f32; 300];
        xfade.fade_in_mono(&mut mono_in);
        assert_eq!(mono_in[0], 0.0);
        assert!((mono_in[239] - 1.0).abs() < 1e-6);
        assert!(mono_in[240..].iter().all(|&s| s == 1.0));
        for pair in mono_in[..240].windows(2) {
            assert!(pair[0].is_finite() && pair[1].is_finite());
            assert!(pair[1] >= pair[0] - 1e-6);
        }

        // Stereo fade-out and fade-in.
        let mut stereo_out = vec![[1.0f32, -1.0f32]; 240];
        xfade.fade_out_stereo(&mut stereo_out);
        assert!((stereo_out[0][0] - 1.0).abs() < 1e-6);
        assert_eq!(stereo_out[239][0], 0.0);
        assert_eq!(stereo_out[239][1], 0.0);

        let mut stereo_in = vec![[1.0f32, -1.0f32]; 240];
        xfade.fade_in_stereo(&mut stereo_in);
        assert_eq!(stereo_in[0][0], 0.0);
        assert!((stereo_in[239][0] - 1.0).abs() < 1e-6);
        assert!((stereo_in[239][1] + 1.0).abs() < 1e-6);

        // Constant-sum stereo crossfade of identical signals remains flat at 1.0.
        let outgoing = vec![[0.75f32, -0.5f32]; 240];
        let incoming = vec![[0.75f32, -0.5f32]; 240];
        let mut blended = vec![[0.0f32; 2]; 240];
        let written = xfade.crossfade_stereo(&outgoing, &incoming, &mut blended);
        assert_eq!(written, 240);
        for frame in &blended {
            assert!((frame[0] - 0.75).abs() < 1e-5);
            assert!((frame[1] + 0.5).abs() < 1e-5);
        }
    }
}
