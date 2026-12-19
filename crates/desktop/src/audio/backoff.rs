use std::time::Duration;

pub const RESET_AFTER: Duration = Duration::from_secs(30);
pub const MAX_DELAY_MS: u64 = 5_000;

#[derive(Default)]
pub struct Backoff {
    attempt: u32,
}
impl Backoff {
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
    pub fn delay_for(attempt: u32, jitter_sample: u64) -> Duration {
        let base_ms = (250_u64 << attempt.min(5)).min(MAX_DELAY_MS);
        let jitter = jitter_sample % (base_ms / 4 + 1);
        Duration::from_millis(base_ms - base_ms / 4 + jitter)
    }
    pub fn next(&mut self) -> Duration {
        let delay = Self::delay_for(self.attempt, jitter_sample());
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}
fn jitter_sample() -> u64 {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_ok() {
        u64::from_ne_bytes(bytes)
    } else {
        0
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn delay_for_is_deterministic_and_saturates_past_attempt_five() {
        for attempt in [0, 1, 2, 3, 4, 5, 6, 100, u32::MAX] {
            let base_ms = (250_u64 << attempt.min(5)).min(MAX_DELAY_MS);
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
                assert!(
                    delay <= Duration::from_secs(5),
                    "attempt {attempt} sample {sample} exceeded 5s cap: {delay:?}"
                );
            }
            if attempt >= 5 {
                assert_eq!(Backoff::delay_for(attempt, 42), Backoff::delay_for(5, 42));
            }
        }
    }

    #[test]
    fn delay_for_exact_values() {
        for (attempt, minimum, maximum) in [
            (0, 188, 250),
            (1, 375, 500),
            (2, 750, 1_000),
            (3, 1_500, 2_000),
            (4, 3_000, 4_000),
            (5, 3_750, 5_000),
            (6, 3_750, 5_000),
            (u32::MAX, 3_750, 5_000),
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
            let base_ms = (250_u64 << attempt.min(5)).min(MAX_DELAY_MS);
            let delay = backoff.next();
            assert_eq!(backoff.attempt, attempt + 1);
            assert!((base_ms - base_ms / 4..=base_ms).contains(&(delay.as_millis() as u64)));
        }
        for _ in 0..100 {
            let delay = backoff.next();
            assert!((3_750..=5_000).contains(&(delay.as_millis() as u64)));
        }
    }

    proptest! {
        #[test]
        fn delay_for_stays_in_bounds_for_any_attempt_and_sample(
            attempt in any::<u32>(),
            sample in any::<u64>()
        ) {
            let base_ms = (250_u64 << attempt.min(5)).min(MAX_DELAY_MS);
            let delay = Backoff::delay_for(attempt, sample);
            prop_assert!(delay >= Duration::from_millis(base_ms - base_ms / 4));
            prop_assert!(delay <= Duration::from_millis(base_ms));
            prop_assert!(delay <= Duration::from_secs(5));
        }
    }
}
