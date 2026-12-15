use crate::platform::Device;
use omamic_core::media::receiver::{CHUNK, Receiver};
use omamic_core::protocol::MAX_DATAGRAM;
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Instant,
};

const BLOCK: usize = 2048;
const PACKETS: usize = 32;
/// How much microphone audio may wait for the engine before a callback drops
/// its block. Sized in time, not callbacks: bursts range from 1 to 40 ms.
const CAPTURE_MS: usize = 200;
const CAPTURE_SAMPLES: usize = CAPTURE_MS * omamic_core::pcm::RATE as usize / 1000;

#[derive(Clone, Copy)]
pub struct Captured {
    pub samples: [f32; BLOCK],
    pub len: usize,
    pub at: Instant,
    /// Audio was dropped just before this block.
    pub gap: bool,
}
/// One capture callback's samples in the sample ring.
struct Block {
    len: usize,
    at: Instant,
    gap: bool,
}
/// Owned by the capture callback.
struct Capture {
    samples: Producer<f32>,
    blocks: Producer<Block>,
    gap: bool,
}
struct Packet {
    len: usize,
    arrival: f64,
    data: [u8; MAX_DATAGRAM],
}

pub struct GainLimiter {
    pub gain: f32,
    limiter: f32,
}
impl GainLimiter {
    pub fn new(gain: f32) -> Self {
        Self { gain, limiter: 1.0 }
    }
    pub fn process<const CHANNELS: usize>(&mut self, samples: &mut [f32], target: f32) {
        for frame in samples.as_chunks_mut::<CHANNELS>().0 {
            self.gain += (target - self.gain).clamp(-1.0 / 480.0, 1.0 / 480.0);
            let mut peak = 0.0f32;
            for sample in frame.iter_mut() {
                *sample = if sample.is_finite() {
                    *sample * self.gain
                } else {
                    0.0
                };
                peak = peak.max(sample.abs());
            }
            let required = (0.95 / peak.max(0.95)).min(1.0);
            self.limiter = required.min(self.limiter + (1.0 - self.limiter) * 0.0002);
            for sample in frame {
                *sample *= self.limiter;
            }
        }
    }
}

/// Owned by the render callback. The engine hands receivers and packets over
/// through rings and gets replaced receivers back, so nothing is allocated or
/// freed on the realtime thread.
struct Render {
    packets: Consumer<Packet>,
    installs: Consumer<Option<Box<Receiver>>>,
    retired: Producer<Box<Receiver>>,
    receiver: Option<Box<Receiver>>,
    pcm: [f32; CHUNK * 2],
    offset: usize,
    level: GainLimiter,
}

struct Bridge {
    capture: UnsafeCell<Capture>,
    render: UnsafeCell<Render>,
    silenced: Arc<AtomicBool>,
    origin: Instant,
    active: AtomicBool,
    gain: AtomicU32,
    callback_frames: AtomicU64,
    late: AtomicU64,
    concealed: AtomicU64,
    buffer_us: AtomicU64,
    dropped_packets: AtomicU64,
    capture_drops: AtomicU64,
    push_errors: AtomicU64,
    render_errors: AtomicU64,
}

struct Ends {
    samples: Consumer<f32>,
    blocks: Consumer<Block>,
    packets: Producer<Packet>,
    installs: Producer<Option<Box<Receiver>>>,
    retired: Consumer<Box<Receiver>>,
}

impl Ends {
    fn capture(&mut self) -> Option<Captured> {
        let block = self.blocks.pop().ok()?;
        let mut captured = Captured {
            samples: [0.0; BLOCK],
            len: block.len,
            at: block.at,
            gap: block.gap,
        };
        self.samples
            .pop_entire_slice(&mut captured.samples[..block.len])
            .ok()?;
        Some(captured)
    }
}

impl Bridge {
    fn try_new(silenced: Arc<AtomicBool>) -> std::io::Result<(Box<Self>, Ends)> {
        let (samples_tx, samples) = RingBuffer::new(CAPTURE_SAMPLES);
        let (blocks_tx, blocks) = RingBuffer::new(CAPTURE_MS);
        let (packets, packets_rx) = RingBuffer::new(PACKETS);
        let (installs, installs_rx) = RingBuffer::new(4);
        let (retired_tx, retired) = RingBuffer::new(4);
        let bridge = Box::new(Self {
            capture: UnsafeCell::new(Capture {
                samples: samples_tx,
                blocks: blocks_tx,
                gap: false,
            }),
            render: UnsafeCell::new(Render {
                packets: packets_rx,
                installs: installs_rx,
                retired: retired_tx,
                receiver: None,
                pcm: [0.0; CHUNK * 2],
                offset: CHUNK,
                level: GainLimiter::new(1.0),
            }),
            silenced,
            origin: Instant::now(),
            active: AtomicBool::new(false),
            gain: AtomicU32::new(1.0f32.to_bits()),
            callback_frames: AtomicU64::new(0),
            late: AtomicU64::new(0),
            concealed: AtomicU64::new(0),
            buffer_us: AtomicU64::new(0),
            dropped_packets: AtomicU64::new(0),
            capture_drops: AtomicU64::new(0),
            push_errors: AtomicU64::new(0),
            render_errors: AtomicU64::new(0),
        });
        let ends = Ends {
            samples,
            blocks,
            packets,
            installs,
            retired,
        };
        Ok((bridge, ends))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, uniffi::Record)]
pub struct AudioInfo {
    pub input_rate: i32,
    pub output_rate: i32,
    pub input_exclusive: i32,
    pub output_exclusive: i32,
    pub input_low_latency: i32,
    pub output_low_latency: i32,
    pub input_buffer: i32,
    pub output_buffer: i32,
    pub input_xruns: i32,
    pub output_xruns: i32,
    /// Bit 0 is set once the input failed or moved to another device, bit 1
    /// for the output.
    pub error: i32,
    pub source: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, uniffi::Record)]
pub struct ListeningStats {
    pub buffer_ms: f64,
    pub late: u64,
    pub concealed: u64,
}

pub struct Audio {
    // Dropped first: closing the device joins the callbacks that use `bridge`.
    device: Device,
    bridge: Box<Bridge>,
    ends: Ends,
}
impl Audio {
    pub fn open(
        mic: bool,
        playback: bool,
        input: i32,
        output: i32,
        source: i32,
        silenced: Arc<AtomicBool>,
    ) -> omamic_core::transport::Result<Self> {
        let (mut bridge, ends) = Bridge::try_new(silenced)?;
        let pointer = (&mut *bridge as *mut Bridge).cast();
        // SAFETY: bridge has a stable heap address and outlives the device, which is dropped first.
        let device = unsafe { Device::open(pointer, mic, playback, input, output, source) }
            .ok_or(crate::failure::Failure::AudioUnavailable)?;
        Ok(Self {
            device,
            bridge,
            ends,
        })
    }
    pub fn start(&mut self) -> omamic_core::transport::Result<()> {
        self.bridge.active.store(true, Ordering::Release);
        if !self.device.start() {
            return Err(crate::failure::Failure::AudioUnavailable.into());
        }
        Ok(())
    }
    pub fn silence(&self) {
        self.bridge.active.store(false, Ordering::Release);
    }
    pub fn fault(&self) -> bool {
        self.info().error != 0
    }
    pub fn set_playback_gain(&self, gain: f32) {
        self.bridge.gain.store(gain.to_bits(), Ordering::Relaxed);
    }
    pub fn capture(&mut self) -> Option<Captured> {
        self.ends.capture()
    }
    pub fn listen(
        &mut self,
        receiver: Option<Box<Receiver>>,
    ) -> omamic_core::transport::Result<()> {
        self.collect();
        self.ends
            .installs
            .push(receiver)
            .map_err(|_| "playback handoff full")?;
        Ok(())
    }
    pub fn push_packet(&mut self, bytes: &[u8]) {
        if bytes.len() > MAX_DATAGRAM {
            return;
        }
        let mut packet = Packet {
            len: bytes.len(),
            arrival: self.bridge.origin.elapsed().as_secs_f64(),
            data: [0; MAX_DATAGRAM],
        };
        packet.data[..bytes.len()].copy_from_slice(bytes);
        if self.ends.packets.push(packet).is_err() {
            self.bridge.dropped_packets.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn collect(&mut self) {
        while self.ends.retired.pop().is_ok() {}
    }
    pub fn listening(&self) -> ListeningStats {
        ListeningStats {
            buffer_ms: self.bridge.buffer_us.load(Ordering::Relaxed) as f64 / 1000.0,
            late: self.bridge.late.load(Ordering::Relaxed),
            concealed: self.bridge.concealed.load(Ordering::Relaxed),
        }
    }
    pub fn callback_frames(&self) -> u64 {
        self.bridge.callback_frames.load(Ordering::Relaxed)
    }
    pub fn dropped_packets(&self) -> u64 {
        self.bridge.dropped_packets.load(Ordering::Relaxed)
    }
    /// Capture blocks dropped because the capture ring was full.
    pub fn capture_drops(&self) -> u64 {
        self.bridge.capture_drops.load(Ordering::Relaxed)
    }
    pub fn push_errors(&self) -> u64 {
        self.bridge.push_errors.load(Ordering::Relaxed)
    }
    pub fn render_errors(&self) -> u64 {
        self.bridge.render_errors.load(Ordering::Relaxed)
    }
    pub fn info(&self) -> AudioInfo {
        self.device.info()
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.silence();
    }
}

// SAFETY: Audio is moved between the engine and blocking setup threads only
// while its device and bridge remain owned by one task at a time.
unsafe impl Send for Audio {}
// SAFETY: the bridge's mutable fields are accessed by serialized callbacks or
// the single engine thread that owns this Audio.
unsafe impl Send for Bridge {}
// SAFETY: see above; bridge mutable state is accessed by serialized callbacks or the owning engine thread.
unsafe impl Sync for Bridge {}

/// The device calls these with the pointer it was opened with; the adapter
/// receives them as pointers because the engine and the adapter may be
/// different shared objects. Only the Android device wires them up.
#[cfg(target_os = "android")]
pub(crate) struct Callbacks {
    pub capture: unsafe extern "C" fn(*mut c_void, *const f32, i32),
    pub render: unsafe extern "C" fn(*mut c_void, *mut f32, i32),
    pub fault: unsafe extern "C" fn(*mut c_void),
}

#[cfg(target_os = "android")]
pub(crate) fn callbacks() -> Callbacks {
    Callbacks {
        capture: omamic_capture,
        render: omamic_render,
        fault: omamic_fault,
    }
}

// What a device calls on its realtime threads with the pointer it was opened
// with: no allocation, lock or log. Capture is 48 kHz mono and render 48 kHz
// interleaved stereo. Calls for one direction never overlap, and none runs
// once the device is dropped.
/// A device reports a fault from its own error thread; the engine handles it.
#[unsafe(no_mangle)]
unsafe extern "C" fn omamic_fault(_pointer: *mut c_void) {}

#[unsafe(no_mangle)]
unsafe extern "C" fn omamic_capture(pointer: *mut c_void, samples: *const f32, frames: i32) {
    // See omamic_fault: catch_unwind, zero allocation on the normal path.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the Bridge outlives the device, which joins its callbacks when dropped.
        let b = unsafe { &*pointer.cast::<Bridge>() };
        if !b.active.load(Ordering::Acquire) || b.silenced.load(Ordering::Acquire) || frames <= 0 {
            return;
        }
        // SAFETY: the device supplies frames readable mono samples for the duration of this callback.
        let input = unsafe { std::slice::from_raw_parts(samples, frames as usize) };
        // SAFETY: capture callbacks are serialized and are the only users of this field.
        let capture = unsafe { &mut *b.capture.get() };
        for chunk in input.chunks(BLOCK) {
            if capture.blocks.is_full() || capture.samples.push_entire_slice(chunk).is_err() {
                capture.gap = true;
                b.capture_drops.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let _ = capture.blocks.push(Block {
                len: chunk.len(),
                at: Instant::now(),
                gap: std::mem::take(&mut capture.gap),
            });
        }
    }));
}

#[unsafe(no_mangle)]
unsafe extern "C" fn omamic_render(pointer: *mut c_void, samples: *mut f32, frames: i32) {
    // See omamic_fault: catch_unwind, zero allocation on the normal path.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the Bridge outlives the device, which joins its callbacks when dropped.
        let b = unsafe { &*pointer.cast::<Bridge>() };
        if frames <= 0 {
            return;
        }
        // SAFETY: the device supplies space for frames writable stereo samples.
        let out = unsafe { std::slice::from_raw_parts_mut(samples, frames as usize * 2) };
        if !b.active.load(Ordering::Acquire) || b.silenced.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        // SAFETY: render callbacks are serialized and are the only users of this field.
        let r = unsafe { &mut *b.render.get() };
        while !r.installs.is_empty() {
            // Retiring the current receiver must never drop it on this thread:
            // if the retired ring is full, leave the install queued for the
            // engine thread to drain; this thread is the ring's only producer,
            // so the non-full check makes the push below infallible.
            if r.retired.is_full() {
                break;
            }
            let Ok(next) = r.installs.pop() else { break };
            if let Some(old) = std::mem::replace(&mut r.receiver, next) {
                let _ = r.retired.push(old);
            }
            r.offset = CHUNK;
        }
        let now = b.origin.elapsed().as_secs_f64();
        let gain = f32::from_bits(b.gain.load(Ordering::Relaxed));
        match &mut r.receiver {
            Some(receiver) => {
                receiver.set_render_quantum(frames as usize);
                while let Ok(packet) = r.packets.pop() {
                    if receiver
                        .push(&packet.data[..packet.len], packet.arrival)
                        .is_err()
                    {
                        // Counted only; logging here would break the realtime contract.
                        b.push_errors.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            None => while r.packets.pop().is_ok() {},
        }
        for frame in out.as_chunks_mut::<2>().0 {
            if r.offset == CHUNK {
                let rendered = match r.receiver.as_deref_mut() {
                    Some(receiver) => match receiver.render(now, &mut r.pcm) {
                        Ok(()) => true,
                        Err(_) => {
                            b.render_errors.fetch_add(1, Ordering::Relaxed);
                            false
                        }
                    },
                    None => false,
                };
                if rendered {
                    r.level.process::<2>(&mut r.pcm, gain);
                } else {
                    r.pcm.fill(0.0);
                }
                r.offset = 0;
            }
            frame.copy_from_slice(&r.pcm[r.offset * 2..r.offset * 2 + 2]);
            r.offset += 1;
        }
        if let Some(receiver) = &r.receiver {
            b.late.store(receiver.late_packets(), Ordering::Relaxed);
            b.concealed
                .store(receiver.concealed_frames(), Ordering::Relaxed);
            b.buffer_us
                .store((receiver.buffer_ms() * 1000.0) as u64, Ordering::Relaxed);
        }
        b.callback_frames.store(frames as u64, Ordering::Relaxed);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::media::codec::Encoder;
    use omamic_core::protocol::{Config, FRAME, Stream};
    use std::num::NonZeroU32;

    fn render(bridge: &mut Bridge, out: &mut [f32]) {
        // SAFETY: the live bridge has exclusive callback access; out holds stereo frames.
        unsafe {
            omamic_render(
                (bridge as *mut Bridge).cast(),
                out.as_mut_ptr(),
                out.len() as i32 / 2,
            )
        }
    }

    #[test]
    fn callback_decodes_handed_over_packets_and_returns_old_receivers() {
        let (mut bridge, mut ends) = Bridge::try_new(Arc::new(AtomicBool::new(false))).unwrap();
        bridge.active.store(true, Ordering::Release);
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        ends.installs
            .push(Some(Box::new(Receiver::try_new(config).unwrap())))
            .unwrap();
        let mut out = [0.0; 288 * 2];
        let mut packet = [0; MAX_DATAGRAM];
        let mut heard = false;
        for _ in 0..100u32 {
            // The encoder's own header already carries the sequence and
            // timestamp; overwriting it would desync the redundant tail.
            let size = encoder
                .encode(&[0.3; FRAME * 2], &mut packet, MAX_DATAGRAM)
                .unwrap();
            let mut item = Packet {
                len: size,
                arrival: bridge.origin.elapsed().as_secs_f64(),
                data: [0; MAX_DATAGRAM],
            };
            item.data[..size].copy_from_slice(&packet[..size]);
            ends.packets.push(item).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
            render(&mut bridge, &mut out[..192 * 2]);
            render(&mut bridge, &mut out[..288 * 2]);
            heard |= out.iter().any(|s| s.abs() > 0.05);
        }
        assert!(heard);
        ends.installs.push(None).unwrap();
        render(&mut bridge, &mut out);
        assert!(ends.retired.pop().is_ok());
        assert!(out.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_capture_overrun_drops_that_audio_and_playback_goes_on() {
        let (mut bridge, mut ends) = Bridge::try_new(Arc::new(AtomicBool::new(false))).unwrap();
        bridge.active.store(true, Ordering::Release);
        let pointer = (&mut *bridge as *mut Bridge).cast::<c_void>();
        let burst = [0.25f32; 96];
        // SAFETY: the live bridge has exclusive callback access; burst holds 96 samples.
        let capture = || unsafe { omamic_capture(pointer, burst.as_ptr(), burst.len() as i32) };
        // Half a second of microphone bursts while the engine reads nothing.
        for _ in 0..250 {
            capture();
        }
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        ends.installs
            .push(Some(Box::new(Receiver::try_new(config).unwrap())))
            .unwrap();
        let mut out = [0.0; 480 * 2];
        let mut packet = Packet {
            len: 0,
            arrival: 0.0,
            data: [0; MAX_DATAGRAM],
        };
        let mut heard = false;
        for _ in 0..30 {
            packet.len = encoder
                .encode(&[0.3; FRAME * 2], &mut packet.data, MAX_DATAGRAM)
                .unwrap();
            packet.arrival = bridge.origin.elapsed().as_secs_f64();
            ends.packets
                .push(Packet {
                    data: packet.data,
                    ..packet
                })
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
            render(&mut bridge, &mut out);
            heard |= out.iter().any(|s| s.abs() > 0.05);
        }
        assert!(heard, "a microphone overrun silenced playback");
        let mut kept = 0;
        while let Some(block) = ends.capture() {
            assert!(!block.gap);
            kept += block.len;
        }
        assert!(kept > 0);
        assert!(kept <= CAPTURE_SAMPLES);
        capture();
        let next = ends.capture().unwrap();
        assert!(next.gap && next.len == burst.len());
        capture();
        assert!(!ends.capture().unwrap().gap);
    }

    #[test]
    fn render_defers_install_when_retired_is_full() {
        let (mut bridge, mut ends) = Bridge::try_new(Arc::new(AtomicBool::new(false))).unwrap();
        bridge.active.store(true, Ordering::Release);
        let config = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        ends.installs
            .push(Some(Box::new(Receiver::try_new(config).unwrap())))
            .unwrap();
        let installs_is_empty = |bridge: &Bridge| {
            // SAFETY: no callback is running while the test inspects the bridge.
            unsafe { (*bridge.render.get()).installs.is_empty() }
        };
        let mut out = [0.0f32; 288 * 2];
        render(&mut bridge, &mut out);
        // Fill the retired ring right up (its capacity is an implementation detail).
        let mut filled = 0;
        {
            // SAFETY: the live bridge has exclusive callback access in this test.
            let r = unsafe { &mut *bridge.render.get() };
            while r
                .retired
                .push(Box::new(Receiver::try_new(config).unwrap()))
                .is_ok()
            {
                filled += 1;
            }
            assert!(r.retired.is_full());
            assert!(r.receiver.is_some());
        }
        assert!(filled > 0);
        ends.installs
            .push(Some(Box::new(Receiver::try_new(config).unwrap())))
            .unwrap();
        render(&mut bridge, &mut out);
        // The pending install stays queued and the current receiver is not
        // dropped on the render path: the ring still holds exactly the fillers.
        assert!(!installs_is_empty(&bridge));
        let mut drained = 0;
        while ends.retired.pop().is_ok() {
            drained += 1;
        }
        assert_eq!(drained, filled);
        // Drained, the next callback installs the queued receiver and
        // retires the previous one to the (engine-side) consumer.
        render(&mut bridge, &mut out);
        assert!(installs_is_empty(&bridge));
        assert!(ends.retired.pop().is_ok());
    }

    #[test]
    fn silenced_flag_drops_capture_and_zeroes_render_like_inactive() {
        let silenced = Arc::new(AtomicBool::new(false));
        let (mut bridge, mut ends) = Bridge::try_new(silenced.clone()).unwrap();
        bridge.active.store(true, Ordering::Release);
        let pointer = (&mut *bridge as *mut Bridge).cast::<c_void>();
        let burst = [0.25f32; 96];
        // SAFETY: the live bridge has exclusive callback access; burst holds 96 samples.
        let capture = || unsafe { omamic_capture(pointer, burst.as_ptr(), burst.len() as i32) };
        capture();
        assert!(ends.capture().is_some());
        silenced.store(true, Ordering::Release);
        capture();
        assert!(
            ends.capture().is_none(),
            "silenced capture must drop without touching rings"
        );
        let mut out = [1.0f32; 64 * 2];
        render(&mut bridge, &mut out);
        assert!(
            out.iter().all(|sample| *sample == 0.0),
            "silenced render must output silence"
        );
    }

    #[test]
    fn boost_limits_peaks_without_flat_clipping() {
        let mut level = GainLimiter::new(1.0);
        let mut frames = [0.0; FRAME * 2];
        for _ in 0..4 {
            for frame in frames.as_chunks_mut::<2>().0 {
                *frame = [0.8, -0.4];
            }
            level.process::<2>(&mut frames, 2.0);
        }
        assert!(frames.iter().all(|sample| sample.abs() <= 0.951));
        assert!(frames[0] > 0.9 && frames[1] < -0.4);
        let mut invalid = [f32::NAN; 4];
        level.process::<2>(&mut invalid, 2.0);
        assert_eq!(invalid, [0.0; 4]);
    }
}
