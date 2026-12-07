use super::worker::Result;
use nnnoiseless::DenoiseState;
use omamic_core::protocol::{FRAME, Suppression, SuppressionLevel};
use rustfft::{FftPlanner, num_complex::Complex};
use std::collections::HashMap;
use std::path::PathBuf;
use tract_onnx::prelude::*;

const DEEP_FILTER_MODEL: &str = "DeepFilterNet3_onnx.tar.gz";
const DPDFNET_MODEL: &str = "dpdfnet_baseline.onnx";

pub fn deep_filter_model() -> Option<PathBuf> {
    model_file(DEEP_FILTER_MODEL)
}

pub fn dpdfnet_model() -> Option<PathBuf> {
    model_file(DPDFNET_MODEL)
}

pub fn model_file(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(std::path::Path::parent);
    let user = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|data| data.join("omamic"));
    [
        std::env::var_os("OMAMIC_DATA_DIR").map(PathBuf::from),
        exe_dir.map(|dir| dir.join("../share/omamic")),
        exe_dir.map(PathBuf::from),
        user,
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(name))
    .find(|path| path.is_file())
}

/// One denoiser the desktop can run. Advertisement, worker routing, and the
/// audit matrix all read this table instead of matching on variants, so a
/// new algorithm is one entry here plus its `Processor` construction.
pub(super) struct Algorithm {
    pub suppression: Suppression,
    /// Runs on the background worker thread (thread-affine engine state).
    pub background: bool,
    /// Added pipeline delay in samples at 48 kHz, for offline scoring.
    #[allow(dead_code)]
    pub delay_samples: usize,
    /// Model locator; `None` means the algorithm needs no model file.
    pub model: Option<fn() -> Option<PathBuf>>,
}

pub(super) const ALGORITHMS: &[Algorithm] = &[
    // Delays include the expander's one-frame lookahead (voice gate on).
    Algorithm {
        suppression: Suppression::None,
        background: false,
        delay_samples: FRAME,
        model: None,
    },
    Algorithm {
        suppression: Suppression::Rnnoise,
        background: false,
        delay_samples: 2 * FRAME,
        model: None,
    },
    Algorithm {
        suppression: Suppression::DeepFilterNet,
        background: true,
        delay_samples: 4 * FRAME,
        model: Some(deep_filter_model),
    },
    // DPDFNet is parked: Tract's bidirectional-GRU lowering diverges from
    // ONNX Runtime inside the full 48 kHz graph (isolated nodes match), and
    // the 16 kHz baseline lacks DPRNN blocks. `Suppression::DpdfNet` stays
    // on the wire for stored settings; it is not advertised or shipped
    // until the runtime question is resolved (see `algorithm` fallback).
];

pub(super) fn algorithm(suppression: Suppression) -> Option<&'static Algorithm> {
    ALGORITHMS
        .iter()
        .find(|entry| entry.suppression == suppression)
}

pub(super) fn is_background(suppression: Suppression) -> bool {
    // Parked algorithms keep correct routing if a stored setting selects
    // them before the downgrade-to-None check can run.
    algorithm(suppression).is_none_or(|entry| entry.background)
}

/// Algorithms usable right now: model-less ones always, the rest only when
/// their model file is installed.
pub fn available_suppression() -> Vec<Suppression> {
    ALGORITHMS
        .iter()
        .filter(|entry| entry.model.is_none_or(|locate| locate().is_some()))
        .map(|entry| entry.suppression)
        .collect()
}

pub(super) enum Processor {
    None,
    Rnnoise(Box<DenoiseState<'static>>),
    DeepFilterNet {
        active: Box<df::tract::DfTract>,
        pristine: Box<df::tract::DfTract>,
        level: SuppressionLevel,
    },
    DpdfNet(Box<DpdfNet>),
}
impl Processor {
    pub fn try_new(algorithm: Suppression, level: SuppressionLevel) -> Result<Self> {
        Ok(match algorithm {
            Suppression::None => Self::None,
            Suppression::Rnnoise => Self::Rnnoise(DenoiseState::new()),
            Suppression::DeepFilterNet => {
                let path = deep_filter_model().ok_or("DeepFilterNet model not installed")?;
                let params = df::tract::DfParams::new(path)
                    .map_err(|e| format!("DeepFilterNet model: {e:#}"))?;
                let model = df::tract::DfTract::new(
                    params,
                    &df::tract::RuntimeParams::default_with_ch(1)
                        .with_atten_lim(level.atten_lim_db())
                        .with_thresholds(-15.0, 35.0, 35.0),
                )
                .map_err(|e| format!("DeepFilterNet initialization: {e:#}"))?;
                if model.hop_size != FRAME {
                    return Err("Unsupported DeepFilterNet frame size".into());
                }
                Self::DeepFilterNet {
                    active: Box::new(model.clone()),
                    pristine: Box::new(model),
                    level,
                }
            }
            Suppression::DpdfNet => Self::DpdfNet(Box::new(DpdfNet::new(
                dpdfnet_model().ok_or("DPDFNet model not installed")?,
                level,
            )?)),
        })
    }
    /// Processes one frame; returns RNNoise's voice-activity probability
    /// for RNNoise, 0.0 for the other algorithms.
    pub fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<f32> {
        Ok(match self {
            Self::None => 0.0,
            Self::Rnnoise(processor) => {
                // RNNoise uses signed 16-bit amplitude, represented as floats.
                let input = samples.map(|sample| sample * 32768.0);
                let vad = processor.process_frame(samples, &input);
                for sample in samples {
                    *sample /= 32768.0;
                }
                vad
            }
            Self::DeepFilterNet { active: p, .. } => {
                let input = *samples;
                let input = ndarray::ArrayView2::from_shape((1, FRAME), &input)
                    .map_err(|e| e.to_string())?;
                let output = ndarray::ArrayViewMut2::from_shape((1, FRAME), samples)
                    .map_err(|e| e.to_string())?;
                p.process(input, output)
                    .map_err(|e| format!("DeepFilterNet processing: {e}"))?;
                0.0
            }
            Self::DpdfNet(processor) => {
                processor.process(samples)?;
                0.0
            }
        })
    }
    pub fn set_level(&mut self, level: SuppressionLevel) {
        match self {
            Self::DeepFilterNet {
                active,
                level: stored,
                ..
            } => {
                active.set_atten_lim(level.atten_lim_db());
                *stored = level;
            }
            Self::DpdfNet(processor) => processor.set_level(level),
            Self::None | Self::Rnnoise(_) => {}
        }
    }
    pub fn reset(&mut self, algorithm: Suppression, level: SuppressionLevel) -> Result<()> {
        if let Self::DeepFilterNet {
            active,
            pristine,
            level: stored,
        } = self
        {
            *active = pristine.clone();
            active.set_atten_lim(level.atten_lim_db());
            *stored = level;
        } else if algorithm == Suppression::DpdfNet && matches!(self, Self::DpdfNet(_)) {
            if let Self::DpdfNet(processor) = self {
                processor.reset(level);
            }
        } else {
            *self = Self::try_new(algorithm, level)?;
        }
        Ok(())
    }
}

/// The Send denoisers used by the inline decode path. The Tract denoisers'
/// state is thread-affine, so they deliberately have no variant here.
pub(super) enum InlineProcessor {
    None,
    Rnnoise(Box<DenoiseState<'static>>),
}
impl InlineProcessor {
    pub fn try_new(algorithm: Suppression) -> Result<Self> {
        Ok(match algorithm {
            Suppression::None => Self::None,
            Suppression::Rnnoise => Self::Rnnoise(DenoiseState::new()),
            Suppression::DeepFilterNet | Suppression::DpdfNet => {
                return Err(format!("{algorithm:?} requires its worker"));
            }
        })
    }
    pub fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<f32> {
        Ok(match self {
            Self::None => 0.0,
            Self::Rnnoise(processor) => {
                // RNNoise uses signed 16-bit amplitude, represented as floats.
                let input = samples.map(|sample| sample * 32768.0);
                let vad = processor.process_frame(samples, &input);
                for sample in samples {
                    *sample /= 32768.0;
                }
                vad
            }
        })
    }
    pub fn set_level(&mut self, _level: SuppressionLevel) {
        // RNNoise has no attenuation-limit API; it is the fixed-strength tier.
    }
    pub fn reset(&mut self, algorithm: Suppression) -> Result<()> {
        *self = Self::try_new(algorithm)?;
        Ok(())
    }
}

/// Ceva DPDFNet over Tract, one 10 ms model frame per pipeline frame. The
/// profile comes from the ONNX metadata: the 16 kHz baseline runs behind
/// causal 48↔16 kHz FIR resamplers, the 48 kHz HR model runs natively.
const MODEL_HOP: usize = 160;
const _: () = assert!(
    FRAME == 480,
    "DPDFNet resampling is built for 48 kHz frames"
);

pub(super) struct DpdfNet {
    model: TypedSimpleState<TypedModel, TypedSimplePlan<TypedModel>>,
    initial_state: Vec<f32>,
    state: Vec<f32>,
    hop: usize,
    fft: usize,
    bins: usize,
    down: Option<Downsample>,
    up: Option<Upsample>,
    stft_tail: Vec<f32>,
    ola_tail: Vec<f32>,
    window: Vec<f32>,
    planner: FftPlanner<f32>,
    atten_db: f32,
}

impl DpdfNet {
    fn new(path: PathBuf, level: SuppressionLevel) -> Result<Self> {
        let framework = tract_onnx::onnx().with_ignore_output_shapes(true);
        let proto = framework
            .proto_model_for_path(&path)
            .map_err(|e| format!("DPDFNet model: {e}"))?;
        let meta: HashMap<&str, &str> = proto
            .metadata_props
            .iter()
            .map(|entry| (entry.key.as_str(), entry.value.as_str()))
            .collect();
        let meta_usize = |key: &str| -> Result<usize> {
            meta.get(key)
                .ok_or_else(|| format!("DPDFNet model has no {key} metadata"))?
                .trim()
                .parse()
                .map_err(|e| format!("DPDFNet {key}: {e}"))
        };
        let (sample_rate, hop, fft, bins) = (
            meta_usize("sample_rate")?,
            meta_usize("hop_length")?,
            meta_usize("n_fft")?,
            meta_usize("freq_bins")?,
        );
        let resample = match (sample_rate, hop, fft, bins) {
            (16_000, 160, 320, 161) => true,
            (48_000, 480, 960, 481) => false,
            _ => {
                return Err(format!(
                    "Unsupported DPDFNet model: sample_rate={sample_rate} hop={hop} n_fft={fft} bins={bins}"
                ));
            }
        };
        let parse_list = |key: &str| -> Result<Vec<f32>> {
            let raw = meta
                .get(key)
                .ok_or_else(|| format!("DPDFNet model has no {key} metadata"))?;
            raw.split(',')
                .map(|part| part.trim().parse::<f32>().map_err(|e| e.to_string()))
                .collect::<std::result::Result<Vec<f32>, String>>()
        };
        let state_size: usize = meta
            .get("state_size")
            .ok_or("DPDFNet model has no state_size metadata")?
            .trim()
            .parse()
            .map_err(|e| format!("DPDFNet state_size: {e}"))?;
        let erb_init = parse_list("erb_norm_init")?;
        let spec_init = parse_list("spec_norm_init")?;
        if erb_init.len() + spec_init.len() > state_size {
            return Err("DPDFNet normalization state exceeds state_size".into());
        }
        let mut initial_state = vec![0.0; state_size];
        initial_state[..erb_init.len()].copy_from_slice(&erb_init);
        initial_state[erb_init.len()..erb_init.len() + spec_init.len()].copy_from_slice(&spec_init);
        let mut typed = framework
            .model_for_proto_model(&proto)
            .map_err(|e| format!("DPDFNet model: {e}"))?
            .into_typed()
            .map_err(|e| format!("DPDFNet model: {e}"))?;
        typed
            .declutter()
            .map_err(|e| format!("DPDFNet model: {e}"))?;
        typed
            .optimize()
            .map_err(|e| format!("DPDFNet model: {e}"))?;
        let model = SimpleState::new(
            typed
                .into_runnable()
                .map_err(|e| format!("DPDFNet model: {e}"))?,
        )
        .map_err(|e| format!("DPDFNet initialization: {e}"))?;
        Ok(Self {
            model,
            state: initial_state.clone(),
            initial_state,
            hop,
            fft,
            bins,
            down: resample.then(Downsample::new),
            up: resample.then(Upsample::new),
            stft_tail: vec![0.0; hop],
            ola_tail: vec![0.0; hop],
            window: (0..fft)
                .map(|i| {
                    (0.5 * std::f32::consts::PI
                        * (std::f32::consts::PI * (i as f32 + 0.5) / fft as f32)
                            .sin()
                            .powi(2))
                    .sin()
                })
                .collect(),
            planner: FftPlanner::new(),
            atten_db: level.atten_lim_db(),
        })
    }

    fn set_level(&mut self, level: SuppressionLevel) {
        self.atten_db = level.atten_lim_db();
    }

    fn reset(&mut self, level: SuppressionLevel) {
        self.atten_db = level.atten_lim_db();
        self.state.clone_from(&self.initial_state);
        if let Some(down) = &mut self.down {
            down.reset();
        }
        if let Some(up) = &mut self.up {
            up.reset();
        }
        self.stft_tail.fill(0.0);
        self.ola_tail.fill(0.0);
    }

    fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<()> {
        let mut model_in = [0.0; FRAME];
        match &mut self.down {
            Some(down) => {
                let mut decimated = [0.0; MODEL_HOP];
                down.process(samples, &mut decimated);
                model_in[..MODEL_HOP].copy_from_slice(&decimated);
            }
            None => model_in.copy_from_slice(samples),
        }
        let model_in = &model_in[..self.hop];

        let mut framed = [0.0; 960];
        framed[..self.hop].copy_from_slice(&self.stft_tail);
        framed[self.hop..self.fft].copy_from_slice(model_in);
        self.stft_tail.copy_from_slice(model_in);
        for (sample, gain) in framed[..self.fft].iter_mut().zip(&self.window) {
            *sample *= gain;
        }
        let mut spectrum: Vec<Complex<f32>> = framed[..self.fft]
            .iter()
            .map(|s| Complex::new(*s, 0.0))
            .collect();
        self.planner
            .plan_fft_forward(self.fft)
            .process(&mut spectrum);
        let mut spec = Vec::with_capacity(self.bins * 2);
        for bin in &spectrum[..self.bins] {
            spec.push(bin.re);
            spec.push(bin.im);
        }

        let spec_tensor = Tensor::from_shape(&[1, 1, self.bins, 2], &spec)
            .map_err(|e| format!("DPDFNet processing: {e}"))?;
        let state_tensor = Tensor::from_shape(&[self.state.len()], &self.state)
            .map_err(|e| format!("DPDFNet processing: {e}"))?;
        let mut outputs = self
            .model
            .run(tvec!(TValue::from(spec_tensor), TValue::from(state_tensor)))
            .map_err(|e| format!("DPDFNet processing: {e}"))?;
        let new_state = outputs
            .pop()
            .ok_or("DPDFNet processing: missing state output")?
            .into_tensor();
        let state = new_state
            .as_slice::<f32>()
            .map_err(|e| format!("DPDFNet processing: {e}"))?;
        if state.len() != self.initial_state.len() {
            return Err("DPDFNet processing: bad state size".into());
        }
        self.state.copy_from_slice(state);
        let enhanced = outputs
            .pop()
            .ok_or("DPDFNet processing: missing enhanced output")?
            .into_tensor();
        let enhanced = enhanced
            .as_slice::<f32>()
            .map_err(|e| format!("DPDFNet processing: {e}"))?;
        if enhanced.len() != self.bins * 2 {
            return Err("DPDFNet processing: bad enhanced size".into());
        }
        let mut enhanced: Vec<f32> = enhanced.to_vec();
        limit_attenuation(&spec, &mut enhanced, self.atten_db);

        let mut time_spectrum: Vec<Complex<f32>> = vec![Complex::new(0.0, 0.0); self.fft];
        for (bin, pair) in time_spectrum[..self.bins]
            .iter_mut()
            .zip(enhanced.as_chunks::<2>().0)
        {
            *bin = Complex::new(pair[0], pair[1]);
        }
        // rustfft's inverse expects the full Hermitian spectrum, unlike numpy's irfft.
        for k in self.bins..self.fft {
            time_spectrum[k] = time_spectrum[self.fft - k].conj();
        }
        self.planner
            .plan_fft_inverse(self.fft)
            .process(&mut time_spectrum);
        let mut model_out = [0.0; FRAME];
        for i in 0..self.hop {
            let sample = time_spectrum[i].re / self.fft as f32 * self.window[i];
            model_out[i] = self.ola_tail[i] + sample;
            self.ola_tail[i] =
                time_spectrum[self.hop + i].re / self.fft as f32 * self.window[self.hop + i];
        }

        match &mut self.up {
            Some(up) => {
                let mut decimated = [0.0; MODEL_HOP];
                decimated.copy_from_slice(&model_out[..MODEL_HOP]);
                let mut interpolated = [0.0; FRAME];
                up.process(&decimated, &mut interpolated);
                samples.copy_from_slice(&interpolated);
            }
            None => samples.copy_from_slice(&model_out),
        }
        Ok(())
    }
}

/// Spectral attenuation limiting: raise any bin the denoiser pushed below
/// `-atten_db` relative to the noisy input back to that floor, preserving
/// the enhanced bin's phase. Phase-coherent, unlike a time-domain blend.
fn limit_attenuation(input: &[f32], enhanced: &mut [f32], atten_db: f32) {
    let floor = 10f32.powf(-atten_db / 20.0);
    if floor <= 1e-4 {
        return;
    }
    for (out, inp) in enhanced
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(input.as_chunks::<2>().0)
    {
        let in_mag = inp[0].hypot(inp[1]);
        let out_mag = out[0].hypot(out[1]);
        let min_mag = floor * in_mag;
        if out_mag < min_mag && out_mag > 1e-12 {
            let gain = min_mag / out_mag;
            out[0] *= gain;
            out[1] *= gain;
        } else if out_mag <= 1e-12 && in_mag > 1e-12 {
            let gain = floor;
            out[0] = inp[0] * gain;
            out[1] = inp[1] * gain;
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
    }
}

fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..24 {
        term *= quarter / (k as f64 * k as f64);
        sum += term;
    }
    sum
}

fn kaiser(normalized: f64, beta: f64) -> f64 {
    if normalized.abs() >= 1.0 {
        0.0
    } else {
        bessel_i0(beta * (1.0 - normalized * normalized).sqrt()) / bessel_i0(beta)
    }
}

/// Streaming 48 kHz -> 16 kHz decimation by 3 (96-tap Kaiser lowpass, 7.4 kHz cutoff).
struct Downsample {
    taps: [f32; 96],
    history: [f32; 96],
}
impl Downsample {
    fn new() -> Self {
        let mut taps: [f32; 96] = std::array::from_fn(|k| {
            let offset = k as f64 - 47.5;
            (0.30 * sinc(0.30 * offset) * kaiser(offset / 47.5, 9.0)) as f32
        });
        let sum: f32 = taps.iter().sum();
        for tap in &mut taps {
            *tap /= sum;
        }
        Self {
            taps,
            history: [0.0; 96],
        }
    }
    fn reset(&mut self) {
        self.history = [0.0; 96];
    }
    fn process(&mut self, input: &[f32; FRAME], output: &mut [f32; MODEL_HOP]) {
        let mut buf = [0.0; 96 + FRAME];
        buf[..96].copy_from_slice(&self.history);
        buf[96..].copy_from_slice(input);
        for (j, out) in output.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (k, tap) in self.taps.iter().enumerate() {
                sum += tap * buf[96 + 3 * j - k];
            }
            *out = sum;
        }
        self.history.copy_from_slice(&buf[FRAME..]);
    }
}

/// Streaming 16 kHz -> 48 kHz interpolation by 3 (causal windowed sinc, 8 taps each side).
struct Upsample {
    taps: [[f32; 17]; 3],
    history: [f32; 16],
}
impl Upsample {
    fn new() -> Self {
        let mut taps = [[0.0f32; 17]; 3];
        for (phase, row) in taps.iter_mut().enumerate() {
            for (t, tap) in row.iter_mut().enumerate() {
                let distance = t as f64 + phase as f64 / 3.0 - 8.0;
                *tap = (0.92 * sinc(0.92 * distance) * kaiser(distance / 8.0, 9.0)) as f32;
            }
            let sum: f32 = row.iter().sum();
            for tap in row.iter_mut() {
                *tap /= sum;
            }
        }
        Self {
            taps,
            history: [0.0; 16],
        }
    }
    fn reset(&mut self) {
        self.history = [0.0; 16];
    }
    fn process(&mut self, input: &[f32; MODEL_HOP], output: &mut [f32; FRAME]) {
        let mut buf = [0.0; 16 + MODEL_HOP];
        buf[..16].copy_from_slice(&self.history);
        buf[16..].copy_from_slice(input);
        for (i, chunk) in output.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            for (phase, out) in chunk.iter_mut().enumerate() {
                let mut sum = 0.0;
                for (t, tap) in self.taps[phase].iter().enumerate() {
                    sum += tap * buf[16 + i - t];
                }
                *out = sum;
            }
        }
        self.history.copy_from_slice(&buf[MODEL_HOP..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_algorithms_produce_finite_bounded_audio() {
        for algorithm in [Suppression::None, Suppression::Rnnoise] {
            let mut processor = Processor::try_new(algorithm, SuppressionLevel::Balanced).unwrap();
            for n in 0..20 {
                let mut frame =
                    std::array::from_fn(|i| (((i + n * FRAME) as f32 * 0.04).sin()) * 0.2);
                processor.process(&mut frame).unwrap();
                assert!(
                    frame.iter().all(|v| v.is_finite() && v.abs() < 2.0),
                    "{algorithm:?}"
                );
            }
        }
    }

    #[test]
    fn deep_filter_net_produces_finite_bounded_audio() {
        let Some(mut processor) =
            Processor::try_new(Suppression::DeepFilterNet, SuppressionLevel::Balanced).ok()
        else {
            return;
        };
        for n in 0..20 {
            let mut frame = std::array::from_fn(|i| (((i + n * FRAME) as f32 * 0.04).sin()) * 0.2);
            processor.process(&mut frame).unwrap();
            assert!(
                frame.iter().all(|v| v.is_finite() && v.abs() < 2.0),
                "DeepFilterNet"
            );
        }
    }
    #[test]
    fn denoisers_reduce_stationary_noise_after_warmup() {
        let mut seed = 7u32;
        let (mut input_energy, mut output_energy) = (0.0f64, 0.0f64);
        let mut processor =
            Processor::try_new(Suppression::Rnnoise, SuppressionLevel::Balanced).unwrap();
        for block in 0..300 {
            let mut frame = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.05
            });
            if block >= 200 {
                input_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
            processor.process(&mut frame).unwrap();
            if block >= 200 {
                output_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
        }
        eprintln!(
            "Rnnoise: noise reduction {:.1} dB",
            10.0 * (input_energy / output_energy.max(1e-20)).log10()
        );
        assert!(
            output_energy < input_energy * 0.5,
            "Rnnoise did not suppress stationary noise"
        );
    }

    #[test]
    fn deep_filter_net_reduces_stationary_noise() {
        let Some(mut processor) =
            Processor::try_new(Suppression::DeepFilterNet, SuppressionLevel::Balanced).ok()
        else {
            return;
        };
        let mut seed = 7u32;
        let (mut input_energy, mut output_energy) = (0.0f64, 0.0f64);
        for block in 0..300 {
            let mut frame = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.05
            });
            if block >= 200 {
                input_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
            processor.process(&mut frame).unwrap();
            if block >= 200 {
                output_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
        }
        eprintln!(
            "DeepFilterNet: noise reduction {:.1} dB",
            10.0 * (input_energy / output_energy.max(1e-20)).log10()
        );
        assert!(
            output_energy < input_energy * 0.5,
            "DeepFilterNet did not suppress stationary noise"
        );
        assert!(
            output_energy > input_energy * 0.001,
            "DeepFilterNet exceeded its live attenuation limit"
        );
    }
    #[test]
    fn resamplers_preserve_low_band_and_reject_aliasing() {
        for (frequency, expect_pass) in [(1_000.0f32, true), (12_000.0, false)] {
            let mut down = Downsample::new();
            let mut up = Upsample::new();
            let (mut input_energy, mut output_energy) = (0.0f64, 0.0f64);
            for frame in 0..200 {
                let mut input = [0.0; FRAME];
                for (i, sample) in input.iter_mut().enumerate() {
                    let t = (frame * FRAME + i) as f32 / 48_000.0;
                    *sample = (2.0 * std::f32::consts::PI * frequency * t).sin() * 0.5;
                }
                let mut middle = [0.0; MODEL_HOP];
                down.process(&input, &mut middle);
                let mut output = [0.0; FRAME];
                up.process(&middle, &mut output);
                if frame >= 100 {
                    input_energy += input.iter().map(|v| f64::from(v * v)).sum::<f64>();
                    output_energy += output.iter().map(|v| f64::from(v * v)).sum::<f64>();
                }
            }
            let ratio = (output_energy / input_energy).sqrt();
            if expect_pass {
                assert!(
                    (0.8..1.2).contains(&ratio),
                    "1 kHz round-trip ratio {ratio}"
                );
            } else {
                assert!(ratio < 0.05, "12 kHz aliasing ratio {ratio}");
            }
        }
    }

    #[test]
    fn dpdfnet_produces_finite_bounded_audio() {
        let Some(mut processor) =
            Processor::try_new(Suppression::DpdfNet, SuppressionLevel::Balanced).ok()
        else {
            return;
        };
        for n in 0..20 {
            let mut frame = std::array::from_fn(|i| (((i + n * FRAME) as f32 * 0.04).sin()) * 0.2);
            processor.process(&mut frame).unwrap();
            assert!(
                frame.iter().all(|v| v.is_finite() && v.abs() < 2.0),
                "DpdfNet"
            );
        }
    }

    #[test]
    fn dpdfnet_reduces_stationary_noise() {
        let Some(mut processor) =
            Processor::try_new(Suppression::DpdfNet, SuppressionLevel::Balanced).ok()
        else {
            return;
        };
        let mut seed = 7u32;
        let (mut input_energy, mut output_energy) = (0.0f64, 0.0f64);
        let start = std::time::Instant::now();
        for block in 0..300 {
            let mut frame = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.05
            });
            if block >= 200 {
                input_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
            processor.process(&mut frame).unwrap();
            if block >= 200 {
                output_energy += frame.iter().map(|v| f64::from(v * v)).sum::<f64>();
            }
        }
        eprintln!(
            "DpdfNet: noise reduction {:.1} dB, {:.2} ms/frame",
            10.0 * (input_energy / output_energy.max(1e-20)).log10(),
            start.elapsed().as_secs_f64() * 1000.0 / 300.0
        );
        assert!(
            output_energy < input_energy * 0.5,
            "DpdfNet did not suppress stationary noise"
        );
    }

    #[test]
    fn registry_covers_every_algorithm_once() {
        assert_eq!(ALGORITHMS.len(), 3);
        for entry in ALGORITHMS {
            assert_eq!(
                algorithm(entry.suppression).unwrap().suppression,
                entry.suppression
            );
        }
        assert!(algorithm(Suppression::DpdfNet).is_none());
        assert!(available_suppression().contains(&Suppression::None));
        assert!(available_suppression().contains(&Suppression::Rnnoise));
        assert!(is_background(Suppression::DeepFilterNet));
        assert!(is_background(Suppression::DpdfNet));
        assert!(!is_background(Suppression::Rnnoise));
        assert!(!is_background(Suppression::None));
    }
    #[test]
    fn attenuation_limit_floors_bins_at_the_ceiling() {
        let input = [2.0, 0.0];
        let mut enhanced = [0.02, 0.0];
        limit_attenuation(&input, &mut enhanced, 9.0);
        let floor = 2.0 * 10f32.powf(-9.0 / 20.0);
        assert!((enhanced[0] - floor).abs() < 1e-6, "{enhanced:?}");
        let mut enhanced = [0.02, 0.0];
        limit_attenuation(&input, &mut enhanced, 100.0);
        assert_eq!(enhanced, [0.02, 0.0]);
        let mut enhanced = [1.9, 0.0];
        limit_attenuation(&input, &mut enhanced, 9.0);
        assert_eq!(enhanced, [1.9, 0.0]);
    }
    #[test]
    fn none_is_an_exact_bypass() {
        let original = std::array::from_fn(|i| i as f32 / FRAME as f32);
        let mut frame = original;
        Processor::try_new(Suppression::None, SuppressionLevel::Balanced)
            .unwrap()
            .process(&mut frame)
            .unwrap();
        assert_eq!(frame, original);
    }
}
