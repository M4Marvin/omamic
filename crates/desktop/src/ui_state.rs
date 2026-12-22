#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
}

pub enum UiCommand {
    ActivateQr,
    DeactivateQr,
    ToggleMute,
    Power(PowerEvent),
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct StatusTelemetry {
    pub connected_phone: Option<String>,
    pub connected_count: usize,
    pub rtt_ms: Option<u32>,
    pub muted: bool,
    pub mic_available: bool,
    pub mic_live: bool,
    pub pc_listening: bool,
    pub active_endpoint: Option<String>,
    pub audio_state: String,
    pub overruns: u64,
    pub underruns: u64,
    pub drops: u64,
    pub skew_ppm: f64,
    pub suspended: bool,
}

#[derive(Default)]
struct UiSnapshot {
    connected_phones: BTreeMap<u64, String>,
    rtt_ms: Option<u32>,
    muted: bool,
    mic_level: f32,
    mic_available: bool,
    mic_active: bool,
    mic_live: bool,
    pc_listening: bool,
    active_endpoint: Option<String>,
    audio_state: String,
    overruns: u64,
    underruns: u64,
    drops: u64,
    skew_ppm: f64,
    paired_empty: bool,
    just_paired_phone: Option<String>,
    pairing_uri: Option<String>,
    pairing_endpoint: Option<String>,
    update_version: Option<String>,
    suspended: bool,
}

pub struct UiState {
    snapshot: Mutex<UiSnapshot>,
    changes_tx: watch::Sender<u64>,
    reload_requested: AtomicBool,
    stop_requested: AtomicBool,

    command_tx: mpsc::UnboundedSender<UiCommand>,
    command_rx: Mutex<Option<mpsc::UnboundedReceiver<UiCommand>>>,
    refresh_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl UiState {
    pub fn new(mic_available: bool) -> Arc<Self> {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (changes_tx, _changes_rx) = watch::channel(0u64);
        Arc::new(Self {
            snapshot: Mutex::new(UiSnapshot {
                mic_available,
                audio_state: "stopped".to_string(),
                ..UiSnapshot::default()
            }),
            changes_tx,
            reload_requested: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            command_tx,
            command_rx: Mutex::new(Some(command_rx)),
            refresh_cb: Mutex::new(None),
        })
    }

    pub fn subscribe_changes(&self) -> watch::Receiver<u64> {
        self.changes_tx.subscribe()
    }

    fn bump_change(&self) {
        self.changes_tx.send_modify(|seq| {
            *seq = seq.wrapping_add(1);
        });
    }

    pub fn status_telemetry(&self) -> StatusTelemetry {
        let snapshot = lock_unpoisoned(&self.snapshot);
        StatusTelemetry {
            connected_phone: snapshot.connected_phones.values().next_back().cloned(),
            connected_count: snapshot.connected_phones.len(),
            rtt_ms: snapshot.rtt_ms,
            muted: snapshot.muted,
            mic_available: snapshot.mic_available,
            mic_live: snapshot.mic_live,
            pc_listening: snapshot.pc_listening,
            active_endpoint: snapshot.active_endpoint.clone(),
            audio_state: snapshot.audio_state.clone(),
            overruns: snapshot.overruns,
            underruns: snapshot.underruns,
            drops: snapshot.drops,
            skew_ppm: snapshot.skew_ppm,
            suspended: snapshot.suspended,
        }
    }

    /// Requests a soft reload. Deferred from `UiCommand` until `coordinator.rs`
    /// handles the new variant in Wave 1C.
    pub fn request_reload(&self) {
        self.reload_requested.store(true, Ordering::Release);
        self.bump_change();
    }

    #[cfg(test)]
    pub fn take_reload_requested(&self) -> bool {
        self.reload_requested.swap(false, Ordering::AcqRel)
    }

    /// Requests a graceful stop. Deferred from `UiCommand` until `coordinator.rs`
    /// handles the new variant in Wave 1C.
    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Release);
        self.bump_change();
    }

    #[cfg(test)]
    pub fn take_stop_requested(&self) -> bool {
        self.stop_requested.swap(false, Ordering::AcqRel)
    }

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
        let cb = lock_unpoisoned(&self.refresh_cb).clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn send_power_event(&self, event: PowerEvent) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let suspended = matches!(event, PowerEvent::Suspend);
            let changed = snapshot.suspended != suspended;
            snapshot.suspended = suspended;
            changed
        };
        if changed {
            self.bump_change();
        }
        self.send_command(UiCommand::Power(event));
    }

    pub fn set_connected_conn(&self, conn_id: u64, name: String) {
        lock_unpoisoned(&self.snapshot)
            .connected_phones
            .insert(conn_id, name);
        self.bump_change();
        self.notify_ui();
    }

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
        self.bump_change();
        self.notify_ui();
    }

    pub fn connected_phone(&self) -> Option<String> {
        lock_unpoisoned(&self.snapshot)
            .connected_phones
            .values()
            .next_back()
            .cloned()
    }

    pub fn set_rtt_ms(&self, rtt: Option<u32>) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.rtt_ms != rtt;
            if changed {
                snapshot.rtt_ms = rtt;
            }
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        lock_unpoisoned(&self.snapshot).rtt_ms
    }

    pub fn is_muted(&self) -> bool {
        lock_unpoisoned(&self.snapshot).muted
    }

    pub fn set_muted(&self, muted: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let next_live = snapshot.mic_active && !muted;
            let changed = snapshot.muted != muted || snapshot.mic_live != next_live;
            if changed {
                snapshot.muted = muted;
                snapshot.mic_live = next_live;
                if muted {
                    snapshot.mic_level = 0.0;
                }
            }
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn toggle_muted(&self) {
        self.send_command(UiCommand::ToggleMute);
    }

    pub fn set_mic_level(&self, level: f32) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let next = if snapshot.muted {
                0.0
            } else {
                level.clamp(0.0, 1.0)
            };
            let changed = snapshot.mic_level.to_bits() != next.to_bits();
            snapshot.mic_level = next;
            changed
        };
        if changed {
            self.bump_change();
        }
    }

    pub fn mic_level(&self) -> f32 {
        lock_unpoisoned(&self.snapshot).mic_level
    }

    pub fn set_mic_available(&self, available: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.mic_available != available;
            snapshot.mic_available = available;
            changed
        };
        if changed {
            self.bump_change();
        }
        self.notify_ui();
    }

    pub fn mic_available(&self) -> bool {
        lock_unpoisoned(&self.snapshot).mic_available
    }

    pub fn set_mic_live(&self, live: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let next_live = live && !snapshot.muted;
            let changed = snapshot.mic_active != live || snapshot.mic_live != next_live;
            snapshot.mic_active = live;
            snapshot.mic_live = next_live;
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn mic_active(&self) -> bool {
        lock_unpoisoned(&self.snapshot).mic_active
    }

    pub fn mic_live(&self) -> bool {
        lock_unpoisoned(&self.snapshot).mic_live
    }

    pub fn set_pc_listening(&self, listening: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.pc_listening != listening;
            snapshot.pc_listening = listening;
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn pc_listening(&self) -> bool {
        lock_unpoisoned(&self.snapshot).pc_listening
    }

    pub fn set_active_endpoint(&self, endpoint: Option<String>) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.active_endpoint != endpoint;
            snapshot.active_endpoint = endpoint;
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn set_audio_state(&self, state: impl Into<String>) {
        let state = state.into();
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.audio_state != state;
            snapshot.audio_state = state;
            changed
        };
        if changed {
            self.bump_change();
            self.notify_ui();
        }
    }

    pub fn record_overrun(&self, count: u64) {
        if count == 0 {
            return;
        }
        {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.overruns = snapshot.overruns.saturating_add(count);
        }
        self.bump_change();
    }

    pub fn record_underrun(&self, count: u64) {
        if count == 0 {
            return;
        }
        {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.underruns = snapshot.underruns.saturating_add(count);
        }
        self.bump_change();
    }

    pub fn record_drop(&self, count: u64) {
        if count == 0 {
            return;
        }
        {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            snapshot.drops = snapshot.drops.saturating_add(count);
        }
        self.bump_change();
    }

    pub fn set_skew_ppm(&self, skew_ppm: f64) {
        let next = if skew_ppm.is_finite() { skew_ppm } else { 0.0 };
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.skew_ppm.to_bits() != next.to_bits();
            snapshot.skew_ppm = next;
            changed
        };
        if changed {
            self.bump_change();
        }
    }

    pub fn set_paired_empty(&self, empty: bool) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.paired_empty != empty;
            snapshot.paired_empty = empty;
            changed
        };
        if changed {
            self.bump_change();
        }
    }

    #[cfg(test)]
    pub fn paired_empty(&self) -> bool {
        lock_unpoisoned(&self.snapshot).paired_empty
    }

    pub fn activate_qr_pairing(&self) {
        self.send_command(UiCommand::ActivateQr);
    }

    pub fn deactivate_qr_pairing(&self) {
        self.send_command(UiCommand::DeactivateQr);
    }

    pub fn set_just_paired_phone(&self, phone: Option<String>) {
        lock_unpoisoned(&self.snapshot).just_paired_phone = phone;
        self.bump_change();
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
        self.bump_change();
        self.notify_ui();
    }

    pub fn clear_pairing_uri(&self) {
        let changed = {
            let mut snapshot = lock_unpoisoned(&self.snapshot);
            let changed = snapshot.pairing_uri.is_some();
            snapshot.pairing_uri = None;
            changed
        };
        if changed {
            self.bump_change();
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
        self.bump_change();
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

    #[test]
    fn status_telemetry_and_change_watch_track_mutations() {
        let ui = UiState::new(true);
        let mut rx = ui.subscribe_changes();
        let initial = *rx.borrow();
        assert_eq!(ui.status_telemetry().audio_state, "stopped");

        ui.set_connected_conn(1, "Phone A".into());
        ui.set_connected_conn(2, "Phone B".into());
        ui.set_rtt_ms(Some(18));
        ui.set_mic_live(true);
        ui.set_pc_listening(true);
        ui.set_active_endpoint(Some("alsa_output.default".into()));
        ui.set_audio_state("running");
        ui.record_overrun(2);
        ui.record_underrun(3);
        ui.record_drop(4);
        ui.record_drop(0);
        ui.set_skew_ppm(42.5);
        ui.set_skew_ppm(f64::NAN);

        let after = *rx.borrow_and_update();
        assert!(after > initial, "change watch sequence must advance");

        let telemetry = ui.status_telemetry();
        assert_eq!(
            telemetry,
            StatusTelemetry {
                connected_phone: Some("Phone B".into()),
                connected_count: 2,
                rtt_ms: Some(18),
                muted: false,
                mic_available: true,
                mic_live: true,
                pc_listening: true,
                active_endpoint: Some("alsa_output.default".into()),
                audio_state: "running".into(),
                overruns: 2,
                underruns: 3,
                drops: 4,
                skew_ppm: 0.0,
                suspended: false,
            }
        );

        let json = serde_json::to_string(&telemetry).expect("serialize telemetry");
        let decoded: StatusTelemetry = serde_json::from_str(&json).expect("deserialize telemetry");
        assert_eq!(decoded, telemetry);

        ui.request_reload();
        assert!(ui.take_reload_requested());
        assert!(!ui.take_reload_requested());
        ui.request_stop();
        assert!(ui.take_stop_requested());
        assert!(!ui.take_stop_requested());
    }

    #[test]
    fn set_active_endpoint_updates_snapshot_and_notifies_changes() {
        let ui = UiState::new(true);
        let mut rx = ui.subscribe_changes();
        let initial = *rx.borrow();
        assert_eq!(ui.status_telemetry().active_endpoint, None);

        ui.set_active_endpoint(Some("System default".into()));
        let after_set = *rx.borrow_and_update();
        assert!(after_set > initial);
        assert_eq!(
            ui.status_telemetry().active_endpoint.as_deref(),
            Some("System default")
        );

        ui.set_active_endpoint(Some("System default".into()));
        assert_eq!(
            *rx.borrow(),
            after_set,
            "unchanged endpoint must not bump change sequence"
        );

        ui.set_active_endpoint(None);
        let after_clear = *rx.borrow_and_update();
        assert!(after_clear > after_set);
        assert_eq!(ui.status_telemetry().active_endpoint, None);
    }

    #[test]
    fn set_muted_gates_mic_live_while_preserving_mic_active() {
        let ui = UiState::new(true);
        let mut rx = ui.subscribe_changes();
        let initial = *rx.borrow();

        ui.set_muted(true);
        assert!(!ui.mic_active());
        assert!(!ui.mic_live());
        let after_idle_mute = *rx.borrow_and_update();
        assert!(after_idle_mute > initial);

        ui.set_muted(false);
        assert!(!ui.mic_active());
        assert!(!ui.mic_live());

        ui.set_mic_live(true);
        assert!(ui.mic_active());
        assert!(ui.mic_live());

        let before_mute = *rx.borrow_and_update();
        ui.set_muted(true);
        assert!(ui.mic_active());
        assert!(!ui.mic_live());
        assert!(*rx.borrow_and_update() > before_mute);

        ui.set_muted(false);
        assert!(ui.mic_active());
        assert!(ui.mic_live());

        ui.set_mic_live(false);
        assert!(!ui.mic_active());
        assert!(!ui.mic_live());
    }
}
