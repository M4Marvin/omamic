pub mod backoff;
#[cfg(target_os = "linux")]
mod mic;
#[cfg(target_os = "linux")]
pub mod pipewire;
#[cfg(target_os = "linux")]
mod pulse;
mod supervisor;
#[cfg(all(feature = "test-tone", target_os = "linux"))]
mod tone;
pub mod voice;
#[cfg(windows)]
pub mod wasapi;
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub enum CommandSender {
    PipeWire(::pipewire::channel::Sender<crate::server::CaptureCommand>),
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
}
#[cfg(windows)]
pub type CommandSender = wasapi::CommandSender;

pub fn run(
    tone: bool,
    route: Option<omamic_core::protocol::Route>,
    trusted: Option<bool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let claim = crate::server::claim()?;
    #[cfg(target_os = "linux")]
    {
        if !tone && pulse::serves_audio() {
            crate::log::info!("using PulseAudio");
            let mut backend = pulse::PulseBackend::new(claim, route, trusted)?;
            return supervisor::run(&mut backend);
        }
        crate::log::info!("using PipeWire");
        let mut backend = pipewire::PipeWireBackend::new(claim, tone, route, trusted)?;
        supervisor::run(&mut backend)
    }
    #[cfg(windows)]
    {
        let mut backend = wasapi::WasapiBackend::new(claim, tone, route, trusted)?;
        supervisor::run(&mut backend)
    }
}

#[cfg(target_os = "linux")]
pub const PLATFORM: &str = "Linux";
#[cfg(windows)]
pub const PLATFORM: &str = "Windows";

/// Pure truth rule for backend capture availability and `Active` replies:
/// - A `CaptureRoute` exists ONLY when an actual capture stream is open (`has_capture == true`).
/// - `Active(true)` and `Active(false)` both fail (`false`) when no capture stream is open,
///   matching the existing PipeWire and PulseAudio behavior.
pub(crate) fn active_without_capture_result(_active: bool) -> bool {
    false
}

/// Frames a capture route may hold for the network loop.
pub const CAPACITY: usize = 2048;

/// One stereo frame of computer audio and when its buffer arrived.
#[derive(Clone)]
pub struct Captured {
    pub samples: [f32; 2],
    pub at: std::time::Instant,
    /// Shared with the capture callback. Set when the ring overflows so the
    /// network loop can discard a partial Opus frame instead of splicing it.
    pub gap: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Captured {
    /// A non-finite sample would poison the encoder, so it becomes silence.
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

/// The frames of interleaved 32-bit little-endian float stereo, the one
/// format every capture asks for.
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
        assert!(!active_without_capture_result(true));
        assert!(!active_without_capture_result(false));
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
