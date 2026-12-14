#![cfg(target_os = "linux")]
//! systemd-logind suspend/resume watcher: translates PrepareForSleep
//! into UiState power events the coordinator consumes. The system bus
//! may not exist (containers, minimal images); that must never wedge
//! the daemon, so failures retry with backoff and a stream that dies
//! while suspended synthesizes a Resume instead of leaving the
//! coordinator parked in the suspended state forever.
use crate::log::warning;
use crate::ui_state::{PowerEvent, UiState};
use futures_lite::StreamExt;
use std::sync::Arc;
use zbus::proxy;

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Manager {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, going_to_sleep: bool) -> zbus::Result<()>;
}

/// Pure mapping of the PrepareForSleep argument to a power event.
fn power_event(going_to_sleep: bool) -> PowerEvent {
    if going_to_sleep {
        PowerEvent::Suspend
    } else {
        PowerEvent::Resume
    }
}

/// Drives one PrepareForSleep value stream into UiState power events.
/// If the stream ends while suspended, a synthetic Resume is emitted
/// so the coordinator can never wedge in the suspended state.
async fn drive_power_stream<S>(mut stream: S, ui: &Arc<UiState>)
where
    S: futures_lite::Stream<Item = bool> + Unpin,
{
    let mut suspended = false;
    while let Some(going_to_sleep) = stream.next().await {
        suspended = going_to_sleep;
        ui.send_power_event(power_event(going_to_sleep));
    }
    if suspended {
        warning!("logind watcher: stream ended while suspended; emitting synthetic Resume");
        ui.send_power_event(PowerEvent::Resume);
    }
}

pub fn spawn_logind_watcher(ui: Arc<UiState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut outage_logged = false;
        loop {
            let connection = match zbus::Connection::system().await {
                Ok(connection) => connection,
                Err(error) => {
                    if !outage_logged {
                        warning!(
                            "logind watcher: system bus unavailable ({error}); retrying every 5s"
                        );
                        outage_logged = true;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    continue;
                }
            };
            let manager = match ManagerProxy::new(&connection).await {
                Ok(manager) => manager,
                Err(error) => {
                    if !outage_logged {
                        warning!("logind watcher: login1 unavailable ({error}); retrying every 5s");
                        outage_logged = true;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    continue;
                }
            };
            let signals = match manager.receive_prepare_for_sleep().await {
                Ok(signals) => signals,
                Err(error) => {
                    if !outage_logged {
                        warning!(
                            "logind watcher: cannot subscribe to PrepareForSleep ({error}); retrying every 5s"
                        );
                        outage_logged = true;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    continue;
                }
            };
            outage_logged = false;
            let values =
                futures_lite::StreamExt::filter_map(signals, |signal| match signal.args() {
                    Ok(args) => Some(args.going_to_sleep),
                    Err(error) => {
                        warning!(
                            "logind watcher: PrepareForSleep signal without arguments ({error})"
                        );
                        None
                    }
                });
            drive_power_stream(values, &ui).await;
            warning!("logind watcher: PrepareForSleep stream ended; reconnecting in 5s");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::UiCommand;

    #[test]
    fn prepare_for_sleep_flag_maps_to_power_events() {
        assert_eq!(power_event(true), PowerEvent::Suspend);
        assert_eq!(power_event(false), PowerEvent::Resume);
    }

    #[tokio::test]
    async fn stream_drop_while_suspended_emits_synthetic_resume() {
        let ui = UiState::new(true);
        let mut rx = ui.take_command_rx().expect("command receiver present");
        drive_power_stream(futures_lite::stream::iter([true]), &ui).await;
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::Power(PowerEvent::Suspend))),
            "stream value true must emit Suspend"
        );
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::Power(PowerEvent::Resume))),
            "stream end while suspended must emit a synthetic Resume"
        );
    }
}
