use super::codec::{Decoder, payload_parts};
use crate::protocol::{Config, FRAME, HEADER, Header, MAX_DATAGRAM};
use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// Frames produced per `render` call.
pub const CHUNK: usize = FRAME / 4;
const _: () = assert!(
    FRAME.is_multiple_of(CHUNK),
    "a frame renders as whole chunks"
);
const SLOTS: usize = 32;
const RATE: f64 = crate::pcm::RATE as f64;
const FRAME_SECONDS: f64 = FRAME as f64 / RATE;
/// Startup delay. A lost frame's copy arrives with the next datagram, one
/// frame after the lost one; this covers that rescue plus the resampler's
/// decode-ahead without adding a full extra frame of latency.
const INITIAL_DELAY: f64 = 0.012;
const MARGIN: f64 = 0.003;
/// The steady buffer keeps one whole frame of rescue headroom on top of the
/// render quantum and margin.
const RESCUE_HEADROOM: f64 = FRAME_SECONDS;
const WINDOW: f64 = 2.0;
const STRETCH: f64 = 0.005;
const SKIP_SURPLUS: f64 = 0.040;
const STALL: f64 = 0.250;
/// Fast-grow ceiling: a burst may raise the target delay at most this far.
const MAX_DELAY: f64 = 0.120;
/// Delay added per concealed frame or rescued late packet.
const BURST_GROW: f64 = 0.015;
/// Extra playout headroom (seconds) added to the scheduling floor per
/// late/concealed frame, capped, and shrunk slowly on clean windows.
const HEADROOM_GROW: f64 = 0.015;
const HEADROOM_SHRINK: f64 = 0.010;
const HEADROOM_MAX: f64 = 0.100;

struct Slot {
    sequence: u32,
    len: usize,
    /// Arrival time, or the time it was needed if it was concealed as lost.
    arrival: f64,
    missed: bool,
    data: [u8; MAX_DATAGRAM - HEADER],
}

/// Adaptive jitter buffer with clock-drift correction.
///
/// Slack is the time from a packet's arrival until its audio is needed; late
/// packets report negative slack. Every window, the minimum slack over the
/// last two windows, less the consumer quantum and MARGIN, is delay that can
/// be removed (or must be added) by resampling 0.5% faster or slower. A packet
/// missing while nothing newer has arrived is concealed and still awaited, so
/// a sender that pauses resumes where it stopped instead of arriving late.
pub struct Receiver {
    config: Config,
    slots: [Slot; SLOTS],
    decoder: Decoder,
    asrc: Async<f32>,
    /// Decoded PCM staging: 40 ms, enough for the largest supported render quantum.
    pcm: [f32; FRAME * 4],
    pcm_frames: usize,
    next: Option<(u32, u64)>,
    first_deadline: f64,
    render_quantum: usize,
    window_max_quantum: usize,
    /// The last four render quanta, so one XRUN-sized callback cannot raise
    /// the latency floor on its own.
    quantum_history: [usize; 4],
    quantum_at: usize,
    started: bool,
    holding: bool,
    clock_anchor: Option<(u64, f64)>,
    rate: f64,
    ratio: f64,
    latest_timestamp: u64,
    last_arrival: f64,
    window_start: f64,
    window_min: f64,
    previous_min: f64,
    /// Seconds of delay still to remove (positive) or add (negative).
    adjust: f64,
    delay: f64,
    dynamic_headroom: f64,
    last_headroom_grow: f64,
    window_late_start: u64,
    window_concealed_start: u64,
    clean_windows: u32,
    late: u64,
    concealed: u64,
    resets: u64,
    generation: u64,
}

impl Receiver {
    pub fn try_new(config: Config) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let params = SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2)
            .oversampling_factor(256)
            .interpolation(SincInterpolationType::Linear);
        Ok(Self {
            config,
            slots: std::array::from_fn(|_| Slot {
                sequence: 0,
                len: 0,
                arrival: 0.0,
                missed: false,
                data: [0; MAX_DATAGRAM - HEADER],
            }),
            decoder: Decoder::try_new(config)?,
            asrc: Async::new_sinc(
                1.0,
                1.01,
                &params,
                CHUNK,
                config.channels(),
                FixedAsync::Output,
            )?,
            pcm: [0.0; FRAME * 4],
            pcm_frames: 0,
            next: None,
            first_deadline: 0.0,
            render_quantum: CHUNK,
            window_max_quantum: CHUNK,
            quantum_history: [CHUNK; 4],
            quantum_at: 0,
            started: false,
            holding: false,
            clock_anchor: None,
            rate: 1.0,
            ratio: 1.0,
            latest_timestamp: 0,
            last_arrival: 0.0,
            window_start: f64::NAN,
            window_min: f64::INFINITY,
            previous_min: f64::INFINITY,
            adjust: 0.0,
            delay: INITIAL_DELAY,
            dynamic_headroom: 0.0,
            last_headroom_grow: f64::NEG_INFINITY,
            window_late_start: 0,
            window_concealed_start: 0,
            clean_windows: 0,
            late: 0,
            concealed: 0,
            resets: 0,
            generation: 0,
        })
    }
    pub fn buffer_ms(&self) -> f64 {
        (self.delay * 1000.0).max(0.0)
    }
    /// Burst fast-grow: raise the target delay immediately instead of
    /// waiting for two 2 s evaluate() windows to notice starvation.
    fn grow_delay(delay: &mut f64) {
        *delay = (*delay + BURST_GROW).min(MAX_DELAY);
    }
    /// Grow real playout headroom and shorten the next evaluate() to the
    /// next render, so its raised floor starts the existing ASRC adjust
    /// within one chunk instead of after two 2 s windows.
    /// Grow real playout headroom and shorten the next evaluate() to the
    /// next render, so its raised floor starts the existing ASRC adjust
    /// within one chunk instead of after two 2 s windows.
    fn fast_grow(&mut self, floor0: f64, severe: bool, now: f64) {
        Self::grow_delay(&mut self.delay);
        // Grow only on a genuine jitter squeeze (severe slack, or a second
        // consecutive starved frame), at most once per evaluate window: a
        // burst of concealed frames is one episode, and pure loss with
        // healthy slack saturated the cap if bumped per frame (drift
        // probe, Wave 2.5) without recovering anything.
        let squeezed = severe || self.window_min < floor0 - 2.0 * FRAME_SECONDS;
        if !squeezed || now - self.last_headroom_grow < WINDOW {
            return;
        }
        self.last_headroom_grow = now;
        self.dynamic_headroom = (self.dynamic_headroom + HEADROOM_GROW).min(HEADROOM_MAX);
        if self.adjust == 0.0 {
            if !self.window_min.is_finite() {
                self.window_min = -self.dynamic_headroom;
            }
            self.previous_min = self.window_min;
            self.window_start = now - WINDOW;
        }
    }
    pub fn resets(&self) -> u64 {
        self.resets
    }
    pub fn dynamic_headroom_ms(&self) -> f64 {
        self.dynamic_headroom * 1000.0
    }
    pub fn late_packets(&self) -> u64 {
        self.late
    }
    pub fn concealed_frames(&self) -> u64 {
        self.concealed
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn set_render_quantum(&mut self, frames: usize) {
        let frames = frames.clamp(CHUNK, crate::pcm::CAPACITY);
        self.window_max_quantum = self.window_max_quantum.max(frames);
        self.quantum_history[self.quantum_at] = frames;
        self.quantum_at = (self.quantum_at + 1) % self.quantum_history.len();
        // Second-largest of the last four: a single outlier burst is ignored,
        // while a sustained larger buffer size raises the floor at once.
        let mut recent = self.quantum_history;
        recent.sort_unstable();
        let steady = recent[2];
        if steady > self.render_quantum {
            if !self.started {
                self.first_deadline += (steady - self.render_quantum) as f64 / RATE;
            }
            self.render_quantum = steady;
        }
    }

    pub fn push(&mut self, packet: &[u8], arrival: f64) -> Result<(), &'static str> {
        if !arrival.is_finite() {
            return Err("arrival time");
        }
        let (header, payload) = Header::parse(packet, self.config, MAX_DATAGRAM)?;
        let (sequence, timestamp) = match self.next {
            Some(next) => next,
            None => {
                self.latest_timestamp = header.timestamp;
                self.first_deadline = arrival + INITIAL_DELAY + self.render_quantum as f64 / RATE;
                *self.next.insert((header.sequence, header.timestamp))
            }
        };
        let distance = header.sequence.wrapping_sub(sequence) as i32;
        if distance < 0 {
            let slot = &mut self.slots[header.sequence as usize % SLOTS];
            if slot.missed && slot.sequence == header.sequence && distance >= -(SLOTS as i32) {
                slot.missed = false;
                self.last_arrival = arrival;
                self.late += 1;
                self.window_min = self.window_min.min(slot.arrival - arrival);
                self.fast_grow(
                    self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM,
                    false,
                    arrival,
                );
            }
            return Ok(());
        }
        if distance >= SLOTS as i32 {
            self.clear();
            self.resets += 1;
            return self.push(packet, arrival);
        }
        if header.timestamp != timestamp.wrapping_add(distance as u64 * FRAME as u64) {
            return Err("timestamp discontinuity");
        }
        let slot = &mut self.slots[header.sequence as usize % SLOTS];
        self.last_arrival = arrival;
        let (primary, tail) = payload_parts(payload, header.redundant)?;
        if slot.len == 0 {
            slot.sequence = header.sequence;
            slot.len = primary.len();
            slot.arrival = arrival;
            slot.missed = false;
            slot.data[..primary.len()].copy_from_slice(primary);
        }
        // A lost frame comes back from the next packet's redundant tail as
        // long as it is still awaited; one that was already played or
        // concealed is too late.
        if let Some(tail) = tail {
            let previous = header.sequence.wrapping_sub(1);
            let behind = previous.wrapping_sub(sequence) as i32;
            if behind >= 0 && behind < SLOTS as i32 {
                let slot = &mut self.slots[previous as usize % SLOTS];
                if slot.len == 0 {
                    slot.sequence = previous;
                    slot.len = tail.len();
                    slot.arrival = arrival;
                    slot.missed = false;
                    slot.data[..tail.len()].copy_from_slice(tail);
                }
            }
        }
        if header.timestamp.wrapping_sub(self.latest_timestamp) as i64 > 0 {
            self.latest_timestamp = header.timestamp;
        }
        let delta_ts = header.timestamp.wrapping_sub(match self.clock_anchor {
            Some((ts, _)) => ts,
            None => header.timestamp,
        }) as i64;
        match self.clock_anchor {
            Some((_, time)) if arrival - time >= 10.0 && delta_ts > 0 => {
                let measured = delta_ts as f64 / (RATE * (arrival - time));
                let in_range = (0.998..=1.002).contains(&measured);
                if in_range {
                    self.rate += 0.25 * (measured - self.rate);
                }
                if in_range || arrival - time >= 60.0 {
                    self.clock_anchor = Some((header.timestamp, arrival));
                }
            }
            Some(_) => {}
            None => self.clock_anchor = Some((header.timestamp, arrival)),
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.len = 0;
            slot.missed = false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.next = None;
        self.started = false;
        self.holding = false;
        self.latest_timestamp = 0;
        self.clock_anchor = None;
        self.pcm_frames = 0;
        self.delay = INITIAL_DELAY;
        self.dynamic_headroom = 0.0;
        self.last_headroom_grow = f64::NEG_INFINITY;
        self.window_late_start = 0;
        self.window_concealed_start = 0;
        self.clean_windows = 0;
        self.window_max_quantum = CHUNK;
        self.render_quantum = CHUNK;
        self.rate = 1.0;
        self.ratio = 1.0;
        self.window_start = f64::NAN;
        self.window_min = f64::INFINITY;
        self.previous_min = f64::INFINITY;
        self.adjust = 0.0;
        self.asrc.reset();
        self.decoder.reset();
    }

    fn restart_window(&mut self, now: f64) {
        self.window_start = now;
        self.window_min = f64::INFINITY;
        self.previous_min = f64::INFINITY;
        self.window_late_start = self.late;
        self.window_concealed_start = self.concealed;
        self.clean_windows = 0;
    }

    fn evaluate(&mut self, now: f64) {
        if self.window_start.is_nan() || self.adjust != 0.0 {
            self.restart_window(now);
            return;
        }
        if now - self.window_start < WINDOW {
            return;
        }
        let complete = self.previous_min.is_finite();
        let slack = self.window_min.min(self.previous_min);
        if self.late == self.window_late_start && self.concealed == self.window_concealed_start {
            self.clean_windows += 1;
        } else {
            self.clean_windows = 0;
        }
        self.window_late_start = self.late;
        self.window_concealed_start = self.concealed;
        self.previous_min = self.window_min;
        self.window_min = f64::INFINITY;
        self.window_start = now;
        if self.window_max_quantum > 0 && self.window_max_quantum < self.render_quantum {
            self.render_quantum = self.window_max_quantum;
        }
        self.window_max_quantum = CHUNK;
        if !complete {
            return;
        }
        if self.clean_windows >= 2 && self.dynamic_headroom > 0.0 {
            self.dynamic_headroom = (self.dynamic_headroom - HEADROOM_SHRINK).max(0.0);
            self.clean_windows = 0;
        }
        // The consumer pulls a whole quantum at once, so decoding can happen
        // up to one quantum before the audio is needed.
        let floor =
            self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM + self.dynamic_headroom;
        let mut surplus = slack - floor;
        if surplus >= SKIP_SURPLUS {
            while surplus > FRAME_SECONDS + floor {
                let Some((seq, ts)) = self.next else { break };
                let slot = &mut self.slots[seq as usize % SLOTS];
                if slot.len == 0 || slot.sequence != seq {
                    break;
                }
                slot.len = 0;
                self.next = Some((seq.wrapping_add(1), ts.wrapping_add(FRAME as u64)));
                surplus -= FRAME_SECONDS;
            }
        }
        if surplus.abs() >= 0.001 {
            self.adjust = surplus.max(-FRAME_SECONDS);
            self.restart_window(now);
        }
    }

    fn decode_next(&mut self, now: f64, needed: usize) -> Result<(), &'static str> {
        let channels = self.config.channels();
        let (seq, ts) = self.next.ok_or("receiver state")?;
        let advance = Some((seq.wrapping_add(1), ts.wrapping_add(FRAME as u64)));
        let needed_at = now + (self.pcm_frames + CHUNK).saturating_sub(needed) as f64 / RATE;
        let floor0 = self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM;
        let newer = self.latest_timestamp.wrapping_sub(ts) as i64 > 0;
        // If this slot is missing but the next packet is already here, copy
        // it for an FEC decode attempt (see the newer branch below).
        let mut fec_data = [0u8; MAX_DATAGRAM - HEADER];
        let mut fec_len = 0usize;
        if newer {
            let current = &self.slots[seq as usize % SLOTS];
            let following = seq.wrapping_add(1);
            if current.len == 0 || current.sequence != seq {
                let next_slot = &self.slots[following as usize % SLOTS];
                if next_slot.sequence == following && next_slot.len != 0 {
                    fec_len = next_slot.len;
                    fec_data[..fec_len].copy_from_slice(&next_slot.data[..fec_len]);
                }
            }
        }
        let slot_len = self.slots[seq as usize % SLOTS].len;
        let slot_seq = self.slots[seq as usize % SLOTS].sequence;
        let slot_arrival = self.slots[seq as usize % SLOTS].arrival;
        let dest = &mut self.pcm[self.pcm_frames * channels..(self.pcm_frames + FRAME) * channels];
        // Decode before the jitter bookkeeping: `fast_grow` needs the whole
        // receiver, so every borrow of `slots` and `pcm` ends before it runs.
        if slot_len != 0 && slot_seq == seq {
            let decoded = self
                .decoder
                .decode(&self.slots[seq as usize % SLOTS].data[..slot_len], dest)
                .is_err();
            self.slots[seq as usize % SLOTS].len = 0;
            if decoded {
                self.concealed += 1;
                self.decoder.decode(&[], dest)?;
                self.fast_grow(floor0, false, now);
            }
            let slack = needed_at - slot_arrival;
            self.window_min = self.window_min.min(slack);
            self.delay = (self.delay + 0.05 * (slack - self.delay)).max(0.0);
            self.holding = false;
            self.next = advance;
        } else if newer {
            {
                let slot = &mut self.slots[seq as usize % SLOTS];
                slot.sequence = seq;
                slot.arrival = needed_at;
                slot.missed = true;
            }
            self.next = advance;
            if std::mem::take(&mut self.holding) {
                return Ok(());
            }
            self.concealed += 1;
            // Opus gives no signal whether redundancy was present; with the
            // CELT-only encoder this falls back to PLC inside libopus, but
            // it recovers for real if the encoder ever emits FEC data.
            let fec = fec_len != 0 && self.decoder.decode_fec(&fec_data[..fec_len], dest).is_ok();
            if !fec {
                self.decoder.decode(&[], dest)?;
            }
            self.fast_grow(floor0, false, now);
        } else {
            self.concealed += 1;
            self.decoder.decode(&[], dest)?;
            let severe = self.holding;
            if !std::mem::replace(&mut self.holding, true) {
                self.adjust = self.adjust.min(0.0);
                self.restart_window(now);
            }
            self.fast_grow(floor0, severe, now);
        }
        self.pcm_frames += FRAME;
        Ok(())
    }

    pub fn render(&mut self, now: f64, out: &mut [f32]) -> Result<(), &'static str> {
        let channels = self.config.channels();
        if out.len() != CHUNK * channels {
            return Err("destination chunk");
        }
        if !now.is_finite() {
            out.fill(0.0);
            return Ok(());
        }
        if self.next.is_none() || now < self.first_deadline {
            out.fill(0.0);
            return Ok(());
        }
        if now - self.last_arrival > STALL {
            self.clear();
            self.last_arrival = now;
            out.fill(0.0);
            return Ok(());
        }
        self.started = true;
        self.evaluate(now);
        let speed = if self.adjust > 0.0 {
            1.0 - STRETCH
        } else if self.adjust < 0.0 {
            1.0 + STRETCH
        } else {
            1.0
        };
        self.ratio += (speed / self.rate - self.ratio).clamp(-0.000125, 0.000125);
        self.asrc
            .as_adjustable()
            .ok_or("ASRC not adjustable")?
            .set_resample_ratio(self.ratio, true)
            .map_err(|_| "ASRC ratio")?;
        let needed = self.asrc.input_frames_next();
        while self.pcm_frames < needed {
            if (self.pcm_frames + FRAME) * channels > self.pcm.len() {
                return Err("ASRC capacity");
            }
            self.decode_next(now, needed)?;
        }
        let input = InterleavedSlice::new(&self.pcm[..needed * channels], channels, needed)
            .map_err(|_| "ASRC input")?;
        let mut output =
            InterleavedSlice::new_mut(out, channels, CHUNK).map_err(|_| "ASRC output")?;
        let (used, _) = self
            .asrc
            .process_into_buffer(&input, &mut output, None)
            .map_err(|_| "ASRC process")?;
        self.pcm
            .copy_within(used * channels..self.pcm_frames * channels, 0);
        self.pcm_frames -= used;
        let removed = (used as f64 - CHUNK as f64 * self.rate) / RATE;
        if self.adjust > 0.0 {
            self.adjust = (self.adjust - removed).max(0.0);
        } else if self.adjust < 0.0 {
            self.adjust = (self.adjust - removed).min(0.0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::codec::Encoder;
    use crate::protocol::Stream;
    use std::num::NonZeroU32;

    /// Streams stereo packets into device callbacks of `quantum` frames.
    /// `delay(seq)` is extra network delay; `None` drops the datagram. Every
    /// frame is encoded first, in sequence order, so a loss is a datagram
    /// that never arrives, not a frame the source never sent.
    fn run(seconds: f64, quantum: usize, ppm: f64, delay: impl Fn(u32) -> Option<f64>) -> Receiver {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.set_render_quantum(quantum);
        let period = FRAME_SECONDS / (1.0 + ppm / 1e6);
        let total = (seconds / period) as u32;
        let mut packets: Vec<(usize, [u8; MAX_DATAGRAM])> = Vec::with_capacity(total as usize);
        let mut packet = [0; MAX_DATAGRAM];
        for seq in 0..total {
            let pcm: [f32; FRAME * 2] =
                std::array::from_fn(|i| ((seq as usize * FRAME + i / 2) as f32 * 0.03).sin() * 0.2);
            let size = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
            packets.push((size, packet));
        }
        let mut arrivals: Vec<(f64, u32)> = (0..total)
            .filter_map(|seq| delay(seq).map(|extra| (seq as f64 * period + 0.002 + extra, seq)))
            .collect();
        arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = [0.0; CHUNK * 2];
        let (mut next, mut queued) = (0, 0);
        let callback = quantum as f64 / RATE;
        for step in 0..(seconds / callback) as usize {
            let now = step as f64 * callback;
            // A real device reports its buffer size on every callback.
            receiver.set_render_quantum(quantum);
            while let Some(&(arrival, seq)) = arrivals.get(next).filter(|a| a.0 <= now) {
                let (size, data) = packets.get(seq as usize).expect("encoded above");
                receiver.push(&data[..*size], arrival).unwrap();
                next += 1;
            }
            while queued < quantum {
                receiver.render(now, &mut out).unwrap();
                assert!(out.iter().all(|s| s.is_finite()));
                queued += CHUNK;
            }
            queued -= quantum;
        }
        receiver
    }

    #[test]
    fn every_other_packet_is_recovered_by_redundancy() {
        let r = run(
            15.0,
            192,
            0.0,
            |seq| {
                if seq % 2 == 1 { None } else { Some(0.0) }
            },
        );
        assert_eq!(r.resets, 0);
        assert_eq!(
            r.concealed_frames(),
            0,
            "isolated loss must come back from the next packet's tail"
        );
        assert!(r.buffer_ms() < 30.0, "buffer {}", r.buffer_ms());
    }

    #[test]
    fn clean_network_settles_near_the_device_quantum() {
        for quantum in [96, 192, 1024, 2048] {
            let r = run(15.0, quantum, 0.0, |seq| {
                Some((seq as f64 * 0.37).sin().abs() * 0.001)
            });
            let floor = quantum as f64 / 48.0;
            assert_eq!(r.concealed_frames(), 0, "quantum={quantum}");
            assert!(
                r.buffer_ms() < floor * 1.5 + RESCUE_HEADROOM * 1000.0 + 8.0,
                "quantum={quantum}: {}",
                r.buffer_ms()
            );
        }
    }

    #[test]
    fn wifi_stalls_play_late_audio_and_drain_afterwards() {
        let r = run(25.0, 192, 0.0, |seq| {
            let sent = seq as f64 * FRAME_SECONDS + 0.002;
            let stall = |at: f64, length: f64| (at + length - sent).clamp(0.0, length);
            Some(stall(1.0, 0.015).max(stall(5.0, 0.060)))
        });
        assert_eq!(r.resets, 0);
        assert!(r.concealed_frames() <= 8, "PLC={}", r.concealed_frames());
        assert!(r.buffer_ms() < 25.0, "buffer {}", r.buffer_ms());
    }

    #[test]
    fn drift_loss_and_reordering_stay_bounded() {
        for ppm in [-500.0, 500.0] {
            let r = run(120.0, 480, ppm, |seq| match seq {
                _ if seq % 503 < 3 => None,
                _ if seq.is_multiple_of(97) => Some(0.014),
                _ => Some((seq as f64 * 0.17).sin().abs() * 0.001),
            });
            assert_eq!(r.resets, 0, "ppm={ppm}");
            assert!(
                r.concealed_frames() < 1200,
                "ppm={ppm}: {}",
                r.concealed_frames()
            );
            assert!(r.buffer_ms() < 40.0, "ppm={ppm}: {}", r.buffer_ms());
            assert!((1.0 / r.rate - 1.0 / (1.0 + ppm / 1e6)).abs() < 0.0002);
        }
    }

    #[test]
    fn audio_after_a_source_pause_is_played() {
        for pause in [0.030, 0.050, 0.070] {
            let r = run(20.0, 192, 0.0, |seq| {
                Some(if seq >= 200 { pause } else { 0.0 })
            });
            assert_eq!(r.resets, 0, "pause={pause}");
            assert!(
                r.concealed_frames() <= 10,
                "pause={pause}: PLC={}",
                r.concealed_frames()
            );
            assert!(r.buffer_ms() < 25.0, "pause={pause}: {}", r.buffer_ms());
        }
    }

    #[test]
    fn starvation_is_silence_not_endless_plc() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut packet = [0; MAX_DATAGRAM];
        let size = Encoder::try_new(config)
            .unwrap()
            .encode(&[0.2; FRAME * 2], &mut packet, MAX_DATAGRAM)
            .unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        let mut out = [1.0; CHUNK * 2];
        receiver.push(&packet[..size], 0.0).unwrap();
        receiver.render(0.03, &mut out).unwrap();
        receiver.render(0.30, &mut out).unwrap();
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn conceal_fast_grows_delay_without_exceeding_cap() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut packet = [0; MAX_DATAGRAM];
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        let mut out = [0.0; CHUNK * 2];
        let size = encoder
            .encode(&[0.2; FRAME * 2], &mut packet, MAX_DATAGRAM)
            .unwrap();
        receiver.push(&packet[..size], 0.0).unwrap();
        let before = receiver.delay;
        // Starve: no further packets arrive, renders conceal PLC frames.
        for step in 1..=12u32 {
            receiver.render(step as f64 * 0.01, &mut out).unwrap();
        }
        assert!(receiver.concealed > 0, "starved renders must conceal");
        assert!(
            receiver.delay > before,
            "fast-grow must raise delay: {before} -> {}",
            receiver.delay
        );
        assert!(
            receiver.delay <= MAX_DELAY,
            "delay capped: {}",
            receiver.delay
        );
        assert!(receiver.buffer_ms() >= 0.0);
        assert_eq!(receiver.resets, 0);
    }

    #[test]
    fn burst_of_120ms_survives_without_reset() {
        let r = run(15.0, 192, 0.0, |seq| {
            let sent = seq as f64 * FRAME_SECONDS + 0.002;
            let stall = |at: f64, length: f64| (at + length - sent).clamp(0.0, length);
            Some(stall(5.0, 0.120))
        });
        assert_eq!(r.resets, 0, "120 ms burst must not clear the receiver");
        assert!(r.buffer_ms() >= 0.0, "buffer must not read negative");
    }

    #[test]
    fn jitter_step_grows_headroom_and_real_slack_within_1s_and_stops_concealing() {
        // 30 ms step in network delay at t=5 s. Track the real scheduling
        // slack (decode_next's needed_at - slot.arrival, kept in window_min)
        // instead of only the delay EMA.
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.set_render_quantum(192);
        let seconds = 20.0;
        let total = (seconds / FRAME_SECONDS) as u32;
        let mut packets: Vec<(usize, [u8; MAX_DATAGRAM])> = Vec::with_capacity(total as usize);
        let mut packet = [0; MAX_DATAGRAM];
        for seq in 0..total {
            let pcm: [f32; FRAME * 2] =
                std::array::from_fn(|i| ((seq as usize * FRAME + i / 2) as f32 * 0.03).sin() * 0.2);
            let size = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
            packets.push((size, packet));
        }
        let mut arrivals: Vec<(f64, u32)> = (0..total)
            .map(|seq| {
                let sent = seq as f64 * FRAME_SECONDS;
                let extra = if sent >= 5.0 { 0.030 } else { 0.0 };
                (sent + 0.002 + extra, seq)
            })
            .collect();
        arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = [0.0; CHUNK * 2];
        let (mut next, mut queued) = (0usize, 0usize);
        let callback = 192.0 / RATE;
        let mut headroom_by_6s: Option<f64> = None;
        let mut worst_slack_step = f64::INFINITY;
        let mut worst_slack_recovered = f64::INFINITY;
        let mut concealed_at_15 = 0u64;
        for step in 0..(seconds / callback) as usize {
            let now = step as f64 * callback;
            while let Some(&(arrival, seq)) = arrivals.get(next).filter(|a| a.0 <= now) {
                let (size, data) = packets.get(seq as usize).expect("encoded above");
                receiver.push(&data[..*size], arrival).unwrap();
                next += 1;
            }
            while queued < 192 {
                receiver.render(now, &mut out).unwrap();
                assert!(out.iter().all(|s| s.is_finite()));
                queued += CHUNK;
            }
            queued -= 192;
            if receiver.window_min.is_finite() {
                if (5.0..6.0).contains(&now) {
                    worst_slack_step = worst_slack_step.min(receiver.window_min);
                }
                if (9.0..11.0).contains(&now) {
                    worst_slack_recovered = worst_slack_recovered.min(receiver.window_min);
                }
            }
            if headroom_by_6s.is_none() && now >= 6.0 {
                headroom_by_6s = Some(receiver.dynamic_headroom);
            }
            if now >= 15.0 && concealed_at_15 == 0 {
                concealed_at_15 = receiver.concealed;
            }
        }
        assert_eq!(
            receiver.resets, 0,
            "jitter step must not clear the receiver"
        );
        let grown = headroom_by_6s.expect("sampled at 6 s");
        assert!(
            grown > 0.0,
            "dynamic headroom must grow within 1 s of step: {grown}"
        );
        assert!(
            grown <= HEADROOM_MAX + f64::EPSILON,
            "headroom capped: {grown}"
        );
        assert!(
            worst_slack_step < 0.020,
            "step must first squeeze real slack well below recovered: {worst_slack_step}"
        );
        assert!(
            worst_slack_recovered > worst_slack_step && worst_slack_recovered > 0.005,
            "real slack (needed_at - arrival) must recover: step={worst_slack_step} recovered={worst_slack_recovered}"
        );
        assert_eq!(
            receiver.concealed, concealed_at_15,
            "concealing must stop after recovery ({} -> {})",
            concealed_at_15, receiver.concealed
        );
    }

    #[test]
    fn tight_loss_without_tail_uses_fec_path_cleanly() {
        // Lost packet whose successor carries no redundant tail (tight
        // limit). decode_next must try decode_fec on the next packet and
        // render without error. The CELT-only encoder emits no in-band FEC
        // redundancy today (see codec test), so the loss is still counted
        // concealed via the libopus PLC fallback inside decode_fec.
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.set_render_quantum(CHUNK);
        let limit = 180usize;
        let total = 150u32;
        let mut packets: Vec<(usize, [u8; MAX_DATAGRAM])> = Vec::with_capacity(total as usize);
        let mut packet = [0; MAX_DATAGRAM];
        for seq in 0..total {
            let pcm: [f32; FRAME] =
                std::array::from_fn(|i| ((seq as usize * FRAME + i) as f32 * 0.03).sin() * 0.2);
            let size = encoder.encode(&pcm, &mut packet, limit).unwrap();
            if seq > 0 {
                let (header, _) = Header::parse(&packet[..size], config, limit).unwrap();
                assert!(!header.redundant, "tight limit must ship without a tail");
            }
            packets.push((size, packet));
        }
        let mut out = [0.0; CHUNK];
        let (mut pushed, mut queued) = (0u32, 0usize);
        let callback = CHUNK as f64 / RATE;
        let seconds = total as f64 * FRAME_SECONDS + 0.5;
        let mut concealed_after_loss: Option<u64> = None;
        for step in 0..(seconds / callback) as usize {
            let now = step as f64 * callback;
            while pushed < total {
                let arrival = pushed as f64 * FRAME_SECONDS + 0.002;
                if arrival > now {
                    break;
                }
                if pushed != 10 {
                    let (size, data) = &packets[pushed as usize];
                    receiver.push(&data[..*size], arrival).unwrap();
                }
                pushed += 1;
            }
            while queued < CHUNK {
                receiver.render(now, &mut out).unwrap();
                assert!(out.iter().all(|s| s.is_finite()));
                queued += CHUNK;
            }
            queued -= CHUNK;
            if concealed_after_loss.is_none() && now >= 0.35 {
                concealed_after_loss = Some(receiver.concealed);
            }
        }
        assert_eq!(receiver.resets, 0);
        assert_eq!(
            concealed_after_loss,
            Some(1),
            "one tight-path loss, FEC/PLC fallback, no cascade before tail starvation"
        );
    }

    fn crafted_packet(config: Config, sequence: u32, timestamp: u64) -> [u8; HEADER + 3] {
        let mut packet = [0u8; HEADER + 3];
        Header {
            config,
            sequence,
            timestamp,
            redundant: false,
        }
        .write(&mut packet)
        .unwrap();
        packet[HEADER..].copy_from_slice(&[1, 2, 3]);
        packet
    }

    fn crafted_payload(config: Config, sequence: u32, timestamp: u64, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0u8; HEADER + payload.len()];
        Header {
            config,
            sequence,
            timestamp,
            redundant: false,
        }
        .write(&mut packet)
        .unwrap();
        packet[HEADER..].copy_from_slice(payload);
        packet
    }

    #[test]
    fn sequence_wraparound_at_u32_max() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        for (step, sequence) in [u32::MAX - 2, u32::MAX - 1, u32::MAX, 0, 1, 2]
            .into_iter()
            .enumerate()
        {
            let timestamp = step as u64 * FRAME as u64;
            receiver
                .push(
                    &crafted_packet(config, sequence, timestamp),
                    step as f64 * 0.01,
                )
                .unwrap();
        }
        assert_eq!(receiver.resets, 0, "wraparound must not reset the stream");
        assert_eq!(receiver.late, 0);
        // The wrapped frames still play in order, nothing poisoned.
        let mut out = [0.0; CHUNK * 2];
        for step in 0..6 {
            let _ = receiver.render(0.2 + step as f64 * 0.0025, &mut out);
            assert!(out.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn timestamp_wraparound_at_u64_max() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        let base = u64::MAX - 3 * FRAME as u64;
        for i in 0..6u64 {
            let timestamp = base.wrapping_add(i * FRAME as u64);
            receiver
                .push(
                    &crafted_packet(config, i as u32, timestamp),
                    i as f64 * 0.01,
                )
                .unwrap();
        }
        assert_eq!(receiver.resets, 0, "u64 wraparound must not reset");
        assert_eq!(receiver.late, 0);
    }

    #[test]
    fn duplicate_sequence_is_idempotent() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        let packet = crafted_packet(config, 0, 0);
        for _ in 0..5 {
            receiver.push(&packet, 0.0).unwrap();
        }
        assert_eq!(receiver.resets, 0);
        assert_eq!(receiver.late, 0);
        // The first arrival won: no state advanced for the repeats.
        assert_eq!(receiver.next, Some((0, 0)));
        assert_eq!(receiver.latest_timestamp, 0);
    }

    #[test]
    fn hostile_corrupt_opus_payload_falls_back_to_plc_without_panic() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut out = [0.0; CHUNK * 2];
        for i in 0..32u32 {
            let len = 1 + (next() as usize) % 1080;
            let payload: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let packet = crafted_payload(config, i, i as u64 * FRAME as u64, &payload);
            let _ = receiver.push(&packet, i as f64 * 0.005);
            // Playout starts after the initial delay, so render well past it.
            let _ = receiver.render(0.2 + i as f64 * 0.0025, &mut out);
            assert!(out.iter().all(|s| s.is_finite()), "garbage decoded to NaN");
        }
        assert!(receiver.concealed_frames() > 0, "PLC must have engaged");
    }

    #[test]
    fn nan_render_does_not_poison_delay_and_clear_resets_delay() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        let mut out = [1.0; CHUNK * 2];
        receiver.render(f64::NAN, &mut out).unwrap();
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(receiver.delay, INITIAL_DELAY);
        receiver.delay = 0.5;
        receiver.clear();
        assert_eq!(receiver.delay, INITIAL_DELAY);
    }

    #[test]
    fn render_quantum_ignores_one_outlier_and_shrinks_after_a_window() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        // One 2048-frame XRUN burst is an outlier, not a device buffer size.
        receiver.set_render_quantum(2048);
        assert_eq!(receiver.render_quantum, CHUNK);
        receiver.set_render_quantum(2048);
        assert_eq!(receiver.render_quantum, 2048, "sustained size raises");
        receiver.set_render_quantum(192);
        assert_eq!(
            receiver.render_quantum, 2048,
            "single partial must not shrink"
        );
        receiver.window_start = 0.0;
        receiver.adjust = 0.0;
        receiver.evaluate(2.0);
        receiver.set_render_quantum(192);
        receiver.evaluate(4.0);
        assert_eq!(receiver.render_quantum, 192);
    }

    #[test]
    fn sequence_jump_with_rebased_timestamp_resyncs_immediately() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        receiver
            .push(&crafted_packet(config, 100, 999_999), 0.01)
            .unwrap();
        assert_eq!(receiver.resets, 1);
        assert_eq!(receiver.next, Some((100, 999_999)));
    }

    #[test]
    fn drift_anchor_survives_single_jitter_outlier() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        assert_eq!(receiver.clock_anchor, Some((0, 0.0)));
        receiver
            .push(&crafted_packet(config, 1, FRAME as u64), 10.0)
            .unwrap();
        assert_eq!(receiver.clock_anchor, Some((0, 0.0)));
        assert_eq!(receiver.rate, 1.0);
    }
}
