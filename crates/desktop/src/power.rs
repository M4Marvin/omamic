#![cfg(target_os = "linux")]
//! systemd-logind suspend/resume watcher: translates PrepareForSleep
//! into UiState power events the coordinator consumes. The system bus
//! may not exist (containers, minimal images); that must never keep the
//! daemon from starting, so every failure path just logs and returns.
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

pub fn spawn_logind_watcher(ui: Arc<UiState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let connection = match zbus::Connection::system().await {
            Ok(connection) => connection,
            Err(error) => {
                warning!(
                    "logind watcher: system bus unavailable ({error}); suspend events disabled"
                );
                return;
            }
        };
        let manager = match ManagerProxy::new(&connection).await {
            Ok(manager) => manager,
            Err(error) => {
                warning!("logind watcher: login1 unavailable ({error}); suspend events disabled");
                return;
            }
        };
        let mut signals = match manager.receive_prepare_for_sleep().await {
            Ok(signals) => signals,
            Err(error) => {
                warning!(
                    "logind watcher: cannot subscribe to PrepareForSleep ({error}); suspend events disabled"
                );
                return;
            }
        };
        while let Some(signal) = signals.next().await {
            match signal.args() {
                Ok(args) => ui.send_power_event(power_event(args.going_to_sleep)),
                Err(error) => {
                    warning!("logind watcher: PrepareForSleep signal without arguments ({error})");
                }
            }
        }
        warning!("logind watcher: PrepareForSleep stream ended; suspend events disabled");
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_for_sleep_flag_maps_to_power_events() {
        assert_eq!(power_event(true), PowerEvent::Suspend);
        assert_eq!(power_event(false), PowerEvent::Resume);
    }
}
