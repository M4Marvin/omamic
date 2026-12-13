use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Exponential reconnect delay with jitter, used by every audio backend so a
/// dead sound server cannot be hammered in a tight loop.
#[derive(Default)]
pub struct Backoff {
    attempt: u32,
}
impl Backoff {
    pub fn next(&mut self) -> Duration {
        let base_ms = 250_u64 << self.attempt.min(5);
        self.attempt = self.attempt.saturating_add(1);
        let jitter = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64
            % (base_ms / 4 + 1);
        Duration::from_millis(base_ms - base_ms / 4 + jitter)
    }
}
