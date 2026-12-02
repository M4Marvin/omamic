use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
}

pub struct UiState {
    connected_phone: Mutex<Option<String>>,
    rtt_ms: AtomicU32,
    muted: AtomicBool,
    mic_level_bits: AtomicU32,
    mic_available: AtomicBool,
    paired_empty: AtomicBool,
    qr_pairing_active: AtomicBool,
    just_paired_phone: Mutex<Option<String>>,
    pairing_uri: Mutex<Option<String>>,
    pairing_endpoint: Mutex<Option<String>>,
    update_version: Mutex<Option<String>>,
    suspended: AtomicBool,
    power_tx: mpsc::UnboundedSender<PowerEvent>,
    power_rx: Mutex<Option<mpsc::UnboundedReceiver<PowerEvent>>>,
    refresh_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl UiState {
    pub fn new(mic_available: bool) -> Arc<Self> {
        let (power_tx, power_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            connected_phone: Mutex::new(None),
            rtt_ms: AtomicU32::new(u32::MAX),
            muted: AtomicBool::new(false),
            mic_level_bits: AtomicU32::new(0.0f32.to_bits()),
            mic_available: AtomicBool::new(mic_available),
            paired_empty: AtomicBool::new(false),
            qr_pairing_active: AtomicBool::new(false),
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

    pub fn set_refresh_callback(&self, cb: impl Fn() + Send + Sync + 'static) {
        *self.refresh_cb.lock().unwrap() = Some(Box::new(cb));
    }

    pub fn notify_ui(&self) {
        if let Some(cb) = self.refresh_cb.lock().unwrap().as_ref() {
            cb();
        }
    }

    pub fn take_power_rx(&self) -> Option<mpsc::UnboundedReceiver<PowerEvent>> {
        self.power_rx.lock().unwrap().take()
    }

    pub fn send_power_event(&self, event: PowerEvent) {
        match event {
            PowerEvent::Suspend => self.suspended.store(true, Ordering::Release),
            PowerEvent::Resume => self.suspended.store(false, Ordering::Release),
        }
        let _ = self.power_tx.send(event);
    }

    #[allow(dead_code)]
    pub fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::Acquire)
    }

    pub fn set_connected(&self, phone: Option<String>) {
        *self.connected_phone.lock().unwrap() = phone;
        if self.connected_phone.lock().unwrap().is_none() {
            self.rtt_ms.store(u32::MAX, Ordering::Release);
            self.mic_level_bits
                .store(0.0f32.to_bits(), Ordering::Release);
        }
        self.notify_ui();
    }

    pub fn connected_phone(&self) -> Option<String> {
        self.connected_phone.lock().unwrap().clone()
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

    pub fn toggle_muted(&self) -> bool {
        let next = !self.muted.load(Ordering::Acquire);
        self.muted.store(next, Ordering::Release);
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

    pub fn set_qr_pairing_active(&self, active: bool) {
        self.qr_pairing_active.store(active, Ordering::Release);
    }

    pub fn qr_pairing_active(&self) -> bool {
        self.qr_pairing_active.load(Ordering::Acquire)
    }

    pub fn set_just_paired_phone(&self, phone: Option<String>) {
        *self.just_paired_phone.lock().unwrap() = phone;
        self.notify_ui();
    }

    pub fn just_paired_phone(&self) -> Option<String> {
        self.just_paired_phone.lock().unwrap().clone()
    }

    pub fn set_pairing_info(&self, uri: String, endpoint: String) {
        *self.pairing_uri.lock().unwrap() = Some(uri);
        *self.pairing_endpoint.lock().unwrap() = Some(endpoint);
        self.notify_ui();
    }

    pub fn pairing_uri(&self) -> Option<String> {
        self.pairing_uri.lock().unwrap().clone()
    }

    pub fn pairing_endpoint(&self) -> Option<String> {
        self.pairing_endpoint.lock().unwrap().clone()
    }

    pub fn set_update_version(&self, version: Option<String>) {
        *self.update_version.lock().unwrap() = version;
        self.notify_ui();
    }

    pub fn update_version(&self) -> Option<String> {
        self.update_version.lock().unwrap().clone()
    }
}
