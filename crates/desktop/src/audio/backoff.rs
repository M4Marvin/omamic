use crate::log::warning;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A serve that stayed healthy this long earns a fresh backoff.
pub const RESET_AFTER: Duration = Duration::from_secs(30);

/// Exponential reconnect delay with jitter, used by every audio backend so a
/// dead sound server cannot be hammered in a tight loop.
#[derive(Default)]
pub struct Backoff {
    attempt: u32,
}
impl Backoff {
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
    /// Pure jittered delay for `attempt`: base 250ms doubling up to attempt
    /// 5, minus a quarter, plus `jitter_sample` modulo a quarter of the base.
    /// Saturates for attempts beyond 5, so any u32 attempt is safe.
    pub fn delay_for(attempt: u32, jitter_sample: u64) -> Duration {
        let base_ms = 250_u64 << attempt.min(5);
        let jitter = jitter_sample % (base_ms / 4 + 1);
        Duration::from_millis(base_ms - base_ms / 4 + jitter)
    }
    pub fn next(&mut self) -> Duration {
        let delay = Self::delay_for(self.attempt, jitter_sample());
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}
/// OS entropy for jitter. On failure (warned once) it falls back to a
/// wall-clock mix so delays still spread instead of collapsing to zero.
fn jitter_sample() -> u64 {
    let mut bytes = [0u8; 8];
    match getrandom::fill(&mut bytes) {
        Ok(()) => u64::from_ne_bytes(bytes),
        Err(error) => {
            static WARNED: AtomicBool = AtomicBool::new(false);
            if !WARNED.swap(true, Ordering::Relaxed) {
                warning!("backoff jitter entropy unavailable ({error}); mixing wall clock");
            }
            let since_epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            since_epoch.subsec_nanos() as u64
                ^ since_epoch.as_secs().wrapping_mul(0x9E37_79B9_7F4A_7C15)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn delay_for_is_deterministic_and_saturates_past_attempt_five() {
        for attempt in [0, 1, 2, 3, 4, 5, 6, 100, u32::MAX] {
            let base_ms = 250_u64 << attempt.min(5);
            let minimum = Duration::from_millis(base_ms - base_ms / 4);
            assert_eq!(Backoff::delay_for(attempt, 0), minimum);
            assert_eq!(
                Backoff::delay_for(attempt, 0),
                Backoff::delay_for(attempt, 0)
            );
            for sample in [1, base_ms / 4, base_ms / 4 + 1, u64::MAX] {
                let delay = Backoff::delay_for(attempt, sample);
                assert!(
                    delay >= minimum,
                    "attempt {attempt} sample {sample}: {delay:?}"
                );
                assert!(
                    delay <= Duration::from_millis(base_ms),
                    "attempt {attempt} sample {sample}: {delay:?}"
                );
            }
            if attempt >= 5 {
                assert_eq!(Backoff::delay_for(attempt, 42), Backoff::delay_for(5, 42));
            }
        }
    }

    #[test]
    fn delay_for_exact_values() {
        // (attempt, minimum_ms, maximum_ms): base doubles 250..8000 then saturates.
        for (attempt, minimum, maximum) in [
            (0, 188, 250),
            (1, 375, 500),
            (2, 750, 1_000),
            (3, 1_500, 2_000),
            (4, 3_000, 4_000),
            (5, 6_000, 8_000),
            (6, 6_000, 8_000),
            (u32::MAX, 6_000, 8_000),
        ] {
            let span = maximum - minimum;
            assert_eq!(
                Backoff::delay_for(attempt, 0),
                Duration::from_millis(minimum),
                "attempt {attempt} sample 0"
            );
            assert_eq!(
                Backoff::delay_for(attempt, 1),
                Duration::from_millis(minimum + 1),
                "attempt {attempt} sample 1"
            );
            assert_eq!(
                Backoff::delay_for(attempt, span),
                Duration::from_millis(maximum),
                "attempt {attempt} sample at span"
            );
            assert_eq!(
                Backoff::delay_for(attempt, span + 1),
                Duration::from_millis(minimum),
                "attempt {attempt} sample wraps past the span"
            );
            assert_eq!(
                Backoff::delay_for(attempt, u64::MAX),
                Duration::from_millis(minimum + u64::MAX % (span + 1)),
                "attempt {attempt} sample MAX"
            );
        }
    }

    #[test]
    fn next_advances_attempt_and_saturates() {
        let mut backoff = Backoff::default();
        for attempt in 0..10u32 {
            let base_ms = 250_u64 << attempt.min(5);
            let delay = backoff.next();
            assert_eq!(backoff.attempt, attempt + 1);
            assert!((base_ms - base_ms / 4..=base_ms).contains(&(delay.as_millis() as u64)));
        }
        for _ in 0..100 {
            let delay = backoff.next();
            assert!((6_000..=8_000).contains(&(delay.as_millis() as u64)));
        }
    }

    proptest! {
        #[test]
        fn delay_for_stays_in_bounds_for_any_attempt_and_sample(
            attempt in any::<u32>(),
            sample in any::<u64>()
        ) {
            let base_ms = 250_u64 << attempt.min(5);
            let delay = Backoff::delay_for(attempt, sample);
            prop_assert!(delay >= Duration::from_millis(base_ms - base_ms / 4));
            prop_assert!(delay <= Duration::from_millis(base_ms));
        }
    }
}
