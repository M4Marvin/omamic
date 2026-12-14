// The Windows shell (tray and pairing window) is the only reader of this
// state; Linux drives the same fields through the server. Keep the read API
// compiled for both and only enforce dead-code on the platform that uses it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
}

/// Commands the shell sends to the desktop coordinator. Every variant is
/// fire-and-forget: sending never blocks the caller and never waits for a
/// reply (the coordinator projects results back through the snapshot).
pub enum UiCommand {
    ActivateQr,
    DeactivateQr,
    ToggleMute,
    Power(PowerEvent),
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The whole UI projection behind ONE mutex: coordinator-side setters write
/// it, shell readers clone values out of it. No nested locks, and the
/// snapshot guard is always dropped before refresh callbacks run.
#[derive(Default)]
struct UiSnapshot {
    connected_phones: BTreeMap<u64, String>,
    rtt_ms: Option<u32>,
    muted: bool,
    mic_level: f32,
    mic_available: bool,
    paired_empty: bool,
    just_paired_phone: Option<String>,
    pairing_uri: Option<String>,
    pairing_endpoint: Option<String>,
    update_version: Option<String>,
    suspended: bool,
}

pub struct UiState {
    snapshot: Mutex<UiSnapshot>,
    /// Created in new() before any coordinator exists: commands sent
    /// before take_command_rx are buffered by the channel itself, so
    /// dropping a pre-bind command is structurally impossible.
    command_tx: mpsc::UnboundedSender<UiCommand>,
    command_rx: Mutex<Option<mpsc::UnboundedReceiver<UiCommand>>>,
    refresh_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl UiState {
    pub fn new(mic_available: bool) -> Arc<Self> {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            snapshot: Mutex::new(UiSnapshot {
                mic_available,
                ..UiSnapshot::default()
            }),
            command_tx,
            command_rx: Mutex::new(Some(command_rx)),
            refresh_cb: Mutex::new(None),
        })
    }

    /// Hands the command receiver to the coordinator event loop (once,
    /// at startup). None only if it was already taken.
    pub fn take_command_rx(&self) -> Option<mpsc::UnboundedReceiver<UiCommand>> {
        lock_unpoisoned(&self.command_rx).take()
    }

    fn send_command(&self, command: UiCommand) {
        let _ = self.command_tx.send(command);
    }

    pub fn set_refresh_callback(&self, cb: impl Fn() + Send + Sync + 'static) {
        *lock_unpoisoned(&self.refresh_cb) = Some(Arc::new(cb));
    }

    pub fn notify_ui(&self) {
        // Clone under the refresh lock and call outside every lock: a
        // callback that touches UiState must not deadlock.
        let cb = lock_unpoisoned(&self.refresh_cb).clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn send_power_event(&self, event: PowerEvent) {
        {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.suspended = matches!(event, PowerEvent::Suspend);
        }
        self.send_command(UiCommand::Power(event));
    }

    pub fn set_connected_conn(&self, conn_id: u64, name: String) {
        lock_unpoisoned(&self.snapshot)
            .connected_phones
            .insert(conn_id, name);
        self.notify_ui();
    }

    /// Removes only conn_id; RTT/mic level reset only when the last phone
    /// goes away, so one phone leaving never blanks another's display.
    pub fn clear_connected_conn(&self, conn_id: u64) {
        let empty = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.connected_phones.remove(&conn_id);
            snapshot.connected_phones.is_empty()
        };
        if empty {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.rtt_ms = None;
            snapshot.mic_level = 0.0;
        }
        self.notify_ui();
    }

    /// The active phone name: the highest connection id wins.
    pub fn connected_phone(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot)
            .connected_phones
            .values()
            .next_back()
            .cloned()
    }

    pub fn set_rtt_ms(&self, rtt: Option<u32>) {
        // RTT updates arrive per packet; only notify on change so the
        // shell is not spammed with PostMessage/tray updates.
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.rtt_ms != rtt;
            if changed {
                snapshot.rtt_ms = rtt;
            }
            changed
        };
        if changed {
            self.notify_ui();
        }
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        lock_unpoisoned(&self.snapshot).rtt_ms
    }

    pub fn is_muted(&self) -> bool {
        lock_unpoisoned(&self.snapshot).muted
    }

    /// Coordinator-side projection: sets the displayed mute state without
    /// re-forwarding a command (the coordinator is the single writer).
    pub fn set_muted(&self, muted: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.muted != muted;
            if changed {
                snapshot.muted = muted;
                if muted {
                    snapshot.mic_level = 0.0;
                }
            }
            changed
        };
        if changed {
            self.notify_ui();
        }
    }

    /// Fire-and-forget: the coordinator flips its authoritative state and
    /// projects it back through set_muted. Unbound, this is a no-op (there
    /// is no local fallback state).
    pub fn toggle_muted(&self) {
        self.send_command(UiCommand::ToggleMute);
    }

    pub fn set_mic_level(&self, level: f32) {
        let mut snapshot = lock_unpoisoned(&self.snapshot);
        snapshot.mic_level = if snapshot.muted {
            0.0
        } else {
            level.clamp(0.0, 1.0)
        };
    }

    pub fn mic_level(&self) -> f32 {
        lock_unpoisoned(&self.snapshot).mic_level
    }

    pub fn set_mic_available(&self, available: bool) {
        lock_unpoisoned(&self.snapshot).mic_available = available;
        self.notify_ui();
    }

    pub fn mic_available(&self) -> bool {
        lock_unpoisoned(&self.snapshot).mic_available
    }

    pub fn set_paired_empty(&self, empty: bool) {
        lock_unpoisoned(&self.snapshot).paired_empty = empty;
    }

    pub fn paired_empty(&self) -> bool {
        lock_unpoisoned(&self.snapshot).paired_empty
    }

    /// Fire-and-forget QR activation: the coordinator mints the token,
    /// activates it in DesktopCore, and projects the canonical pairing URI
    /// back through set_pairing_info.
    pub fn activate_qr_pairing(&self) {
        self.send_command(UiCommand::ActivateQr);
    }

    pub fn deactivate_qr_pairing(&self) {
        self.send_command(UiCommand::DeactivateQr);
    }

    pub fn set_just_paired_phone(&self, phone: Option<String>) {
        lock_unpoisoned(&self.snapshot).just_paired_phone = phone;
        self.notify_ui();
    }

    pub fn just_paired_phone(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot).just_paired_phone.clone()
    }

    pub fn set_pairing_info(&self, uri: Option<String>, endpoint: Option<String>) {
        {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.pairing_uri = uri;
            snapshot.pairing_endpoint = endpoint;
        }
        self.notify_ui();
    }

    /// Clears only the pairing URI (preserving the endpoint for
    /// display), notifying only if it was present.
    pub fn clear_pairing_uri(&self) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.pairing_uri.is_some();
            snapshot.pairing_uri = None;
            changed
        };
        if changed {
            self.notify_ui();
        }
    }

    pub fn pairing_uri(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot).pairing_uri.clone()
    }

    pub fn pairing_endpoint(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot).pairing_endpoint.clone()
    }

    pub fn set_update_version(&self, version: Option<String>) {
        lock_unpoisoned(&self.snapshot).update_version = version;
        self.notify_ui();
    }

    pub fn update_version(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot).update_version.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnecting_first_phone_does_not_clear_second_phone() {
        let ui = UiState::new(true);
        ui.set_connected_conn(1, "Phone A".into());
        ui.set_connected_conn(2, "Phone B".into());
        ui.set_rtt_ms(Some(42));
        ui.set_mic_level(0.5);
        assert_eq!(ui.connected_phone().as_deref(), Some("Phone B"));
        ui.clear_connected_conn(1);
        assert_eq!(ui.connected_phone().as_deref(), Some("Phone B"));
        assert_eq!(ui.rtt_ms(), Some(42), "second phone keeps its RTT");
        assert_eq!(ui.mic_level(), 0.5, "second phone keeps its mic level");
        ui.clear_connected_conn(2);
        assert_eq!(ui.connected_phone(), None);
        assert_eq!(ui.rtt_ms(), None);
        assert_eq!(ui.mic_level(), 0.0);
    }

    #[test]
    fn bound_commands_are_non_blocking_and_complete() {
        let ui = UiState::new(true);
        let mut rx = ui.take_command_rx().expect("command receiver present");
        // Unbounded sends enqueue synchronously, so try_recv is exact.
        ui.activate_qr_pairing();
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::ActivateQr)),
            "activate must emit UiCommand::ActivateQr"
        );
        ui.deactivate_qr_pairing();
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::DeactivateQr)),
            "deactivate must emit UiCommand::DeactivateQr"
        );
        ui.toggle_muted();
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::ToggleMute)),
            "toggle_muted must emit UiCommand::ToggleMute"
        );
        ui.send_power_event(PowerEvent::Suspend);
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::Power(PowerEvent::Suspend))),
            "send_power_event must emit UiCommand::Power"
        );
        assert!(
            lock_unpoisoned(&ui.snapshot).suspended,
            "suspend is projected into the snapshot"
        );
        ui.send_power_event(PowerEvent::Resume);
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::Power(PowerEvent::Resume))),
            "resume must emit UiCommand::Power"
        );
        assert!(
            !lock_unpoisoned(&ui.snapshot).suspended,
            "resume clears the snapshot suspended flag"
        );
    }

    #[test]
    fn unbound_commands_have_no_local_fallback() {
        let ui = UiState::new(true);
        // No coordinator bound: commands go nowhere and local projection
        // state is untouched (no legacy local token minting or mute flip).
        ui.activate_qr_pairing();
        ui.deactivate_qr_pairing();
        ui.toggle_muted();
        assert_eq!(ui.pairing_uri(), None, "no token is minted locally");
        assert!(!ui.is_muted(), "mute is projected by the coordinator only");
        ui.send_power_event(PowerEvent::Suspend);
        assert!(
            lock_unpoisoned(&ui.snapshot).suspended,
            "power projection still updates the snapshot"
        );
    }

    #[test]
    fn snapshot_projection_setters_round_trip() {
        let ui = UiState::new(true);
        assert!(ui.mic_available());
        ui.set_mic_level(0.5);
        assert_eq!(ui.mic_level(), 0.5);
        ui.set_muted(true);
        assert!(ui.is_muted());
        assert_eq!(ui.mic_level(), 0.0, "muting zeroes the displayed level");
        ui.set_muted(false);
        ui.set_mic_available(false);
        assert!(!ui.mic_available());
        ui.set_paired_empty(true);
        assert!(ui.paired_empty());
        ui.set_just_paired_phone(Some("Kitchen".into()));
        assert_eq!(ui.just_paired_phone().as_deref(), Some("Kitchen"));
        ui.set_pairing_info(
            Some(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.0.2.1&port=47165&fp=abc&name=PC"
                    .into(),
            ),
            Some("192.0.2.1:47165".into()),
        );
        assert_eq!(
            ui.pairing_uri().as_deref(),
            Some("https://omamic.m4marvin.com/pair#v=3&ip=192.0.2.1&port=47165&fp=abc&name=PC")
        );
        assert_eq!(ui.pairing_endpoint().as_deref(), Some("192.0.2.1:47165"));
        ui.set_pairing_info(None, Some("192.0.2.2:47165".into()));
        assert_eq!(ui.pairing_uri(), None);
        assert_eq!(ui.pairing_endpoint().as_deref(), Some("192.0.2.2:47165"));
        ui.set_update_version(Some("1.2.3".into()));
        assert_eq!(ui.update_version().as_deref(), Some("1.2.3"));
    }

    #[test]
    fn pre_bind_activate_qr_command_is_buffered_until_coordinator_takes_rx() {
        let ui = UiState::new(true);
        ui.activate_qr_pairing();
        let mut rx = ui
            .take_command_rx()
            .expect("command receiver present for the coordinator");
        assert!(
            matches!(rx.try_recv(), Ok(UiCommand::ActivateQr)),
            "pre-bind ActivateQr must be buffered in the channel"
        );
    }

    #[test]
    fn set_rtt_ms_only_notifies_when_value_changes() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let ui = UiState::new(true);
        let count = std::sync::Arc::new(AtomicU64::new(0));
        let counter = count.clone();
        ui.set_refresh_callback(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        ui.set_rtt_ms(Some(12));
        ui.set_rtt_ms(Some(12));
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "duplicate RTT must not notify"
        );
        ui.set_rtt_ms(Some(15));
        assert_eq!(count.load(Ordering::SeqCst), 2, "changed RTT must notify");
    }
}
