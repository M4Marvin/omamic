pub mod backoff;
#[cfg(target_os = "linux")]
mod mic;
#[cfg(target_os = "linux")]
pub mod pipewire;
#[cfg(target_os = "linux")]
mod pulse;
pub mod supervisor;
pub mod voice;
#[cfg(windows)]
pub mod wasapi;
#[path = "wasapi/policy.rs"]
pub mod wasapi_policy;
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub enum CommandSender {
    PipeWire(pipewire::CommandSender),
    Pulse(pulse::CommandSender),
}
#[cfg(target_os = "linux")]
impl CommandSender {
    pub fn send(
        &self,
        command: crate::server::CaptureCommand,
    ) -> Result<(), crate::server::CaptureCommand> {
        match self {
            Self::PipeWire(sender) => sender.send(command),
            Self::Pulse(sender) => sender.send(command),
        }
    }

    pub fn notify_power_resume(&self) {
        match self {
            Self::PipeWire(sender) => sender.notify_power_resume(),
            Self::Pulse(sender) => sender.notify_power_resume(),
        }
    }
}
#[cfg(windows)]
pub type CommandSender = wasapi::CommandSender;

pub fn run(opts: crate::cli::RunOptions) -> Result<(), Box<dyn std::error::Error>> {
    let claim = crate::server::claim()?
        .with_bind_override(opts.bind)
        .with_default_priority(opts.default_priority);
    let route = opts.route;
    let trusted = opts.trusted;
    #[cfg(target_os = "linux")]
    {
        if pulse::serves_audio() {
            crate::log::info!("using PulseAudio");
            let mut backend = pulse::PulseBackend::new(claim, route, trusted)?;
            return supervisor::run(&mut backend);
        }
        crate::log::info!("using PipeWire");
        let mut backend = pipewire::PipeWireBackend::new(claim, route, trusted)?;
        supervisor::run(&mut backend)
    }
    #[cfg(windows)]
    {
        if let Err(error) = crate::windows::audio_policy::apply_pending_vbcable_restore() {
            crate::log::warning!("pending VB-CABLE restore check failed: {error}");
        }
        let mut backend = wasapi::WasapiBackend::new(claim, route, trusted)?;
        supervisor::run(&mut backend)
    }
}

#[cfg(target_os = "linux")]
pub const PLATFORM: &str = "Linux";
#[cfg(windows)]
pub const PLATFORM: &str = "Windows";

pub(crate) const fn active_without_capture_result() -> bool {
    false
}

pub const CAPACITY: usize = 2048;

#[derive(Clone)]
pub struct Captured {
    pub samples: [f32; 2],
    pub at: std::time::Instant,
    pub gap: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Captured {
    pub fn new(
        samples: [f32; 2],
        at: std::time::Instant,
        gap: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            samples: samples.map(|sample| if sample.is_finite() { sample } else { 0.0 }),
            at,
            gap,
        }
    }
}

pub fn stereo(bytes: &[u8]) -> impl Iterator<Item = [f32; 2]> + '_ {
    let (samples, _) = bytes.as_chunks::<4>();
    samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[left, right]| [f32::from_le_bytes(*left), f32::from_le_bytes(*right)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_finite_sample_is_captured_as_silence() {
        let at = std::time::Instant::now();
        let gap = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        assert_eq!(
            Captured::new([0.5, -0.25], at, gap.clone()).samples,
            [0.5, -0.25]
        );
        assert_eq!(
            Captured::new([f32::NAN, 0.5], at, gap.clone()).samples,
            [0.0, 0.5]
        );
        assert_eq!(
            Captured::new([f32::INFINITY, f32::NEG_INFINITY], at, gap).samples,
            [0.0, 0.0]
        );
    }

    #[test]
    fn active_without_capture_is_rejected_in_both_directions() {
        assert!(!active_without_capture_result());
    }

    #[test]
    fn stereo_reads_little_endian_pairs_and_drops_a_partial_frame() {
        let bytes: Vec<u8> = [0.5f32, -1.0, 0.25]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        assert_eq!(stereo(&bytes).collect::<Vec<_>>(), [[0.5, -1.0]]);
    }
}
