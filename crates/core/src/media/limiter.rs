//! Symmetric output sanitizer + soft limiter shared by every receiver
//! output path. Allocation-free and stateless by design: `reset()` is a
//! no-op, so a fresh instance is indistinguishable from a reset one and no
//! stale gain state can survive a stream reset.
/// Soft-clip knee: samples up to this pass through untouched.
pub const KNEE: f32 = 0.95;
/// Absolute ceiling enforced on every output sample.
pub const CEILING: f32 = 1.0;
/// Pre-ASRC spike clamp bound.
pub const PRE_ASRC_CLAMP: f32 = 4.0;

/// Sanitizes one sample before it enters the resampler: non-finite values
/// become silence and extreme spikes are clamped, so a single bad frame can
/// never poison the ASRC sinc history.
pub fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-PRE_ASRC_CLAMP, PRE_ASRC_CLAMP)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputLimiter;

impl OutputLimiter {
    pub fn new() -> Self {
        Self
    }
    /// Stateless by construction; reset equals a fresh instance.
    pub fn reset(&self) {}
    /// One sample through the sanitizer + soft clipper. The result is
    /// always finite and within `[-CEILING, CEILING]`.
    pub fn process(&self, sample: f32) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let magnitude = sample.abs();
        if magnitude <= KNEE {
            return sample;
        }
        let compressed = KNEE + (CEILING - KNEE) * ((magnitude - KNEE) / (CEILING - KNEE)).tanh();
        compressed.min(CEILING).copysign(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn limiter_bounds_known_values_and_reset_is_fresh() {
        let limiter = OutputLimiter::new();
        for input in [
            0.0f32,
            -0.5,
            0.5,
            -1.0,
            1.0,
            -16.0,
            16.0,
            -1e9,
            1e9,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let out = limiter.process(input);
            assert!(out.is_finite(), "{input} -> {out}");
            assert!(out.abs() <= CEILING, "{input} -> {out}");
        }
        assert_eq!(limiter.process(0.5), 0.5);
        assert_eq!(limiter.process(f32::NAN), 0.0);
        let used = OutputLimiter::new();
        for _ in 0..100 {
            used.process(f32::NAN);
            used.process(1e9);
        }
        used.reset();
        for input in [0.0f32, 0.25, -0.75, 3.0, f32::NAN] {
            assert_eq!(used.process(input), OutputLimiter::new().process(input));
        }
    }

    proptest! {
        #[test]
        fn limiter_output_is_always_finite_and_bounded(sample in any::<f32>()) {
            let out = OutputLimiter::new().process(sample);
            prop_assert!(out.is_finite());
            prop_assert!(out.abs() <= CEILING);
            prop_assert!(sanitize_sample(sample).abs() <= PRE_ASRC_CLAMP);
            prop_assert!(sanitize_sample(sample) == 0.0 || sanitize_sample(sample).is_finite());
        }
    }
}
