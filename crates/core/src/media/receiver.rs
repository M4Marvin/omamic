use super::codec::{Decoder, payload_parts};
use super::limiter::{OutputLimiter, sanitize_sample};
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
/// No packet for this long (while playout has run dry) starts the fade.
const FADE_AFTER: f64 = 0.030;
/// Fast-grow ceiling: a burst may raise the target delay at most this far.
const MAX_DELAY: f64 = 0.120;
/// Delay added per concealed frame or rescued late packet.
const BURST_GROW: f64 = 0.015;
/// Extra playout headroom (seconds) added to the scheduling floor per
/// late/concealed frame, capped, and shrunk slowly on clean windows.
const HEADROOM_GROW: f64 = 0.015;
const HEADROOM_SHRINK: f64 = 0.010;
const HEADROOM_MAX: f64 = 0.100;
/// Bounded PLC fade-out tail after starvation: ~40 ms cosine fade to
/// silence, never a long full-scale drone.
const FADE_FRAMES: usize = (0.040 * RATE) as usize;

/// Frame decoding seam. Production uses the Opus `Decoder`; tests inject a
/// deterministic sequence-tag decoder so exact sequence identity (each
/// sequence at most once, strictly in order) can be proven without Opus
/// perceptual smearing. `decode_plc` synthesizes one concealed frame.
pub trait FrameDecoder: Send {
    fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<(), &'static str>;
    fn decode_plc(&mut self, out: &mut [f32]) -> Result<(), &'static str>;
    fn reset(&mut self);
}

impl FrameDecoder for Decoder {
    fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<(), &'static str> {
        Decoder::decode(self, packet, out)
    }
    fn decode_plc(&mut self, out: &mut [f32]) -> Result<(), &'static str> {
        Decoder::decode(self, &[], out)
    }
    fn reset(&mut self) {
        Decoder::reset(self)
    }
}

struct Slot {
    sequence: u32,
    len: usize,
    /// Arrival time, or the time it was needed if it was concealed as lost.
    arrival: f64,
    data: [u8; MAX_DATAGRAM - HEADER],
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            sequence: 0,
            len: 0,
            arrival: 0.0,
            data: [0; MAX_DATAGRAM - HEADER],
        }
    }
}

/// Playout state of one stream. `Priming` buffers until its deadline and
/// accepts earlier sequences out of order; `Fading` is a bounded PLC tail
/// with a cosine envelope; `Stalled` is clean silence awaiting re-anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PlayoutState {
    Priming {
        deadline: f64,
        earliest_seq: u32,
        earliest_ts: u64,
    },
    Streaming {
        next_seq: u32,
        next_ts: u64,
    },
    Fading {
        next_seq: u32,
        next_ts: u64,
        plc_frames: u32,
        fade_pos: usize,
        fade_total: usize,
    },
    Stalled {
        next_seq: u32,
        next_ts: u64,
    },
}

/// All mutable per-stream state. Dropping the `ActiveStream` (setting
/// `Receiver::active = None` in `reset_stream`) structurally guarantees a
/// full reset: slots, staging, anchors, drift and window state die together.
struct ActiveStream {
    slots: [Slot; SLOTS],
    playout: PlayoutState,
    started: bool,
    holding: bool,
    clock_anchor: Option<(u64, f64)>,
    rate: f64,
    ratio: f64,
    latest_timestamp: u64,
    last_arrival: f64,
    last_seen_arrival: f64,
    window_start: f64,
    window_min: f64,
    previous_min: f64,
    adjust: f64,
    delay: f64,
    dynamic_headroom: f64,
    last_headroom_grow: f64,
    window_late_start: u64,
    window_concealed_start: u64,
    clean_windows: u32,
    pcm: [f32; FRAME * 4],
    pcm_frames: usize,
}

impl ActiveStream {
    fn new_anchor(
        header: &Header,
        arrival: f64,
        render_quantum: usize,
        late_start: u64,
        concealed_start: u64,
    ) -> Self {
        Self {
            slots: std::array::from_fn(|_| Slot::default()),
            playout: PlayoutState::Priming {
                deadline: arrival + INITIAL_DELAY + render_quantum as f64 / RATE,
                earliest_seq: header.sequence,
                earliest_ts: header.timestamp,
            },
            started: false,
            holding: false,
            clock_anchor: None,
            rate: 1.0,
            ratio: 1.0,
            latest_timestamp: header.timestamp,
            last_arrival: arrival,
            last_seen_arrival: arrival,
            window_start: f64::NAN,
            window_min: f64::INFINITY,
            previous_min: f64::INFINITY,
            adjust: 0.0,
            delay: INITIAL_DELAY,
            dynamic_headroom: 0.0,
            last_headroom_grow: f64::NEG_INFINITY,
            window_late_start: late_start,
            window_concealed_start: concealed_start,
            clean_windows: 0,
            pcm: [0.0; FRAME * 4],
            pcm_frames: 0,
        }
    }

    fn next_pair(&self) -> Option<(u32, u64)> {
        match self.playout {
            PlayoutState::Priming {
                earliest_seq,
                earliest_ts,
                ..
            } => Some((earliest_seq, earliest_ts)),
            PlayoutState::Streaming { next_seq, next_ts }
            | PlayoutState::Fading {
                next_seq, next_ts, ..
            }
            | PlayoutState::Stalled { next_seq, next_ts } => Some((next_seq, next_ts)),
        }
    }

    fn insert(&mut self, sequence: u32, data: &[u8], arrival: f64) {
        let slot = &mut self.slots[sequence as usize % SLOTS];
        if slot.len == 0 {
            slot.sequence = sequence;
            slot.len = data.len();
            slot.arrival = arrival;
            slot.data[..data.len()].copy_from_slice(data);
        }
    }

    fn slot_present(&self, sequence: u32) -> bool {
        let slot = &self.slots[sequence as usize % SLOTS];
        slot.len != 0 && slot.sequence == sequence
    }
}

/// Adaptive jitter buffer with clock-drift correction.
///
/// Slack is the time from a packet's arrival until its audio is needed; late
/// packets report negative slack. Every window, the minimum slack over the
/// last two windows, less the consumer quantum and MARGIN, is delay that can
/// be removed (or must be added) by resampling 0.5% faster or slower. A packet
/// missing while nothing newer has arrived fades through a bounded PLC tail
/// into silence rather than droning or clearing mid-stream.
///
/// Persistent parts (config, codec, resampler, output limiter, device render
/// quantum, telemetry counters) live on `Receiver`; everything about one
/// stream's playout lives in `Option<ActiveStream>`, so `reset_stream()` is a
/// structural full reset. `generation()` increments on every such reset.
pub struct Receiver {
    config: Config,
    decoder: Box<dyn FrameDecoder>,
    asrc: Async<f32>,
    limiter: OutputLimiter,
    active: Option<ActiveStream>,
    render_quantum: usize,
    window_max_quantum: usize,
    quantum_history: [usize; 4],
    quantum_at: usize,
    last_seen_now: f64,
    late: u64,
    concealed: u64,
    resets: u64,
    generation: u64,
}

impl Receiver {
    pub fn try_new(config: Config) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::with_decoder(config, Box::new(Decoder::try_new(config)?))
    }

    /// Creates a receiver around an injected frame decoder (the production
    /// Opus decoder via `try_new`, or a deterministic test decoder).
    pub fn with_decoder(
        config: Config,
        decoder: Box<dyn FrameDecoder>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let params = SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2)
            .oversampling_factor(256)
            .interpolation(SincInterpolationType::Linear);
        Ok(Self {
            config,
            decoder,
            asrc: Async::new_sinc(
                1.0,
                1.01,
                &params,
                CHUNK,
                config.channels(),
                FixedAsync::Output,
            )?,
            limiter: OutputLimiter::new(),
            active: None,
            render_quantum: CHUNK,
            window_max_quantum: CHUNK,
            quantum_history: [CHUNK; 4],
            quantum_at: 0,
            last_seen_now: f64::NEG_INFINITY,
            late: 0,
            concealed: 0,
            resets: 0,
            generation: 0,
        })
    }

    pub fn buffer_ms(&self) -> f64 {
        match &self.active {
            Some(active) => (active.delay * 1000.0).max(0.0),
            None => INITIAL_DELAY * 1000.0,
        }
    }

    /// True buffered audio: occupied slots plus staged decoded PCM.
    pub fn queued_frames(&self) -> usize {
        match &self.active {
            Some(active) => {
                let slots = active.slots.iter().filter(|slot| slot.len != 0).count();
                active.pcm_frames + slots * FRAME
            }
            None => 0,
        }
    }

    /// Buffered occupancy in milliseconds (see `queued_frames`).
    pub fn occupancy_ms(&self) -> f64 {
        self.queued_frames() as f64 / RATE * 1000.0
    }

    fn grow_delay(delay: &mut f64) {
        *delay = (*delay + BURST_GROW).min(MAX_DELAY);
    }

    /// Grow real playout headroom and shorten the next evaluate() to the
    /// next render, so its raised floor starts the existing ASRC adjust
    /// within one chunk instead of after two 2 s windows. Growth happens
    /// only on a genuine jitter squeeze (severe slack, or a second
    /// consecutive starved frame), at most once per evaluate window.
    fn fast_grow(active: &mut ActiveStream, floor0: f64, severe: bool, now: f64) {
        let squeezed = severe || active.window_min < floor0 - 2.0 * FRAME_SECONDS;
        if !squeezed || now - active.last_headroom_grow < WINDOW {
            return;
        }
        active.last_headroom_grow = now;
        // Burst-grow the delay target at most once per window too: bumping
        // it on every concealed/late frame saturates the cap within one
        // burst and blinds the slack EMA.
        Self::grow_delay(&mut active.delay);
        active.dynamic_headroom = (active.dynamic_headroom + HEADROOM_GROW).min(HEADROOM_MAX);
        if active.adjust == 0.0 {
            if !active.window_min.is_finite() {
                active.window_min = -active.dynamic_headroom;
            }
            active.previous_min = active.window_min;
            active.window_start = now - WINDOW;
        }
    }

    pub fn resets(&self) -> u64 {
        self.resets
    }
    pub fn dynamic_headroom_ms(&self) -> f64 {
        match &self.active {
            Some(active) => active.dynamic_headroom * 1000.0,
            None => 0.0,
        }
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
            if let Some(active) = &mut self.active
                && !active.started
                && let PlayoutState::Priming { deadline, .. } = &mut active.playout
            {
                *deadline += (steady - self.render_quantum) as f64 / RATE;
            }
            self.render_quantum = steady;
        }
    }

    /// Full structural reset: drops the active stream, resets decoder,
    /// ASRC and limiter, and bumps `generation` so downstream callers can
    /// flush staged PCM/DSP. `count_reset` preserves the legacy `resets()`
    /// telemetry (only distance-jump re-anchors counted there).
    fn reset_stream(&mut self, count_reset: bool) {
        self.active = None;
        self.decoder.reset();
        self.asrc.reset();
        self.limiter.reset();
        self.generation = self.generation.wrapping_add(1);
        if count_reset {
            self.resets += 1;
        }
    }

    /// Legacy full clear: stream reset plus device quantum reset.
    pub fn clear(&mut self) {
        self.reset_stream(false);
        self.window_max_quantum = CHUNK;
        self.render_quantum = CHUNK;
        self.quantum_history = [CHUNK; 4];
        self.quantum_at = 0;
    }

    fn insert_accepted(
        &mut self,
        header: &Header,
        primary: &[u8],
        tail: Option<&[u8]>,
        arrival: f64,
    ) {
        let Some(active) = &mut self.active else {
            return;
        };
        active.last_seen_arrival = arrival;
        active.last_arrival = arrival;
        active.insert(header.sequence, primary, arrival);
        if let Some(tail) = tail {
            let previous = header.sequence.wrapping_sub(1);
            // The base the tail is measured against: priming may still
            // move its earliest back to this very packet.
            if let PlayoutState::Priming {
                earliest_seq,
                earliest_ts,
                ..
            } = &mut active.playout
                && previous.wrapping_sub(*earliest_seq) as i32 == -1
            {
                *earliest_seq = previous;
                *earliest_ts = earliest_ts.wrapping_sub(FRAME as u64);
            }
            let (base_seq, _) = active.next_pair().unwrap_or((header.sequence, 0));
            let behind = previous.wrapping_sub(base_seq) as i32;
            if behind >= 0 && behind < SLOTS as i32 {
                active.insert(previous, tail, arrival);
            }
        }
        if header.timestamp.wrapping_sub(active.latest_timestamp) as i64 > 0 {
            active.latest_timestamp = header.timestamp;
        }
        let delta_ts = header.timestamp.wrapping_sub(match active.clock_anchor {
            Some((ts, _)) => ts,
            None => header.timestamp,
        }) as i64;
        match active.clock_anchor {
            Some((_, time)) if arrival - time >= 10.0 && delta_ts > 0 => {
                let measured = delta_ts as f64 / (RATE * (arrival - time));
                let in_range = (0.998..=1.002).contains(&measured);
                if in_range {
                    active.rate += 0.25 * (measured - active.rate);
                }
                if in_range || arrival - time >= 60.0 {
                    active.clock_anchor = Some((header.timestamp, arrival));
                }
            }
            Some(_) => {}
            None => active.clock_anchor = Some((header.timestamp, arrival)),
        }
    }

    pub fn push(&mut self, packet: &[u8], arrival_in: f64) -> Result<(), &'static str> {
        if !arrival_in.is_finite() {
            return Err("arrival time");
        }
        // Validate everything before mutating any timing state: a stream
        // of malformed-tail packets can never keep last_arrival fresh.
        let (header, payload) = Header::parse(packet, self.config, MAX_DATAGRAM)?;
        let (primary, tail) = payload_parts(payload, header.redundant)?;
        let arrival = match &self.active {
            Some(active) => arrival_in.max(active.last_seen_arrival),
            None => arrival_in,
        };
        for _ in 0..2 {
            if self.active.is_none() {
                self.active = Some(ActiveStream::new_anchor(
                    &header,
                    arrival,
                    self.render_quantum,
                    self.late,
                    self.concealed,
                ));
            }
            enum Base {
                Priming { earliest_seq: u32, earliest_ts: u64 },
                Streaming { next_seq: u32, next_ts: u64 },
                Fading { next_seq: u32, next_ts: u64 },
                Stalled { next_seq: u32, next_ts: u64 },
            }
            let base = match &self.active.as_ref().expect("active").playout {
                PlayoutState::Priming {
                    earliest_seq,
                    earliest_ts,
                    ..
                } => Base::Priming {
                    earliest_seq: *earliest_seq,
                    earliest_ts: *earliest_ts,
                },
                PlayoutState::Streaming { next_seq, next_ts } => Base::Streaming {
                    next_seq: *next_seq,
                    next_ts: *next_ts,
                },
                PlayoutState::Fading {
                    next_seq, next_ts, ..
                } => Base::Fading {
                    next_seq: *next_seq,
                    next_ts: *next_ts,
                },
                PlayoutState::Stalled { next_seq, next_ts } => Base::Stalled {
                    next_seq: *next_seq,
                    next_ts: *next_ts,
                },
            };
            match base {
                Base::Stalled { next_seq, next_ts } => {
                    // Resume in place: discard stale slots/staging but keep
                    // drift, delay, and headroom state so a jitter burst
                    // does not restart adaptation from zero.
                    let distance = header.sequence.wrapping_sub(next_seq) as i32;
                    if distance < 0 {
                        self.late += 1;
                        return Ok(());
                    }
                    if distance >= SLOTS as i32 {
                        self.reset_stream(true);
                        continue;
                    }
                    let expected = next_ts.wrapping_add(distance as u64 * FRAME as u64);
                    if header.timestamp != expected {
                        return Err("timestamp discontinuity");
                    }
                    {
                        let active = self.active.as_mut().expect("active");
                        for slot in &mut active.slots {
                            slot.len = 0;
                        }
                        active.pcm_frames = 0;
                        active.holding = false;
                        active.playout = PlayoutState::Streaming {
                            next_seq: header.sequence,
                            next_ts: header.timestamp,
                        };
                    }
                    self.generation = self.generation.wrapping_add(1);
                    self.insert_accepted(&header, primary, tail, arrival);
                    return Ok(());
                }
                Base::Priming {
                    earliest_seq,
                    earliest_ts,
                } => {
                    let delta = header.sequence.wrapping_sub(earliest_seq) as i32;
                    if delta < 0 {
                        if delta < -(SLOTS as i32) {
                            return Ok(()); // ancient seq on a priming stream: drop
                        }
                        let expected =
                            earliest_ts.wrapping_add((delta as u64).wrapping_mul(FRAME as u64));
                        if header.timestamp != expected {
                            return Err("timestamp discontinuity");
                        }
                        if self
                            .active
                            .as_ref()
                            .expect("active")
                            .slot_present(header.sequence)
                        {
                            return Ok(());
                        }
                        if let Some(active) = &mut self.active
                            && let PlayoutState::Priming {
                                earliest_seq: e,
                                earliest_ts: t,
                                ..
                            } = &mut active.playout
                        {
                            *e = header.sequence;
                            *t = header.timestamp;
                        }
                        self.insert_accepted(&header, primary, tail, arrival);
                        return Ok(());
                    }
                    if delta >= SLOTS as i32 {
                        self.reset_stream(true);
                        continue;
                    }
                    let expected = earliest_ts.wrapping_add(delta as u64 * FRAME as u64);
                    if header.timestamp != expected {
                        return Err("timestamp discontinuity");
                    }
                    if self
                        .active
                        .as_ref()
                        .expect("active")
                        .slot_present(header.sequence)
                    {
                        return Ok(());
                    }
                    self.insert_accepted(&header, primary, tail, arrival);
                    return Ok(());
                }
                Base::Streaming { next_seq, next_ts } | Base::Fading { next_seq, next_ts } => {
                    let distance = header.sequence.wrapping_sub(next_seq) as i32;
                    if distance < 0 {
                        // Late or already-played: counted, never resurrected,
                        // never written to a slot, never touches timing.
                        self.late += 1;
                        return Ok(());
                    }
                    if distance >= SLOTS as i32 {
                        self.reset_stream(true);
                        continue;
                    }
                    let expected = next_ts.wrapping_add(distance as u64 * FRAME as u64);
                    if header.timestamp != expected {
                        return Err("timestamp discontinuity");
                    }
                    if self
                        .active
                        .as_ref()
                        .expect("active")
                        .slot_present(header.sequence)
                    {
                        return Ok(());
                    }
                    self.insert_accepted(&header, primary, tail, arrival);
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn restart_window(active: &mut ActiveStream, now: f64, late: u64, concealed: u64) {
        active.window_start = now;
        active.window_min = f64::INFINITY;
        active.previous_min = f64::INFINITY;
        active.window_late_start = late;
        active.window_concealed_start = concealed;
        active.clean_windows = 0;
    }

    fn evaluate(&mut self, now: f64) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.window_start.is_nan() || active.adjust != 0.0 {
            Self::restart_window(active, now, self.late, self.concealed);
            return;
        }
        if now - active.window_start < WINDOW {
            return;
        }
        let complete = active.previous_min.is_finite();
        let slack = active.window_min.min(active.previous_min);
        if self.late == active.window_late_start && self.concealed == active.window_concealed_start
        {
            active.clean_windows += 1;
        } else {
            active.clean_windows = 0;
        }
        active.window_late_start = self.late;
        active.window_concealed_start = self.concealed;
        active.previous_min = active.window_min;
        active.window_min = f64::INFINITY;
        active.window_start = now;
        if self.window_max_quantum > 0 && self.window_max_quantum < self.render_quantum {
            self.render_quantum = self.window_max_quantum;
        }
        self.window_max_quantum = CHUNK;
        if !complete {
            return;
        }
        if active.clean_windows >= 2 && active.dynamic_headroom > 0.0 {
            active.dynamic_headroom = (active.dynamic_headroom - HEADROOM_SHRINK).max(0.0);
            active.clean_windows = 0;
        }
        // The consumer pulls a whole quantum at once, so decoding can happen
        // up to one quantum before the audio is needed.
        let floor =
            self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM + active.dynamic_headroom;
        let occupancy = (active.pcm_frames
            + active.slots.iter().filter(|slot| slot.len != 0).count() * FRAME)
            as f64
            / RATE;
        let surplus = (slack - floor).max(occupancy - floor - FRAME_SECONDS);
        // Surplus is recovered smoothly by the bounded ASRC stretch below;
        // adjust is capped symmetrically so a sustained sender-ahead drift
        // can never blind evaluate() for tens of seconds. No buffered slot
        // is ever hard-skipped (that spliced cold-decoded audio).
        if surplus.abs() >= 0.001 {
            active.adjust = surplus.clamp(-FRAME_SECONDS, FRAME_SECONDS);
            Self::restart_window(active, now, self.late, self.concealed);
        }
    }

    fn decode_next(&mut self, now: f64, needed: usize) -> Result<(), &'static str> {
        let channels = self.config.channels();
        let Some(active) = &mut self.active else {
            return Err("receiver state");
        };
        let (seq, ts) = active.next_pair().ok_or("receiver state")?;
        let advance = (seq.wrapping_add(1), ts.wrapping_add(FRAME as u64));
        let needed_at = now + (active.pcm_frames + CHUNK).saturating_sub(needed) as f64 / RATE;
        let floor0 = self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM;
        let _ = floor0;
        let newer = active.latest_timestamp.wrapping_sub(ts) as i64 > 0;
        let slot_index = seq as usize % SLOTS;
        let (slot_len, slot_seq, slot_arrival) = {
            let slot = &active.slots[slot_index];
            (slot.len, slot.sequence, slot.arrival)
        };
        let present = slot_len != 0 && slot_seq == seq;
        let mut fading = matches!(active.playout, PlayoutState::Fading { .. });
        if fading && !present && newer {
            // Packets resumed arriving: leave Fading for the streaming
            // conceal path, whose holding-skip lets playout recede until
            // arrivals catch up instead of fading to a stall.
            active.playout = PlayoutState::Streaming {
                next_seq: seq,
                next_ts: ts,
            };
            fading = false;
        }
        // A packet arriving during Fading cancels the fade by playing.
        if fading && present {
            active.playout = PlayoutState::Streaming {
                next_seq: seq,
                next_ts: ts,
            };
        }
        let dest_start = active.pcm_frames * channels;
        let dest_end = (active.pcm_frames + FRAME) * channels;
        if present && !matches!(active.playout, PlayoutState::Fading { .. }) {
            let decoded = self
                .decoder
                .decode(
                    &active.slots[slot_index].data[..slot_len],
                    &mut active.pcm[dest_start..dest_end],
                )
                .is_err();
            active.slots[slot_index].len = 0;
            for sample in &mut active.pcm[dest_start..dest_end] {
                *sample = sanitize_sample(*sample);
            }
            if decoded {
                self.concealed += 1;
                self.decoder
                    .decode_plc(&mut active.pcm[dest_start..dest_end])?;
                for sample in &mut active.pcm[dest_start..dest_end] {
                    *sample = sanitize_sample(*sample);
                }
                Self::fast_grow(active, floor0, false, now);
            }
            let slack = needed_at - slot_arrival;
            active.window_min = active.window_min.min(slack);
            active.delay = (active.delay + 0.05 * (slack - active.delay)).clamp(0.0, MAX_DELAY);
            if slack < floor0 - 2.0 * FRAME_SECONDS {
                Self::fast_grow(active, floor0, false, now);
            }
            active.holding = false;
            if let PlayoutState::Streaming { next_seq, next_ts } = &mut active.playout {
                *next_seq = advance.0;
                *next_ts = advance.1;
            }
            active.pcm_frames += FRAME;
            return Ok(());
        }
        if present {
            // Fading with the awaited packet now present: play it as-is.
            active.playout = PlayoutState::Streaming {
                next_seq: seq,
                next_ts: ts,
            };
            let decoded = self
                .decoder
                .decode(
                    &active.slots[slot_index].data[..slot_len],
                    &mut active.pcm[dest_start..dest_end],
                )
                .is_err();
            active.slots[slot_index].len = 0;
            for sample in &mut active.pcm[dest_start..dest_end] {
                *sample = sanitize_sample(*sample);
            }
            if decoded {
                self.concealed += 1;
                self.decoder
                    .decode_plc(&mut active.pcm[dest_start..dest_end])?;
                for sample in &mut active.pcm[dest_start..dest_end] {
                    *sample = sanitize_sample(*sample);
                }
                Self::fast_grow(active, floor0, false, now);
            }
            active.holding = false;
            active.playout = PlayoutState::Streaming {
                next_seq: seq.wrapping_add(1),
                next_ts: ts.wrapping_add(FRAME as u64),
            };
            active.pcm_frames += FRAME;
            return Ok(());
        }
        if newer && !fading {
            // Missing slot with a newer packet already buffered: conceal
            // once (PLC) and advance, exactly as the legacy holding path.
            {
                let slot = &mut active.slots[slot_index];
                slot.sequence = seq;
                slot.arrival = needed_at;
            }
            if let PlayoutState::Streaming { next_seq, next_ts } = &mut active.playout {
                *next_seq = advance.0;
                *next_ts = advance.1;
            }
            if std::mem::take(&mut active.holding) {
                return Ok(());
            }
            self.concealed += 1;
            self.decoder
                .decode_plc(&mut active.pcm[dest_start..dest_end])?;
            for sample in &mut active.pcm[dest_start..dest_end] {
                *sample = sanitize_sample(*sample);
            }
            Self::fast_grow(active, floor0, false, now);
            active.pcm_frames += FRAME;
            return Ok(());
        }
        // Missing and nothing newer while still Streaming: legacy PLC
        // conceal (arrivals are merely late, not stopped — the fade is
        // entered from render only on wall-clock starvation).
        if matches!(active.playout, PlayoutState::Streaming { .. }) {
            self.concealed += 1;
            self.decoder
                .decode_plc(&mut active.pcm[dest_start..dest_end])?;
            for sample in &mut active.pcm[dest_start..dest_end] {
                *sample = sanitize_sample(*sample);
            }
            let severe = active.holding;
            if !std::mem::replace(&mut active.holding, true) {
                active.adjust = active.adjust.min(0.0);
                Self::restart_window(active, now, self.late, self.concealed);
            }
            if let PlayoutState::Streaming { next_seq, next_ts } = &mut active.playout {
                *next_seq = advance.0;
                *next_ts = advance.1;
            }
            Self::fast_grow(active, floor0, severe, now);
            active.pcm_frames += FRAME;
            return Ok(());
        }
        // Fading: bounded PLC tail with cosine envelope (below).
        self.concealed += 1;
        self.decoder
            .decode_plc(&mut active.pcm[dest_start..dest_end])?;
        for sample in &mut active.pcm[dest_start..dest_end] {
            *sample = sanitize_sample(*sample);
        }
        let (fade_pos, fade_total) = match &mut active.playout {
            PlayoutState::Fading {
                fade_pos,
                fade_total,
                ..
            } => (*fade_pos, *fade_total),
            _ => (0, FADE_FRAMES),
        };
        for (index, sample) in active.pcm[dest_start..dest_end].iter_mut().enumerate() {
            let position = fade_pos + index / channels;
            let gain = if fade_total == 0 {
                0.0
            } else {
                (0.5 * (1.0 + (std::f32::consts::PI * position as f32 / fade_total as f32).cos()))
                    .clamp(0.0, 1.0)
            };
            *sample *= gain;
        }
        if let PlayoutState::Fading {
            next_seq,
            next_ts,
            plc_frames,
            fade_pos: pos,
            ..
        } = &mut active.playout
        {
            *next_seq = seq.wrapping_add(1);
            *next_ts = ts.wrapping_add(FRAME as u64);
            *plc_frames += 1;
            *pos += FRAME;
            if *pos >= fade_total {
                let (done_seq, done_ts) = (*next_seq, *next_ts);
                active.playout = PlayoutState::Stalled {
                    next_seq: done_seq,
                    next_ts: done_ts,
                };
                self.generation = self.generation.wrapping_add(1);
            }
        }
        Self::fast_grow(active, floor0, true, now);
        active.pcm_frames += FRAME;
        Ok(())
    }

    pub fn render(&mut self, now_in: f64, out: &mut [f32]) -> Result<(), &'static str> {
        let channels = self.config.channels();
        if out.len() != CHUNK * channels {
            return Err("destination chunk");
        }
        if !now_in.is_finite() {
            out.fill(0.0);
            return Ok(());
        }
        let now = now_in.max(self.last_seen_now);
        self.last_seen_now = now;
        if self.active.is_none() {
            out.fill(0.0);
            return Ok(());
        }
        // Priming gate and stall entry, resolved before borrowing below.
        enum Gate {
            Silence,
            Proceed,
        }
        let gate = {
            let active = self.active.as_mut().expect("active checked");
            match &mut active.playout {
                PlayoutState::Priming {
                    deadline,
                    earliest_seq,
                    earliest_ts,
                } => {
                    if now < *deadline {
                        Gate::Silence
                    } else {
                        let (seq, ts) = (*earliest_seq, *earliest_ts);
                        active.playout = PlayoutState::Streaming {
                            next_seq: seq,
                            next_ts: ts,
                        };
                        Gate::Proceed
                    }
                }
                PlayoutState::Stalled { .. } => Gate::Silence,
                _ => Gate::Proceed,
            }
        };
        if matches!(gate, Gate::Silence) {
            out.fill(0.0);
            return Ok(());
        }
        // Wall-clock stall with sparse renders: no packet has arrived for
        // STALL seconds, so any fade has long finished — go straight to
        // Stalled silence instead of producing fresh PLC into this chunk.
        let stalled_now = {
            let active = self.active.as_ref().expect("active");
            now - active.last_arrival > STALL
                && matches!(
                    active.playout,
                    PlayoutState::Streaming { .. } | PlayoutState::Fading { .. }
                )
        };
        if stalled_now {
            let active = self.active.as_mut().expect("active");
            let (next_seq, next_ts) = active.next_pair().expect("streaming/fading");
            active.playout = PlayoutState::Stalled { next_seq, next_ts };
            self.generation = self.generation.wrapping_add(1);
            out.fill(0.0);
            return Ok(());
        }
        // Wall-clock starvation: no arrival for FADE_AFTER while playout
        // has run dry starts the bounded fade-to-silence tail.
        if matches!(
            self.active.as_ref().expect("active").playout,
            PlayoutState::Streaming { .. }
        ) && now - self.active.as_ref().expect("active").last_arrival > FADE_AFTER
        {
            let active = self.active.as_mut().expect("active");
            if let PlayoutState::Streaming { next_seq, next_ts } = active.playout {
                active.playout = PlayoutState::Fading {
                    next_seq,
                    next_ts,
                    plc_frames: 0,
                    fade_pos: 0,
                    fade_total: FADE_FRAMES,
                };
            }
        }
        if let Some(active) = &mut self.active {
            active.started = true;
        }
        self.evaluate(now);
        let (_adjust, rate, ratio_now) = {
            let active = self.active.as_ref().expect("active");
            let buffered_ms = (active.pcm_frames
                + active.slots.iter().filter(|slot| slot.len != 0).count() * FRAME)
                as f64
                / RATE
                * 1000.0;
            let speed = if active.adjust > 0.0 && buffered_ms > SKIP_SURPLUS * 1000.0 {
                // Emergency catch-up: bounded stretch while a large
                // surplus backlog drains (replaces the old hard skip),
                // kept inside the ASRC ratio range [~0.99, 1.01].
                0.991
            } else if active.adjust > 0.0 {
                1.0 - STRETCH
            } else if active.adjust < 0.0 {
                1.0 + STRETCH
            } else {
                1.0
            };
            let ratio =
                active.ratio + (speed / active.rate - active.ratio).clamp(-0.000125, 0.000125);
            (active.adjust, active.rate, ratio)
        };
        let _ = rate;
        let ratio_now = ratio_now.clamp(0.991, 1.01);
        if let Some(active) = &mut self.active {
            active.ratio = ratio_now;
        }
        self.asrc
            .as_adjustable()
            .ok_or("ASRC not adjustable")?
            .set_resample_ratio(ratio_now, true)
            .map_err(|_| "ASRC ratio")?;
        let needed = self.asrc.input_frames_next();
        loop {
            let pcm_frames = self.active.as_ref().map(|a| a.pcm_frames).unwrap_or(0);
            if pcm_frames >= needed {
                break;
            }
            if (pcm_frames + FRAME) * channels > FRAME * 4 {
                // Staging overflow: clean reset and silence, never an
                // error loop or double-played staging residue.
                self.reset_stream(false);
                out.fill(0.0);
                return Ok(());
            }
            self.decode_next(now, needed)?;
        }
        let processed = {
            let active = self.active.as_mut().expect("active");
            let input = InterleavedSlice::new(&active.pcm[..needed * channels], channels, needed)
                .map_err(|_| "ASRC input")?;
            let mut output =
                InterleavedSlice::new_mut(out, channels, CHUNK).map_err(|_| "ASRC output")?;
            self.asrc.process_into_buffer(&input, &mut output, None)
        };
        let used = match processed {
            Ok((used, _)) => used,
            Err(_) => {
                self.reset_stream(false);
                out.fill(0.0);
                return Ok(());
            }
        };
        let (used_frames, adjust_now) = {
            let active = self.active.as_mut().expect("active");
            active
                .pcm
                .copy_within(used * channels..active.pcm_frames * channels, 0);
            active.pcm_frames -= used;
            (used, active.adjust)
        };
        let removed =
            (used_frames as f64 - CHUNK as f64 * self.active.as_ref().expect("active").rate) / RATE;
        if let Some(active) = &mut self.active {
            if adjust_now > 0.0 {
                active.adjust = (adjust_now - removed).max(0.0);
            } else if adjust_now < 0.0 {
                active.adjust = (adjust_now - removed).min(0.0);
            }
        }
        for sample in out.iter_mut() {
            *sample = self.limiter.process(*sample);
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
        // No hard-skip clicks anymore (R-F4): surplus drains via bounded
        // ASRC stretch, so recovery latency is bounded by MAX_DELAY
        // rather than the old skip-calibrated 25 ms.
        assert!(
            r.buffer_ms() <= MAX_DELAY * 1000.0,
            "buffer {} exceeds MAX_DELAY cap",
            r.buffer_ms()
        );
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
            assert!(
                (1.0 / r.active.as_ref().map(|a| a.rate).unwrap_or(1.0) - 1.0 / (1.0 + ppm / 1e6))
                    .abs()
                    < 0.0002
            );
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
        let before = receiver
            .active
            .as_ref()
            .map(|a| a.delay)
            .unwrap_or(INITIAL_DELAY);
        // Starve: no further packets arrive, renders conceal PLC frames.
        for step in 1..=12u32 {
            receiver.render(step as f64 * 0.01, &mut out).unwrap();
        }
        assert!(
            receiver.concealed_frames() > 0,
            "starved renders must conceal"
        );
        assert!(
            receiver
                .active
                .as_ref()
                .map(|a| a.delay)
                .unwrap_or(INITIAL_DELAY)
                > before,
            "fast-grow must raise delay: {before} -> {}",
            receiver
                .active
                .as_ref()
                .map(|a| a.delay)
                .unwrap_or(INITIAL_DELAY)
        );
        assert!(
            receiver
                .active
                .as_ref()
                .map(|a| a.delay)
                .unwrap_or(INITIAL_DELAY)
                <= MAX_DELAY,
            "delay capped: {}",
            receiver
                .active
                .as_ref()
                .map(|a| a.delay)
                .unwrap_or(INITIAL_DELAY)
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
            if receiver
                .active
                .as_ref()
                .map(|a| a.window_min)
                .unwrap_or(f64::INFINITY)
                .is_finite()
            {
                if (5.0..6.0).contains(&now) {
                    worst_slack_step = worst_slack_step.min(
                        receiver
                            .active
                            .as_ref()
                            .map(|a| a.window_min)
                            .unwrap_or(f64::INFINITY),
                    );
                }
                if (9.0..11.0).contains(&now) {
                    worst_slack_recovered = worst_slack_recovered.min(
                        receiver
                            .active
                            .as_ref()
                            .map(|a| a.window_min)
                            .unwrap_or(f64::INFINITY),
                    );
                }
            }
            if headroom_by_6s.is_none() && now >= 6.0 {
                headroom_by_6s = Some(receiver.dynamic_headroom_ms() / 1000.0);
            }
            if now >= 15.0 && concealed_at_15 == 0 {
                concealed_at_15 = receiver.concealed_frames();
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
            receiver.concealed_frames(),
            concealed_at_15,
            "concealing must stop after recovery ({} -> {})",
            concealed_at_15,
            receiver.concealed_frames()
        );
    }

    #[test]
    fn tight_loss_without_tail_conceals_once_cleanly() {
        // Lost packet whose successor carries no redundant tail (tight
        // limit): the loss is concealed exactly once via libopus PLC and
        // rendering continues without error or cascade.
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
                concealed_after_loss = Some(receiver.concealed_frames());
            }
        }
        assert_eq!(receiver.resets, 0);
        assert_eq!(
            concealed_after_loss,
            Some(1),
            "one tight-path loss, PLC fallback, no cascade before tail starvation"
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
        assert_eq!(receiver.late_packets(), 0);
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
        assert_eq!(receiver.late_packets(), 0);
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
        assert_eq!(receiver.late_packets(), 0);
        // The first arrival won: no state advanced for the repeats.
        assert_eq!(
            receiver.active.as_ref().and_then(|a| a.next_pair()),
            Some((0, 0))
        );
        assert_eq!(
            receiver.active.as_ref().map(|a| a.latest_timestamp),
            Some(0)
        );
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
        assert_eq!(receiver.buffer_ms(), INITIAL_DELAY * 1000.0);
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        receiver.active.as_mut().unwrap().delay = 0.5;
        receiver.clear();
        assert_eq!(receiver.buffer_ms(), INITIAL_DELAY * 1000.0);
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
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        {
            let active = receiver.active.as_mut().unwrap();
            active.window_start = 0.0;
            active.adjust = 0.0;
        }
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
        assert_eq!(
            receiver.active.as_ref().and_then(|a| a.next_pair()),
            Some((100, 999_999))
        );
    }

    #[test]
    fn drift_anchor_survives_single_jitter_outlier() {
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        assert_eq!(
            receiver.active.as_ref().unwrap().clock_anchor,
            Some((0, 0.0))
        );
        receiver
            .push(&crafted_packet(config, 1, FRAME as u64), 10.0)
            .unwrap();
        assert_eq!(
            receiver.active.as_ref().unwrap().clock_anchor,
            Some((0, 0.0))
        );
        assert_eq!(receiver.active.as_ref().unwrap().rate, 1.0);
    }

    /// Deterministic decoder that tags every decoded frame with the
    /// sequence embedded in its payload, so sequence identity (each
    /// sequence at most once, strictly forward) can be proven without
    /// Opus perceptual smearing. PLC calls are logged as None.
    #[derive(Clone, Default)]
    struct SeqTagDecoder {
        log: std::sync::Arc<std::sync::Mutex<Vec<Option<u32>>>>,
    }

    impl FrameDecoder for SeqTagDecoder {
        fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<(), &'static str> {
            if packet.len() < 4 {
                return Err("tag");
            }
            let sequence = u32::from_be_bytes(packet[..4].try_into().expect("tag"));
            self.log.lock().expect("log lock").push(Some(sequence));
            out.fill(0.1);
            Ok(())
        }
        fn decode_plc(&mut self, out: &mut [f32]) -> Result<(), &'static str> {
            self.log.lock().expect("log lock").push(None);
            out.fill(0.05);
            Ok(())
        }
        fn reset(&mut self) {
            self.log.lock().expect("log lock").clear();
        }
    }

    fn seq_packet(config: Config, sequence: u32, index: u32) -> Vec<u8> {
        crafted_payload(
            config,
            sequence,
            index as u64 * FRAME as u64,
            &sequence.to_be_bytes(),
        )
    }

    use proptest::prelude::*;

    proptest::proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn decoded_sequences_are_forward_only_under_loss_dup_and_reorder(
            switches in proptest::collection::vec(0u8..=255, 90),
            start in any::<u32>(),
        ) {
            let config = Config {
                stream: Stream::Mic,
                epoch: NonZeroU32::MIN,
            };
            let decoder = SeqTagDecoder::default();
            let log = decoder.log.clone();
            let mut receiver = Receiver::with_decoder(config, Box::new(decoder)).unwrap();
            let total = switches.len() as u32;
            let mut arrivals: Vec<(f64, u32, Vec<u8>)> = Vec::new();
            for index in 0..total {
                let sequence = start.wrapping_add(index);
                let switch = switches[index as usize] % 10;
                let base = index as f64 * FRAME_SECONDS;
                let packet = seq_packet(config, sequence, index);
                match switch {
                    0 => {}
                    1 => {
                        arrivals.push((base, index, packet.clone()));
                        arrivals.push((base, index, packet));
                    }
                    2 => {
                        arrivals.push((base + 5.0 * FRAME_SECONDS, index, packet));
                    }
                    _ => {
                        let jitter = ((switches[index as usize] >> 3) % 3) as f64 * FRAME_SECONDS;
                        arrivals.push((base + jitter, index, packet));
                    }
                }
            }
            arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut out = [0.0; CHUNK];
            let mut next = 0;
            let end = (total + 12) as f64 * FRAME_SECONDS;
            let mut now = 0.0;
            while now < end {
                while let Some((arrival, _, packet)) =
                    arrivals.get(next).filter(|item| item.0 <= now)
                {
                    let packet = packet.clone();
                    let _ = receiver.push(&packet, *arrival);
                    next += 1;
                }
                receiver.render(now, &mut out).unwrap();
                prop_assert!(out.iter().all(|sample| sample.is_finite()));
                now += CHUNK as f64 / RATE;
            }
            let decoded: Vec<u32> = log
                .lock()
                .expect("log lock")
                .iter()
                .filter_map(|entry| *entry)
                .collect();
            for pair in decoded.windows(2) {
                let step = pair[1].wrapping_sub(pair[0]) as i32;
                prop_assert!(
                    step > 0,
                    "decoded sequence {} followed by {} replays or reorders",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    #[test]
    fn starvation_fades_to_silence_bounded_after_last_packet() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut receiver = Receiver::try_new(config).unwrap();
        let mut packet = [0; MAX_DATAGRAM];
        let last_arrival = 5.0 * FRAME_SECONDS;
        for sequence in 0..6u32 {
            let pcm: [f32; FRAME] = std::array::from_fn(|i| {
                let sample = sequence as usize * FRAME + i;
                (2.0 * std::f32::consts::PI * 440.0 * sample as f32 / 48_000.0).sin() * 0.5
            });
            let size = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
            receiver
                .push(&packet[..size], sequence as f64 * FRAME_SECONDS)
                .unwrap();
        }
        let mut peaks: Vec<(f64, f32)> = Vec::new();
        let mut out = [0.0; CHUNK];
        let mut now = 0.0;
        while now <= 0.350 {
            receiver.render(now, &mut out).unwrap();
            let peak = out
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            peaks.push((now, peak));
            now += CHUNK as f64 / RATE;
        }
        let heard_tone = peaks.iter().any(|(at, peak)| *at < 0.10 && *peak > 0.05);
        assert!(heard_tone, "the pushed tone must be audible first");
        let last_audible = peaks
            .iter()
            .filter(|(_, peak)| *peak > 0.01)
            .map(|(at, _)| *at)
            .fold(0.0f64, f64::max);
        assert!(
            last_audible <= last_arrival + 0.110,
            "audible PLC drone until {last_audible} (last arrival {last_arrival})"
        );
        assert!(
            peaks
                .iter()
                .filter(|(at, _)| *at >= last_arrival + 0.120)
                .all(|(_, peak)| *peak < 0.001),
            "starved tail must be silence by {}: {:?}",
            last_arrival + 0.120,
            peaks
        );
    }

    #[test]
    fn malformed_tail_barrage_never_refreshes_last_arrival() {
        fn malformed_redundant(config: Config, sequence: u32) -> Vec<u8> {
            let mut packet = vec![0u8; HEADER + 3];
            Header {
                config,
                sequence,
                timestamp: sequence as u64 * FRAME as u64,
                redundant: true,
            }
            .write(&mut packet)
            .unwrap();
            packet[HEADER..].copy_from_slice(&[9, 9, 9]);
            packet
        }
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver = Receiver::try_new(config).unwrap();
        receiver.push(&crafted_packet(config, 0, 0), 0.0).unwrap();
        let generation = receiver.generation();
        let mut out = [1.0; CHUNK * 2];
        for step in 1..=40u32 {
            let now = step as f64 * 0.010;
            let _ = receiver.push(&malformed_redundant(config, step), now);
            receiver.render(now, &mut out).unwrap();
        }
        assert_eq!(
            receiver.active.as_ref().map(|active| active.last_arrival),
            Some(0.0),
            "malformed tails refreshed the stall timer"
        );
        assert!(
            matches!(
                receiver.active.as_ref().map(|active| active.playout),
                Some(PlayoutState::Stalled { .. })
            ),
            "barrage must end in the stalled state, got {:?}",
            receiver.active.as_ref().map(|active| active.playout)
        );
        assert!(
            receiver.generation() > generation,
            "stall transition must bump generation"
        );
        assert!(out.iter().all(|sample| *sample == 0.0));
        let (next_sequence, next_timestamp) = receiver
            .active
            .as_ref()
            .and_then(ActiveStream::next_pair)
            .expect("stalled pair");
        receiver
            .push(&crafted_packet(config, next_sequence, next_timestamp), 0.41)
            .unwrap();
        assert!(
            matches!(
                receiver.active.as_ref().map(|active| active.playout),
                Some(PlayoutState::Streaming { .. })
            ),
            "resume must return to streaming, got {:?}",
            receiver.active.as_ref().map(|active| active.playout)
        );
    }

    #[test]
    fn sustained_sender_ahead_drift_stays_bounded() {
        for ppm in [1000.0, 2500.0] {
            let receiver = run(90.0, 480, ppm, |_| Some(0.001));
            assert_eq!(receiver.resets, 0, "ppm={ppm}: drift must not reset");
            assert!(
                receiver.buffer_ms() <= MAX_DELAY * 1000.0,
                "ppm={ppm}: buffer {} exceeds cap",
                receiver.buffer_ms()
            );
            assert!(
                receiver.occupancy_ms() < 120.0,
                "ppm={ppm}: occupancy {} grows without bound",
                receiver.occupancy_ms()
            );
            // Inside the anchor's acceptance range the rate estimate must
            // learn the drift. At +2500 ppm the range guard deliberately
            // rejects the measurement as an outlier, so boundedness above
            // (handled by ASRC stretch) is the invariant instead.
            if ppm <= 1000.0 {
                let rate = receiver.active.as_ref().map(|a| a.rate).unwrap_or(1.0);
                assert!(
                    (1.0 / rate - 1.0 / (1.0 + ppm / 1e6)).abs() < 0.0015,
                    "ppm={ppm}: rate estimate {} did not learn the drift",
                    rate
                );
            }
        }
    }

    /// Injects poisoned samples for the first decoded frames, then a clean
    /// tone. The bad frames interleave NaN with a real tone sample: with
    /// pre-ASRC sanitization the tone half survives, without it every
    /// resampler window contains a NaN and the output is forced to zero.
    struct BadThenGoodDecoder {
        calls: usize,
    }

    impl FrameDecoder for BadThenGoodDecoder {
        fn decode(&mut self, _packet: &[u8], out: &mut [f32]) -> Result<(), &'static str> {
            self.calls += 1;
            match self.calls {
                1..=3 => {
                    for (index, sample) in out.iter_mut().enumerate() {
                        *sample = if index % 2 == 0 { f32::NAN } else { 0.8 };
                    }
                }
                4 => {
                    for (index, sample) in out.iter_mut().enumerate() {
                        *sample = if index % 2 == 0 { 1e6 } else { -1e6 };
                    }
                }
                _ => out.fill(0.4),
            }
            Ok(())
        }
        fn decode_plc(&mut self, out: &mut [f32]) -> Result<(), &'static str> {
            out.fill(1e6);
            Ok(())
        }
        fn reset(&mut self) {
            self.calls = 0;
        }
    }

    #[test]
    fn nan_and_spike_frames_do_not_poison_asrc_history() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut receiver =
            Receiver::with_decoder(config, Box::new(BadThenGoodDecoder { calls: 0 })).unwrap();
        let mut pushed = 0u32;
        let total = 40u32;
        let mut out = [0.0; CHUNK];
        let mut peak = 0.0f32;
        let mut bad_phase_tone = false;
        let mut now = 0.0;
        while now < 0.400 {
            while pushed < total && pushed as f64 * FRAME_SECONDS <= now {
                let packet = seq_packet(config, pushed, pushed);
                receiver
                    .push(&packet, pushed as f64 * FRAME_SECONDS)
                    .unwrap();
                pushed += 1;
            }
            receiver.render(now, &mut out).unwrap();
            for sample in &out {
                assert!(sample.is_finite(), "poisoned sample reached the output");
                assert!(
                    sample.abs() <= 1.0,
                    "unbounded sample {sample} reached output"
                );
            }
            let chunk_peak = out.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            if (0.020..0.040).contains(&now) && chunk_peak > 0.05 {
                bad_phase_tone = true;
            }
            if now > 0.300 {
                peak = peak.max(chunk_peak);
            }
            now += CHUNK as f64 / RATE;
        }
        assert!(
            bad_phase_tone,
            "tone interleaved with NaN was lost: pre-ASRC sanitization missing"
        );
        assert!(
            peak > 0.2,
            "clean tone never recovered after NaN/spike frames (peak {peak})"
        );
    }
}
