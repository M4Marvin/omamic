// The Windows shell (tray and pairing window) is the only reader of this
// state; Linux drives the same fields through the server. Keep the read API
// compiled for both and only enforce dead-code on the platform that uses it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// A single-use QR pairing token, valid for five minutes.
struct QrToken {
    token: String,
    expires_at: Instant,
}

use omamic_core::session::constant_time_eq;

#[allow(dead_code)] // Only the Windows pairing window drives activation.
const QR_TOKEN_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
}

/// Commands the Windows/Linux shell sends to the desktop coordinator.
/// When a coordinator is bound these are the single writer path; unbound
/// `UiState` keeps its legacy local behaviour (until the Phase 2B cutover).
pub enum UiCommand {
    ActivateQr(tokio::sync::oneshot::Sender<std::io::Result<String>>),
    DeactivateQr,
    ToggleMute,
    Power(PowerEvent),
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Synthetic connection id for the legacy single-phone `set_connected`
/// API. Real coordinator connection ids start at 1, so a live phone always
/// wins over this placeholder in `connected_phone()`.
const LEGACY_CONN_ID: u64 = 0;

pub struct UiState {
    connected_phones: Mutex<BTreeMap<u64, String>>,
    command_tx: Mutex<Option<mpsc::UnboundedSender<UiCommand>>>,
    rtt_ms: AtomicU32,
    muted: AtomicBool,
    mic_level_bits: AtomicU32,
    mic_available: AtomicBool,
    paired_empty: AtomicBool,
    qr_token: Mutex<Option<QrToken>>,
    /// The pairing URI without a token, restored when the window closes.
    pairing_base: Mutex<Option<String>>,
    just_paired_phone: Mutex<Option<String>>,
    pairing_uri: Mutex<Option<String>>,
    pairing_endpoint: Mutex<Option<String>>,
    update_version: Mutex<Option<String>>,
    suspended: AtomicBool,
    power_tx: mpsc::UnboundedSender<PowerEvent>,
    power_rx: Mutex<Option<mpsc::UnboundedReceiver<PowerEvent>>>,
    refresh_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl UiState {
    pub fn new(mic_available: bool) -> Arc<Self> {
        let (power_tx, power_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            connected_phones: Mutex::new(BTreeMap::new()),
            command_tx: Mutex::new(None),
            rtt_ms: AtomicU32::new(u32::MAX),
            muted: AtomicBool::new(false),
            mic_level_bits: AtomicU32::new(0.0f32.to_bits()),
            mic_available: AtomicBool::new(mic_available),
            paired_empty: AtomicBool::new(false),
            qr_token: Mutex::new(None),
            pairing_base: Mutex::new(None),
            just_paired_phone: Mutex::new(None),
            pairing_uri: Mutex::new(None),
            pairing_endpoint: Mutex::new(None),
            update_version: Mutex::new(None),
            suspended: AtomicBool::new(false),
            power_tx,
            power_rx: Mutex::new(Some(power_rx)),
            refresh_cb: Mutex::new(None),
        })
    }

    /// Binds the coordinator command channel and returns its receiver for
    /// the coordinator event loop to own.
    pub fn bind_coordinator(&self) -> mpsc::UnboundedReceiver<UiCommand> {
        let (tx, rx) = mpsc::unbounded_channel();
        *lock_unpoisoned(&self.command_tx) = Some(tx);
        rx
    }

    pub fn set_command_tx(&self, tx: mpsc::UnboundedSender<UiCommand>) {
        *lock_unpoisoned(&self.command_tx) = Some(tx);
    }

    fn command_tx(&self) -> Option<mpsc::UnboundedSender<UiCommand>> {
        lock_unpoisoned(&self.command_tx).clone()
    }

    pub fn set_refresh_callback(&self, cb: impl Fn() + Send + Sync + 'static) {
        *lock_unpoisoned(&self.refresh_cb) = Some(Arc::new(cb));
    }

    pub fn notify_ui(&self) {
        // Clone under the lock and call it outside: a callback that touches
        // UiState would otherwise deadlock against this same mutex.
        let cb = lock_unpoisoned(&self.refresh_cb).clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn take_power_rx(&self) -> Option<mpsc::UnboundedReceiver<PowerEvent>> {
        lock_unpoisoned(&self.power_rx).take()
    }

    pub fn send_power_event(&self, event: PowerEvent) {
        match event {
            PowerEvent::Suspend => self.suspended.store(true, Ordering::Release),
            PowerEvent::Resume => self.suspended.store(false, Ordering::Release),
        }
        let _ = self.power_tx.send(event);
        if let Some(tx) = self.command_tx() {
            let _ = tx.send(UiCommand::Power(event));
        }
    }

    /// Legacy single-phone API kept for the pre-cutover server.
    pub fn set_connected(&self, phone: Option<String>) {
        match phone {
            Some(name) => {
                lock_unpoisoned(&self.connected_phones).insert(LEGACY_CONN_ID, name);
            }
            None => {
                lock_unpoisoned(&self.connected_phones).clear();
                self.rtt_ms.store(u32::MAX, Ordering::Release);
                self.mic_level_bits
                    .store(0.0f32.to_bits(), Ordering::Release);
            }
        }
        self.notify_ui();
    }

    pub fn set_connected_conn(&self, conn_id: u64, name: String) {
        lock_unpoisoned(&self.connected_phones).insert(conn_id, name);
        self.notify_ui();
    }

    /// Removes only `conn_id`; RTT/mic level reset only when the last phone
    /// goes away, so one phone leaving never blanks another's display.
    pub fn clear_connected_conn(&self, conn_id: u64) {
        let empty = {
            let mut phones = lock_unpoisoned(&self.connected_phones);
            phones.remove(&conn_id);
            phones.is_empty()
        };
        if empty {
            self.rtt_ms.store(u32::MAX, Ordering::Release);
            self.mic_level_bits
                .store(0.0f32.to_bits(), Ordering::Release);
        }
        self.notify_ui();
    }

    /// The active phone name: the highest connection id wins.
    pub fn connected_phone(&self) -> Option<String> {
        lock_unpoisoned(&self.connected_phones)
            .values()
            .next_back()
            .cloned()
    }

    pub fn set_rtt_ms(&self, rtt: Option<u32>) {
        self.rtt_ms
            .store(rtt.unwrap_or(u32::MAX), Ordering::Release);
        self.notify_ui();
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        let v = self.rtt_ms.load(Ordering::Acquire);
        (v != u32::MAX).then_some(v)
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    /// Coordinator-side projection: sets the displayed mute state without
    /// re-forwarding a command (the coordinator is the single writer).
    pub fn set_muted(&self, muted: bool) {
        if self.muted.swap(muted, Ordering::AcqRel) == muted {
            return;
        }
        if muted {
            self.mic_level_bits
                .store(0.0f32.to_bits(), Ordering::Release);
        }
        self.notify_ui();
    }

    pub fn toggle_muted(&self) -> bool {
        if let Some(tx) = self.command_tx()
            && tx.send(UiCommand::ToggleMute).is_ok()
        {
            // The coordinator flips its authoritative state and syncs it
            // back through `set_muted`.
            return !self.is_muted();
        }
        let next = !self.muted.fetch_xor(true, Ordering::AcqRel);
        if next {
            self.mic_level_bits
                .store(0.0f32.to_bits(), Ordering::Release);
        }
        self.notify_ui();
        next
    }

    pub fn set_mic_level(&self, level: f32) {
        let clamped = if self.is_muted() {
            0.0
        } else {
            level.clamp(0.0, 1.0)
        };
        self.mic_level_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level_bits.load(Ordering::Acquire))
    }

    pub fn set_mic_available(&self, available: bool) {
        self.mic_available.store(available, Ordering::Release);
        self.notify_ui();
    }

    pub fn mic_available(&self) -> bool {
        self.mic_available.load(Ordering::Acquire)
    }

    pub fn set_paired_empty(&self, empty: bool) {
        self.paired_empty.store(empty, Ordering::Release);
    }

    pub fn paired_empty(&self) -> bool {
        self.paired_empty.load(Ordering::Acquire)
    }

    /// Starts a QR window with a fresh single-use token and publishes the
    /// URI carrying it. Returns the token for the window to show.
    /// Stores a coordinator-issued QR token and publishes the URI.
    pub fn apply_qr_token(&self, token: String) {
        *lock_unpoisoned(&self.qr_token) = Some(QrToken {
            token: token.clone(),
            expires_at: Instant::now() + QR_TOKEN_TTL,
        });
        if let Some(base) = lock_unpoisoned(&self.pairing_base).as_ref() {
            *lock_unpoisoned(&self.pairing_uri) = Some(format!("{base}&t={token}"));
        }
        self.notify_ui();
    }

    pub fn activate_qr_pairing(&self) -> std::io::Result<String> {
        if let Some(tx) = self.command_tx() {
            let (reply, rx) = tokio::sync::oneshot::channel();
            if tx.send(UiCommand::ActivateQr(reply)).is_ok()
                && let Ok(result) = rx.blocking_recv()
            {
                return result;
            }
            // Coordinator gone: fall through to the legacy local token.
        }
        let mut bytes = [0u8; 16];
        if let Err(error) = getrandom::fill(&mut bytes) {
            // Never mint an all-zero token: without entropy there is no
            // secret, so leave QR pairing off rather than weaken it.
            crate::log::error!("could not generate a QR pairing token: {error}");
            *lock_unpoisoned(&self.qr_token) = None;
            return Err(std::io::Error::other(error.to_string()));
        }
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.apply_qr_token(token.clone());
        Ok(token)
    }

    pub fn deactivate_qr_pairing(&self) {
        *lock_unpoisoned(&self.qr_token) = None;
        *lock_unpoisoned(&self.pairing_uri) = lock_unpoisoned(&self.pairing_base).clone();
        self.notify_ui();
        if let Some(tx) = self.command_tx() {
            let _ = tx.send(UiCommand::DeactivateQr);
        }
    }

    /// Whether the token matches and is unexpired, without consuming it: the
    /// token is spent only once the pairing actually commits.
    pub fn matches_qr_token(&self, candidate: &str) -> bool {
        let slot = lock_unpoisoned(&self.qr_token);
        slot.as_ref().is_some_and(|current| {
            Instant::now() < current.expires_at
                && constant_time_eq(current.token.as_bytes(), candidate.as_bytes())
        })
    }

    /// Consumes the token if it matches and has not expired: QR approval is
    /// single-use, so a replayed request falls back to the human prompt.
    pub fn consume_qr_token(&self, candidate: &str) -> bool {
        let mut slot = lock_unpoisoned(&self.qr_token);
        let Some(current) = slot.as_ref() else {
            return false;
        };
        if Instant::now() >= current.expires_at {
            return false;
        }
        if constant_time_eq(current.token.as_bytes(), candidate.as_bytes()) {
            *slot = None;
            true
        } else {
            false
        }
    }

    pub fn set_just_paired_phone(&self, phone: Option<String>) {
        *lock_unpoisoned(&self.just_paired_phone) = phone;
        self.notify_ui();
    }

    pub fn just_paired_phone(&self) -> Option<String> {
        lock_unpoisoned(&self.just_paired_phone).clone()
    }

    pub fn set_pairing_info(&self, uri: String, endpoint: String) {
        // A network change while the QR window is open must not invalidate
        // the code already on screen.
        let token = lock_unpoisoned(&self.qr_token)
            .as_ref()
            .filter(|token| Instant::now() < token.expires_at)
            .map(|token| token.token.clone());
        *lock_unpoisoned(&self.pairing_base) = Some(uri.clone());
        *lock_unpoisoned(&self.pairing_uri) = Some(match token {
            Some(token) => format!("{uri}&t={token}"),
            None => uri,
        });
        *lock_unpoisoned(&self.pairing_endpoint) = Some(endpoint);
        self.notify_ui();
    }

    pub fn pairing_uri(&self) -> Option<String> {
        lock_unpoisoned(&self.pairing_uri).clone()
    }

    pub fn pairing_endpoint(&self) -> Option<String> {
        lock_unpoisoned(&self.pairing_endpoint).clone()
    }

    pub fn set_update_version(&self, version: Option<String>) {
        *lock_unpoisoned(&self.update_version) = version;
        self.notify_ui();
    }

    pub fn update_version(&self) -> Option<String> {
        lock_unpoisoned(&self.update_version).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_of(ui: &UiState) -> String {
        lock_unpoisoned(&ui.qr_token)
            .as_ref()
            .expect("token stored")
            .token
            .clone()
    }

    #[test]
    fn qr_token_is_single_use_and_replay_proof() {
        let ui = UiState::new(true);
        ui.set_pairing_info(
            "omamic://pair#v=1&ip=127.0.0.1&port=47165".into(),
            "127.0.0.1:47165".into(),
        );
        let token = ui.activate_qr_pairing().expect("rng works");
        assert_eq!(token.len(), 32);
        assert!(ui.matches_qr_token(&token));
        // The published URI carries the token.
        assert!(ui.pairing_uri().unwrap().ends_with(&format!("&t={token}")));
        assert!(!ui.matches_qr_token("0".repeat(32).as_str()), "wrong token");
        assert!(ui.consume_qr_token(&token), "first use matches");
        assert!(!ui.consume_qr_token(&token), "second use must fail");
        assert!(!ui.matches_qr_token(&token), "spent token matches nothing");
        // Closing the window restores the token-free URI.
        ui.deactivate_qr_pairing();
        assert_eq!(
            ui.pairing_uri().unwrap(),
            "omamic://pair#v=1&ip=127.0.0.1&port=47165"
        );
    }

    #[test]
    fn qr_token_expires_after_its_ttl() {
        let ui = UiState::new(true);
        let token = ui.activate_qr_pairing().expect("rng works");
        assert!(ui.matches_qr_token(&token));
        assert!(ui.consume_qr_token(&token));
        // A token past its expiry is dead even if unused.
        ui.activate_qr_pairing().expect("rng works");
        let fresh = token_of(&ui);
        lock_unpoisoned(&ui.qr_token).as_mut().unwrap().expires_at =
            Instant::now() - Duration::from_secs(1);
        assert!(!ui.matches_qr_token(&fresh));
        assert!(!ui.consume_qr_token(&fresh));
    }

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
    fn bound_ui_state_routes_qr_and_mute_through_coordinator_commands() {
        let ui = UiState::new(true);
        let mut rx = ui.bind_coordinator();
        fn next_command(rx: &mut mpsc::UnboundedReceiver<UiCommand>) -> UiCommand {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match rx.try_recv() {
                    Ok(command) => return command,
                    Err(mpsc::error::TryRecvError::Empty) => {
                        assert!(Instant::now() < deadline, "expected a UiCommand within 5s");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        panic!("coordinator command channel disconnected")
                    }
                }
            }
        }
        // activate_qr_pairing blocks on the reply from the tray thread, so
        // drive it from its own thread while this thread plays coordinator.
        let tray_ui = ui.clone();
        let tray = std::thread::spawn(move || tray_ui.activate_qr_pairing());
        match next_command(&mut rx) {
            UiCommand::ActivateQr(reply) => {
                assert!(reply.send(Ok("bound-token".into())).is_ok());
            }
            _ => panic!("expected UiCommand::ActivateQr"),
        }
        let token = tray
            .join()
            .expect("tray thread")
            .expect("coordinator token");
        assert_eq!(token, "bound-token");
        ui.deactivate_qr_pairing();
        assert!(
            matches!(next_command(&mut rx), UiCommand::DeactivateQr),
            "deactivate must emit UiCommand::DeactivateQr"
        );
        let _ = ui.toggle_muted();
        assert!(
            matches!(next_command(&mut rx), UiCommand::ToggleMute),
            "toggle_muted must emit UiCommand::ToggleMute"
        );
        ui.send_power_event(PowerEvent::Suspend);
        assert!(
            matches!(next_command(&mut rx), UiCommand::Power(PowerEvent::Suspend)),
            "send_power_event must emit UiCommand::Power"
        );
    }
}
