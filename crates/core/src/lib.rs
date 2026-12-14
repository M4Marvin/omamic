pub mod media;
pub mod pairing_uri;
pub mod pcm;
pub mod protocol;
pub mod session;
pub mod transport;
pub mod wake;

/// Waits for `future`, or forever when there is none, so a `select!` branch
/// can follow an optional task without a guard and an unwrap.
pub async fn optional<F: Future>(future: Option<F>) -> F::Output {
    match future {
        Some(future) => future.await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[tokio::test]
    async fn paused_time_advances_without_wall_clock() {
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        tokio::time::advance(Duration::from_secs(5)).await;
        assert_eq!(
            tokio::time::Instant::now() - started,
            Duration::from_secs(5)
        );
        // A long sleep in paused time completes by advancing the fake
        // clock, not by waiting in real time.
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(tokio::time::Instant::now() - started >= Duration::from_secs(65));
    }
}
