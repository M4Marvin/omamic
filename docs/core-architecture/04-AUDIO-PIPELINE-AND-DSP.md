# 04 — Audio Pipeline and DSP

Scope: the files listed in the assignment, read exhaustively. Backend
internals owned by subagent 5 (`pipewire/*`, `pulse/*`, `wasapi/*`) are cited
only at the entry points that feed this pipeline. `crates/desktop/src/stream.rs`
(owned by subagent 3) is cited only for the audio queue endpoints and the
voice-worker call sites. The phone engine (`crates/phone/src/engine.rs`) and
the Oboe adapter (`crates/phone/src/android/oboe_adapter.cpp`, owned by
subagent 6) are cited only where the pipeline crosses into them. Code is the
sole source of truth; contradictions between comments and code are logged as
issues in the final section.

## 1. Global audio constants

| Constant | Value | Meaning |
|---|---|---|
| `crates/core/src/pcm.rs:3::RATE` | `48_000` | Samples per second everywhere in Rust code. |
| `crates/core/src/protocol.rs:13::FRAME` | `480` samples = 10.0 ms at 48 kHz | The one Opus/DSP frame duration. `48000 / 480 = 100` frames/s. |
| `crates/core/src/media/receiver.rs:10::CHUNK` | `FRAME / 4 = 120` samples = 2.5 ms | Fixed output quantum of `Receiver::render`. Compile-time assert at `crates/core/src/media/receiver.rs:11` that `FRAME` is a multiple of `CHUNK`. |
| `crates/core/src/pcm.rs:4::CAPACITY` | `4096` mono samples = 85.333 ms | Virtual-microphone PCM ring capacity. |
| `crates/core/src/protocol.rs:10::HEADER` | `20` bytes | Media datagram header. |
| `crates/core/src/protocol.rs:11::MAX_DATAGRAM` | `1100` bytes | Maximum media datagram, including the 20-byte header. |
| `crates/desktop/src/audio/mod.rs:58::CAPACITY` | `2048` stereo frames = 42.667 ms | Per-capture-route ring between a desktop backend and the network loop. |
| `crates/phone/src/audio.rs:13::BLOCK` | `2048` mono samples max per capture block | One `Captured` unit from the phone capture callback. |
| `crates/phone/src/audio.rs:17::CAPTURE_MS` | `200` | Used both as a millisecond budget (line 17) and as the block-ring slot count at `crates/phone/src/audio.rs:129::Bridge::try_new` (`RingBuffer::new(CAPTURE_MS)` = 200 block slots). |
| `crates/phone/src/audio.rs:18::CAPTURE_SAMPLES` | `200 * 48000 / 1000 = 9600` mono samples = 200 ms | Phone capture sample ring. |
| `crates/phone/src/audio.rs:14::PACKETS` | `32` packets | Phone render-side packet ring; 32 × 10 ms = 320 ms of Opus frames maximum. |
| `crates/desktop/src/audio/voice/worker.rs:512::VOICE_RING` | `8` | Job and reply ring slots between the decode task and the background voice thread. |
| `crates/core/src/media/receiver.rs:15::SLOTS` | `16` slots = 160 ms of frames | Jitter-buffer slot count. |

Sample format: everywhere in this pipeline the in-memory sample is `f32`
linear PCM, and every byte-level crossing uses little-endian IEEE-754 f32.
Evidence: `crates/core/src/pcm.rs:6::PcmProducer` wraps `Producer<f32>`;
`crates/core/src/pcm.rs:45` writes `sample.to_le_bytes()` per 4-byte frame;
`crates/desktop/src/audio/mod.rs:87::stereo` reads `f32::from_le_bytes` pairs;
`crates/desktop/src/audio/mod.rs:85` documents the format as interleaved
32-bit little-endian float stereo. RNNoise internally rescales to the f32
representation of a signed 16-bit amplitude (multiply/divide by `32768.0`,
Section 7.3). No `i16` sample path exists in the assigned Rust files except
the offline audit fixture decode at `crates/desktop/src/audio/voice/audit.rs:13`
and the WAV writing at `crates/desktop/src/audio/voice/audit.rs:28`.

Channel counts: mic direction is mono (1 channel), listen-back direction is
stereo (2 channels). `crates/core/src/protocol.rs:53::Stream::channels`
returns `Mic => 1`, `Playback => 2`, and `crates/core/src/media/codec.rs:13::channels`
maps those to `Channels::Mono` / `Channels::Stereo` for Opus.

## 2. End-to-end dataflow

### 2.1 Direction 1 — phone microphone → PC virtual microphone

1. **Phone hardware capture (Oboe callback thread).** The Android adapter
   opens a float, mono, 48 kHz input stream and delivers `f32` samples to
   `crates/phone/src/audio.rs:333::omamic_capture`. If the native device rate
   is not 48 kHz, the adapter reopens the stream requesting 48 kHz with
   `SampleRateConversionQuality::Medium` (`crates/phone/src/android/oboe_adapter.cpp:142`,
   `crates/phone/src/android/oboe_adapter.cpp:145`). That resampling happens
   inside Oboe, before any Rust code runs. No resampling exists in the Rust
   phone capture path.
2. **Phone capture callback → sample/block rings (realtime thread).**
   `crates/phone/src/audio.rs:343` splits each callback buffer into chunks of
   at most `BLOCK = 2048` samples (`crates/phone/src/audio.rs:13`). Each chunk
   is pushed sample-by-sample into the 9600-sample ring
   (`crates/phone/src/audio.rs:36::Capture::samples`, created at
   `crates/phone/src/audio.rs:128`) and one `Block { len, at, gap }` descriptor
   (`crates/phone/src/audio.rs:35`) is pushed into the 200-slot block ring
   (`crates/phone/src/audio.rs:37`, created at `crates/phone/src/audio.rs:129`).
   If either ring rejects the chunk (block ring full, or
   `push_entire_slice` error), the chunk's samples are dropped, `capture.gap`
   is set to `true`, and the flag is consumed by the next successfully pushed
   block via `std::mem::take` (`crates/phone/src/audio.rs:344`,
   `crates/phone/src/audio.rs:351`). The callback ends with `wake.signal()`
   (`crates/phone/src/audio.rs:354`). The callback performs no allocation, no
   lock acquisition and no logging; the only syscalls are the clock read per
   block (`crates/phone/src/audio.rs:350`, `Instant::now()`) and the wake
   signal. The struct comment at `crates/phone/src/audio.rs:75` states this
   contract, and the callback body at `crates/phone/src/audio.rs:332` is
   consistent with it. The render callback's retired-receiver handling is
   the exception; see Issues, HIGH #4.
3. **Phone engine task drains capture blocks (tokio task).**
   `crates/phone/src/engine.rs:584` calls `Audio::capture()`
   (`crates/phone/src/audio.rs:238`), which pops one block descriptor and then
   that block's samples (`crates/phone/src/audio.rs:111::Ends::capture`). The
   engine loop runs at most 32 iterations per wake
   (`crates/phone/src/engine.rs:578`). Blocks older than 40 ms are discarded
   and the partial Opus frame and pending packet are cleared
   (`crates/phone/src/engine.rs:593`). A block with `gap == true` resets the partial frame
   length to 0 (`crates/phone/src/engine.rs:586`).
4. **Per-sample sanitize and frame assembly (phone engine task).** Each sample
   passes `crates/phone/src/engine.rs:606` (`sanitize(s)`), defined at
   `crates/phone/src/engine.rs:668::sanitize`: finite samples are clamped to
   `[-1.0, 1.0]`, non-finite samples become `0.0`. Samples accumulate into a
   `[f32; FRAME]` mono buffer (`crates/phone/src/engine.rs:603` loop,
   `crates/phone/src/engine.rs:606` store).
5. **Phone microphone gain/limiter (phone engine task).** Each completed
   480-sample frame passes `GainLimiter::process::<1>` with target gain `1.0`
   (`crates/phone/src/engine.rs:615`, implementation
   `crates/phone/src/audio.rs:54::GainLimiter::process`). Exact behaviour is
   specified in Section 8.1. Because the target is always `1.0` and the
   limiter is constructed with gain `1.0`
   (`crates/phone/src/audio.rs:51::GainLimiter::new`, reset at
   `crates/phone/src/engine.rs:1050`), this stage performs peak limiting only;
   it applies no makeup gain on the microphone path.
6. **Opus encode, mono (phone engine task).**
   `crates/phone/src/engine.rs:620` calls `Encoder::encode` with the packet
   limit `connection.max_datagram_size().unwrap_or(0)`. Encoder configuration
   is specified in Section 4. The encoder is created by
   `Encoder::try_new(config)` (`crates/phone/src/engine.rs:1025`) and its
   congestion state is updated by `Encoder::adapt(sent)`
   (`crates/core/src/media/codec.rs:82::Encoder::adapt`) after each flush.
7. **Network.** The datagram travels over QUIC (`MediaSender`, owned by
   subagent 3) to the desktop.
8. **Desktop datagram intake (streaming loop task).**
   `crates/desktop/src/stream.rs:789::Streaming::datagram` calls
   `receiver.push(datagram, origin.elapsed())` where `origin` is the
   streaming-loop start instant (`crates/desktop/src/stream.rs:794`). The
   arrival timestamp is therefore taken when the loop processes the wakeup,
   not when the NIC received the packet. If `push` changed the receiver
   generation (a `clear()` happened inside `push`), the loop clears the mic
   block, sets the virtual-mic reset flag, and resets the voice worker
   (`crates/desktop/src/stream.rs:795`).
9. **Demand-driven decode (streaming loop task).** The virtual microphone
   backend pushes `Demand { frames, at, reset }` records into an 8-slot ring
   (created at `crates/desktop/src/audio/pipewire/mod.rs:100`, Linux/PipeWire;
   equivalent rings at `crates/desktop/src/audio/pulse/mod.rs:440` and
   `crates/desktop/src/audio/wasapi/mod.rs:513` by the same pattern). The
   streaming loop pops demands in `crates/desktop/src/stream.rs:819::Streaming::fill_demand`.
   A demand older than 40 ms, or with `reset == true`, triggers
   `receiver.clear()`, mic-block clear and voice reset; a stale demand is then
   skipped entirely without rendering (`crates/desktop/src/stream.rs:824`).
   Otherwise `fill_mic` runs under a 40 ms timeout
   (`crates/desktop/src/stream.rs:837`).
10. **Jitter buffer + ASRC render (streaming loop task).**
    `crates/desktop/src/stream.rs:939::fill_mic` calls
    `receiver.set_render_quantum(frames.max(lookahead))`
    (`crates/desktop/src/stream.rs:958`), where `lookahead` is `FRAME` (480)
    when the voice engine is the background worker and `CHUNK` (120)
    otherwise (`crates/desktop/src/stream.rs:950`). It then renders whole
    10 ms frames into a `[f32; FRAME]` staging block in `CHUNK`-sized pieces
    (`crates/desktop/src/stream.rs:963`), runs the voice DSP over the whole
    frame if a worker exists (`crates/desktop/src/stream.rs:971`), and pushes
    at most `min(remaining, buffered, producer.free_samples())` samples into
    the PCM ring (`crates/desktop/src/stream.rs:976`). The un-pushed remainder
    of the frame stays in `MicBlock { samples, offset, len }`
    (`crates/desktop/src/stream.rs:916`) for the next demand; it is not
    re-decoded and not re-processed.
11. **Voice DSP (Section 7).** Inline engines (None/RNNoise) run on the
    streaming loop task itself via
    `crates/desktop/src/audio/voice/worker.rs:835::Worker::process_inline`.
    Background engines (DeepFilterNet, and any algorithm absent from the
    registry) run on a dedicated thread named `omamic-voice`
    (`crates/desktop/src/audio/voice/worker.rs:659`) and the streaming task
    awaits the reply with a 20 ms deadline
    (`crates/desktop/src/audio/voice/worker.rs:894`).
12. **Virtual microphone PCM ring → backend render callback.**
    `fill_mic` pushes into `PcmProducer` (4096-sample ring,
    `crates/core/src/pcm.rs:4`). The backend render callback calls
    `crates/desktop/src/audio/mic.rs:29::render`, which delegates to
    `crates/core/src/pcm.rs:31::PcmConsumer::render`. That function writes
    little-endian f32 bytes, pads any shortfall with zero bytes, and returns
    the number of ring samples consumed (`crates/core/src/pcm.rs:37`). If
    `format_ready` is false, `mic::render` fills the requested span with zero
    bytes itself and consumes nothing (`crates/desktop/src/audio/mic.rs:45`).
    If the reset flag is set, the consumer ring is cleared first
    (`crates/desktop/src/audio/mic.rs:35`). The PCM multiplication/mute point
    is inside `fill_mic`: when the UI reports muted, the slice is zero-filled
    before pushing (`crates/desktop/src/stream.rs:983`); otherwise the peak
    absolute value is reported as the mic level (`crates/desktop/src/stream.rs:987`).
13. **Backend format.** All three backends are asked for mono, 48 kHz,
    float32-LE: PipeWire builds the format pod with `AudioFormat::F32LE`,
    rate `pcm::RATE`, channel count from the accepted positions
    (`crates/desktop/src/audio/pipewire/mod.rs:380`,
    `crates/desktop/src/audio/pipewire/mod.rs:381`,
    `crates/desktop/src/audio/pipewire/mod.rs:382`) and accepts the stream
    only if the negotiated format matches exactly
    (`crates/desktop/src/audio/pipewire/mod.rs:406`,
    `crates/desktop/src/audio/pipewire/mod.rs:407`,
    `crates/desktop/src/audio/pipewire/mod.rs:408`); Pulse requests
    `format=float32le rate=48000 channels=1`
    (`crates/desktop/src/audio/pulse/mod.rs:225`,
    `crates/desktop/src/audio/pulse/mod.rs:227`) and a matching sink/source
    spec (`crates/desktop/src/audio/pulse/mod.rs:267`,
    `crates/desktop/src/audio/pulse/mod.rs:268`,
    `crates/desktop/src/audio/pulse/mod.rs:269`); WASAPI requests 32-bit float
    at `pcm::RATE` (`crates/desktop/src/audio/wasapi/mod.rs:292`). No
    resampling is performed by any Rust code on this hop; any server-side rate
    conversion inside PipeWire/Pulse/WASAPI is owned by subagent 5 and is
    [UNVERIFIED / AMBIGUOUS] from the assigned files.

Resampling hops in direction 1, complete list: (i) Oboe native-rate
conversion to 48 kHz at the phone, inside Oboe (`crates/phone/src/android/oboe_adapter.cpp:145`);
(ii) the rubato ASRC inside `Receiver::render` on the desktop, which corrects
clock drift and jitter-buffer depth rather than converting between nominal
rates (`crates/core/src/media/receiver.rs:94`, `crates/core/src/media/receiver.rs:374`).
There is no 48 kHz → 16 kHz conversion anywhere in direction 1 in the
assigned Rust files.

### 2.2 Direction 2 — PC audio → phone listen-back

1. **Desktop backend capture (backend audio thread, subagent 5).** Each
   backend converts the chosen PC output to interleaved stereo f32 LE and
   iterates `[f32; 2]` frames through `crate::audio::stereo`
   (`crates/desktop/src/audio/mod.rs:87::stereo`), which drops a trailing
   partial frame smaller than 8 bytes (`crates/desktop/src/audio/mod.rs:88`).
   Each frame is wrapped by `Captured::new`, which replaces any non-finite
   sample with `0.0` but does not clamp finite overshoot
   (`crates/desktop/src/audio/mod.rs:72::Captured::new`,
   `crates/desktop/src/audio/mod.rs:78`). Frames are pushed into a
   `CAPACITY = 2048`-frame ring (`crates/desktop/src/audio/mod.rs:58`):
   PipeWire `crates/desktop/src/audio/pipewire/capture.rs:289` pushes at
   `crates/desktop/src/audio/pipewire/capture.rs:392`; Pulse
   `crates/desktop/src/audio/pulse/capture.rs:127` pushes at
   `crates/desktop/src/audio/pulse/capture.rs:145`; WASAPI
   `crates/desktop/src/audio/wasapi/mod.rs:512` pushes at
   `crates/desktop/src/audio/wasapi/capture.rs:150`. PipeWire additionally
   excludes omamic's own nodes from capture targets because they carry the
   phone's audio (`crates/desktop/src/audio/pipewire/capture.rs:24::ours`).
2. **Streaming loop drains capture (streaming loop task).**
   `crates/desktop/src/stream.rs:854::Streaming::send_capture` pops at most
   `crate::audio::CAPACITY` (2048) frames per wake
   (`crates/desktop/src/stream.rs:862`). If a frame's shared `gap` flag is
   set (the backend ring overflowed, per
   `crates/desktop/src/audio/mod.rs:65::Captured::gap`), the partial Opus
   frame under assembly is discarded (`crates/desktop/src/stream.rs:866`).
   If the first popped frame is older than 40 ms, the whole ring is drained
   and the partial frame discarded, because splicing stale audio into a new
   frame would corrupt the waveform (`crates/desktop/src/stream.rs:869`).
3. **Frame assembly and Opus encode, stereo (streaming loop task).** Frames
   accumulate into `captured: [f32; FRAME * 2]` (960 interleaved samples =
   480 stereo frames = 10 ms) (`crates/desktop/src/stream.rs:139`,
   `crates/desktop/src/stream.rs:877`). No DSP, no gain, no limiter and no
   clamp are applied to this audio in Rust: finite samples outside
   `[-1.0, 1.0]` reach the encoder unchanged (the only sanitisation is
   `Captured::new`'s non-finite replacement at
   `crates/desktop/src/audio/mod.rs:78`). Encoding is
   `crates/desktop/src/stream.rs:885` with limit
   `c.max_datagram_size().unwrap_or(0)` (`crates/desktop/src/stream.rs:884`),
   followed by `encoder.adapt(sent)` (`crates/desktop/src/stream.rs:887`).
   The encoder is constructed off the runtime thread by
   `crates/desktop/src/stream.rs:125::prepare_encoder` because Opus allocates
   native state.
4. **Network.** QUIC datagrams to the phone (subagent 3).
5. **Phone engine intake (phone engine task).**
   `crates/phone/src/engine.rs:554` calls `Audio::push_packet(&packet)`
   (`crates/phone/src/audio.rs:252`). `push_packet` stamps the packet with
   `bridge.origin.elapsed()` at engine-task processing time
   (`crates/phone/src/audio.rs:258`), copies it into an 1100-byte stack array
   (`crates/phone/src/audio.rs:259`), and pushes it into the 32-slot packet
   ring. If the ring is full the packet is dropped (newest-drop policy) and
   `dropped_packets` is incremented (`crates/phone/src/audio.rs:262`).
   Packets longer than `MAX_DATAGRAM` are discarded before copying
   (`crates/phone/src/audio.rs:253`).
6. **Phone render callback (realtime thread).**
   `crates/phone/src/audio.rs:358::omamic_render` first drains the install
   ring (capacity 4, created at `crates/phone/src/audio.rs:131`): each
   `Option<Box<Receiver>>` replaces the installed receiver, the old receiver
   is pushed to the retired ring (capacity 4,
   `crates/phone/src/audio.rs:132`), and the chunk offset resets to `CHUNK`
   (`crates/phone/src/audio.rs:373`). It then calls
   `receiver.set_render_quantum(frames)` with the device's callback frame
   count (`crates/phone/src/audio.rs:384`) and pushes every queued packet
   into the receiver with its stored arrival stamp, discarding push errors
   (`crates/phone/src/audio.rs:385`). If no receiver is installed, all queued
   packets are drained and discarded (`crates/phone/src/audio.rs:389`).
   Output is produced in `CHUNK = 120`-frame units staged in
   `pcm: [f32; CHUNK * 2]` (`crates/phone/src/audio.rs:83`): at the start of
   each staging unit, `receiver.render(now, &mut r.pcm)` is called; on error
   the staging buffer is zeroed (`crates/phone/src/audio.rs:392`,
   `crates/phone/src/audio.rs:400`). Successful chunks pass through the
   playback `GainLimiter` (`crates/phone/src/audio.rs:398`) before being
   copied stereo-frame by stereo-frame into the device buffer
   (`crates/phone/src/audio.rs:391`, `crates/phone/src/audio.rs:404`).
   Receiver telemetry (`late_packets`, `concealed_frames`, `buffer_ms`) is
   copied to atomics at the end of every callback
   (`crates/phone/src/audio.rs:407`). If the render callback's `active` flag
   is false, the output is zero-filled (`crates/phone/src/audio.rs:366`).
7. **Phone output device (Oboe).** The adapter opens a float, stereo, 48 kHz
   output stream (`crates/phone/src/android/oboe_adapter.cpp:115` channel
   count 2 for output) and requests 48 kHz with Medium conversion quality if
   the native rate differs (`crates/phone/src/android/oboe_adapter.cpp:145`).
   Buffer size is set to twice the frames-per-burst
   (`crates/phone/src/android/oboe_adapter.cpp:155` range). The callback
   writes `frames * 2` interleaved f32 samples
   (`crates/phone/src/audio.rs:365`).

Resampling hops in direction 2, complete list: (i) any server-side conversion
inside the desktop backend to reach the requested 48 kHz float stereo
[subagent 5; UNVERIFIED from assigned files]; (ii) the rubato ASRC inside
`Receiver` on the phone (`crates/core/src/media/receiver.rs:94`); (iii) Oboe
native-rate conversion from 48 kHz to the physical output rate if different,
inside Oboe (`crates/phone/src/android/oboe_adapter.cpp:142`). There is no
Rust-side sample-rate converter between backend capture and the encoder: the
encoder rejects any input whose length is not exactly
`FRAME * channels` (`crates/core/src/media/codec.rs:121`).

### 2.3 Thread and channel inventory for the audio paths

| Channel / ring | Capacity | Producer → consumer | Construction cite |
|---|---|---|---|
| Phone capture samples | 9600 mono f32 = 200 ms | Oboe capture callback → phone engine task | `crates/phone/src/audio.rs:128::Bridge::try_new` |
| Phone capture blocks | 200 block descriptors | Oboe capture callback → phone engine task | `crates/phone/src/audio.rs:129::Bridge::try_new` |
| Phone packets | 32 packets × ≤1100 B | Phone engine task → Oboe render callback | `crates/phone/src/audio.rs:130::Bridge::try_new` |
| Phone receiver installs | 4 × `Option<Box<Receiver>>` | Phone engine task → Oboe render callback | `crates/phone/src/audio.rs:131::Bridge::try_new` |
| Phone retired receivers | 4 × `Box<Receiver>` | Oboe render callback → phone engine task | `crates/phone/src/audio.rs:132::Bridge::try_new` |
| Desktop mic PCM | 4096 mono f32 = 85.33 ms | Streaming loop (`fill_mic`) → backend render callback | `crates/core/src/pcm.rs:10::channel` |
| Desktop capture route | 2048 stereo frames = 42.67 ms | Backend capture callback → streaming loop | `crates/desktop/src/audio/mod.rs:58::CAPACITY` |
| Desktop demand | 8 records | Backend render callback → streaming loop | `crates/desktop/src/audio/pipewire/mod.rs:100` |
| Voice jobs (background) | 8 × `Job` (480 f32 + settings) | Streaming loop → `omamic-voice` thread | `crates/desktop/src/audio/voice/worker.rs:650::Worker::warm_background` |
| Voice replies (background) | 8 × `Reply` (480 f32 + `Level`) | `omamic-voice` thread → streaming loop | `crates/desktop/src/audio/voice/worker.rs:651::Worker::warm_background` |
| Jitter slots | 16 × ≤1080 B payload | `Receiver::push` caller → `Receiver::render` caller (same task/thread in both directions) | `crates/core/src/media/receiver.rs:50::Receiver` |

Wakeups use the `Wake`/`WakeListener` pair (`crates/core/src/wake.rs`, owned
elsewhere): the streaming loop waits on `ports.wake`
(`crates/desktop/src/stream.rs:239`), the phone engine waits on
`audio.wake` (`crates/phone/src/audio.rs:199`), and the background voice
thread waits on its own `Wake` inside a dedicated current-thread tokio
runtime (`crates/desktop/src/audio/voice/worker.rs:671`,
`crates/desktop/src/audio/voice/worker.rs:681`,
`crates/desktop/src/audio/voice/worker.rs:711`).

## 3. Exact audio parameters at each stage

| Stage | Rate | Channels | Format | Frame / quantum |
|---|---|---|---|---|
| Phone capture callback input | 48000 Hz (enforced at open, Oboe-converted otherwise) | 1 | f32 | Device-chosen burst, chunked at ≤2048 (`crates/phone/src/audio.rs:343`) |
| Phone engine Opus input | 48000 Hz | 1 | f32, clamped to [-1,1], non-finite → 0 (`crates/phone/src/engine.rs:668`) | 480 samples = 10 ms |
| Desktop virtual-mic PCM ring | 48000 Hz | 1 | f32 LE in bytes | Ring reads of arbitrary byte length, zero-padded (`crates/core/src/pcm.rs:31`) |
| Desktop backend capture input | 48000 Hz requested | 2 | f32 LE stereo frames | Backend-chosen bursts; PipeWire node latency `512/48000` = 10.67 ms (`crates/desktop/src/audio/pipewire/capture.rs:324`) |
| Desktop Opus input (playback) | 48000 Hz | 2 | f32 interleaved, non-finite → 0 only | 960 samples = 480 frames = 10 ms exact, else encode error (`crates/core/src/media/codec.rs:121`) |
| Opus wire format | 48000 Hz | 1 mic / 2 playback | Opus CELT-only payloads, ≤1100 B datagrams | 10 ms per packet, plus optional redundant tail (Section 4.3) |
| Receiver decode output | 48000 Hz | per stream | f32 | 480 samples per frame (`crates/core/src/media/codec.rs:180` requires `FRAME * channels`) |
| Receiver ASRC output | 48000 Hz nominal | per stream | f32 | Exactly 120 frames per `render` call = 2.5 ms (`crates/core/src/media/receiver.rs:348`) |
| Voice DSP frame | 48000 Hz (asserted) | 1 | f32 mono | 480 samples = 10 ms (`crates/desktop/src/audio/voice/worker.rs:17` asserts `RATE == 48_000`) |
| Phone render device output | 48000 Hz (enforced at open) | 2 | f32 interleaved | Device-chosen frames, staged in 120-frame chunks (`crates/phone/src/audio.rs:392`) |

Every conversion site, complete list:

1. **Oboe hardware-rate conversion**, both phone directions, inside Oboe,
   quality `Medium` (`crates/phone/src/android/oboe_adapter.cpp:145`).
   [Subagent 6 owns the adapter; cited here only as the pipeline boundary.]
2. **Receiver ASRC (rubato)**, both directions, parameters in Section 6.4.
3. **RNNoise amplitude rescale** `×32768.0` before `DenoiseState::process_frame`
   and `÷32768.0` after (`crates/desktop/src/audio/voice/suppression.rs:150`,
   `crates/desktop/src/audio/voice/suppression.rs:153`; identical in the
   inline processor at `crates/desktop/src/audio/voice/suppression.rs:229`
   and `crates/desktop/src/audio/voice/suppression.rs:232`). This is a gain
   rescale to the representation nnnoiseless expects (signed 16-bit amplitude
   as floats, comment at `crates/desktop/src/audio/voice/suppression.rs:149`),
   not a sample-rate conversion.
4. **RNNoise VAD scratch rescale** `×32768.0` on a copy of the post-high-pass,
   pre-denoise input (`crates/desktop/src/audio/voice/worker.rs:345`).
5. **DPDFNet 48 kHz ↔ 16 kHz FIR resamplers**, parked code path only
   (Section 7.5).
6. **Byte serialisation** f32 ↔ little-endian bytes at the PCM ring
   (`crates/core/src/pcm.rs:45`) and at desktop capture parsing
   (`crates/desktop/src/audio/mod.rs:93`). Backend-internal conversions to
   reach the requested 48 kHz float format are subagent 5's scope.

Non-finite handling sites, complete list: phone engine `sanitize`
(`crates/phone/src/engine.rs:668`); phone `GainLimiter` per-sample
replacement (`crates/phone/src/audio.rs:59`); desktop `Captured::new`
(`crates/desktop/src/audio/mod.rs:78`); `Effects::process_with` input
rejection (`crates/desktop/src/audio/voice/worker.rs:308`) and output
rejection (`crates/desktop/src/audio/voice/worker.rs:358`);
`Worker::process` input rejection with whole-frame silence
(`crates/desktop/src/audio/voice/worker.rs:776`); `Receiver::push` arrival
validation (`crates/core/src/media/receiver.rs:150`); `Receiver::render`
non-finite `now` handling (`crates/core/src/media/receiver.rs:351`). The
Opus encoder entry point itself performs no finite check
(`crates/core/src/media/codec.rs:113::Encoder::encode`); both callers
pre-sanitise at the sites above.

## 4. Opus configuration (verbatim)

### 4.1 Encoder

The encoder is `crates/core/src/media/codec.rs:42::Encoder`, holding
`encoder: opusic_c::Encoder`, `config: Config`, `sequence: u32`,
`timestamp: u64`, `bitrate: i32`, `adapted_at: Instant` and
`previous: Option<(usize, [u8; MAX_TAIL])>` (`crates/core/src/media/codec.rs:42`).
Construction is `crates/core/src/media/codec.rs:53::Encoder::try_new`:

- Sample rate: `SampleRate::Hz48000` (`crates/core/src/media/codec.rs:59`).
- Application: `Application::LowDelay` (`crates/core/src/media/codec.rs:60`).
  This is neither VoIP nor Audio. The adjacent comment says CELT-only
  operation at these bitrates and that the other applications add 4 ms of
  encoder lookahead (`crates/core/src/media/codec.rs:54`); that comment is a
  claim about libopus behaviour, not code in this repository
  [UNVERIFIED / AMBIGUOUS from assigned files, but the `LowDelay` selection
  itself is code].
- Initial bitrate: `config.stream.max_bitrate()` (`crates/core/src/media/codec.rs:56`),
  applied with `Bitrate::Value(bitrate as u32)` (`crates/core/src/media/codec.rs:64`).
  Values: Mic `80_000` bit/s, Playback `192_000` bit/s
  (`crates/core/src/protocol.rs:60::Stream::max_bitrate`). At 10 ms frames
  those ceilings correspond to 100 bytes/frame (mic) and 240 bytes/frame
  (playback) before headers and redundancy.
- VBR: `set_vbr(true)` (`crates/core/src/media/codec.rs:66`).
- VBR constraint: `set_vbr_constraint(true)` (`crates/core/src/media/codec.rs:67`).
- DTX: `set_dtx(false)` (`crates/core/src/media/codec.rs:68`). Discontinuous
  transmission is explicitly off: silence frames are encoded and sent.
- Complexity: `set_complexity(7)` (`crates/core/src/media/codec.rs:69`).
- Frame size: exactly `FRAME = 480` samples per channel per call; any other
  input length is an error (`crates/core/src/media/codec.rs:121`).
- Packet size limit: `min(packet.len(), path_limit, MAX_DATAGRAM)`
  (`crates/core/src/media/codec.rs:119`); a limit below
  `HEADER + bitrate/800` is an error (`crates/core/src/media/codec.rs:120`).
  `bitrate/800` is the bytes-per-frame at the current bitrate
  (bit/s × 0.010 s ÷ 8). At the mic ceiling this floor is `20 + 100 = 120`
  bytes; at the playback ceiling `20 + 240 = 260` bytes; at the floors
  (Section 4.2) `20 + 50 = 70` bytes (mic) and `20 + 120 = 140` bytes
  (playback).

No other encoder setters are called anywhere in `codec.rs`: there is no call
to any FEC setter, any packet-loss-percentage setter, any DRED setter, any
bandwidth setter or any signal-type setter in
`crates/core/src/media/codec.rs:57` through `crates/core/src/media/codec.rs:69`
(the complete configuration block). Consequently:

- **In-band FEC: never enabled by this code.** Loss protection is provided
  instead by the application-level redundant tail (Section 4.3).
- **Packet-loss % setting: never set.** No `set_packet_loss` equivalent call
  exists in the file.
- **DRED: [UNVERIFIED / AMBIGUOUS].** The workspace enables the `dred`
  feature of the `opusic-c` crate (`Cargo.toml:28`:
  `opusic-c = { version = "=1.6.1", features = ["dred"] }`, pinning libopus
  1.6.1), but no omamic code in `codec.rs` calls any DRED enable/disable or
  bitrate-allocation API. Whether DRED features are produced/consumed at
  encoder complexity 7 (`crates/core/src/media/codec.rs:69`) and decoder
  complexity 5 (`crates/core/src/media/codec.rs:172`) under libopus 1.6.1
  defaults cannot be determined from the assigned files; it depends on
  `opusic-c`/libopus internals. The version is exactly pinned
  (`=1.6.1`), which bounds but does not remove this ambiguity.

### 4.2 Congestion bitrate adaptation

`crates/core/src/media/codec.rs:82::Encoder::adapt` is called once per packet
with the transport's sent/dropped result (desktop:
`crates/desktop/src/stream.rs:887`; phone:
`crates/phone/src/engine.rs:620` range, `adapt` after flush). The law is:

- If the packet was dropped and at least 1 second elapsed since the last
  adaptation: `reduce_bitrate` (`crates/core/src/media/codec.rs:84`).
- Else if the packet was sent and at least 10 seconds elapsed: 
  `recover_bitrate` (`crates/core/src/media/codec.rs:86`).
- `adapted_at` is reset only when a change actually happens
  (`crates/core/src/media/codec.rs:91`). It is initialised to `Instant::now()`
  at construction (`crates/core/src/media/codec.rs:76`), so drops in the
  first second after construction are ignored.
- Reduce: `bitrate = max(bitrate * 4 / 5, min_bitrate)`
  (`crates/core/src/media/codec.rs:95`) — a 20% cut, at most once per second,
  floored at half the ceiling: Mic floor `40_000` bit/s, Playback floor
  `96_000` bit/s (`crates/core/src/protocol.rs:67::Stream::min_bitrate` =
  `max_bitrate() / 2`).
- Recover: `bitrate = min(bitrate * 5 / 4, max_bitrate)`
  (`crates/core/src/media/codec.rs:103`) — a 25% rise, at most once per
  10-second interval, capped at the original ceiling.

All setter failures are mapped to static strings (`"Opus bitrate"` at
`crates/core/src/media/codec.rs:65`); there is no retry or logging at this
layer — the error propagates to the callers named in Section 2.

### 4.3 Redundant tail (application-level loss protection)

Every encoded packet after the first also carries a verbatim copy of the
previous frame's Opus payload, appended after the primary payload and
followed by the tail length as a 2-byte big-endian integer. Wire layout as
implemented: `[header][primary][previous frame bytes][previous length u16 BE]`
— the copy at `crates/core/src/media/codec.rs:143` followed by the length at
`crates/core/src/media/codec.rs:144`, and the matching parse in
`crates/core/src/media/codec.rs:23::payload_parts` (layout comment at
`crates/core/src/media/codec.rs:22`). The doc comment on `encode` at
`crates/core/src/media/codec.rs:110` states the order
`[header][primary][previous length][previous]`, which contradicts both the
write order and the parser; see Issues, LOW #2.

Mechanics:

- The previous payload is stashed only if its size is at most
  `MAX_TAIL = MAX_DATAGRAM - HEADER = 1080` bytes
  (`crates/core/src/media/codec.rs:11`, stash at
  `crates/core/src/media/codec.rs:147`); otherwise `previous` becomes `None`
  and the next packet carries no tail (`crates/core/src/media/codec.rs:152`).
  The stash is a fixed `[u8; 1080]` array inside the `Encoder` struct
  (`crates/core/src/media/codec.rs:50`), copied per frame
  (`crates/core/src/media/codec.rs:149`). No heap allocation occurs here.
- The tail is included only if `HEADER + size + 2 + len <= limit`
  (`crates/core/src/media/codec.rs:132`); on a tight path the packet ships
  without redundancy and the header flag is clear
  (`crates/core/src/media/codec.rs:137`).
- The cost is up to a doubling of datagram size: at ceiling bitrates a
  10 ms frame is ≈100 bytes (mic) or ≈240 bytes (playback) of primary
  payload, plus the previous frame's copy of the same size, plus 2 bytes.
- `sequence` starts at 0 and wraps (`crates/core/src/media/codec.rs:154`);
  `timestamp` starts at 0 and advances by `FRAME` (480) per frame with
  wrapping (`crates/core/src/media/codec.rs:155`). Timestamps are therefore
  sample counters at 48 kHz, not wall-clock times.
- Recovery scope: exactly one lost datagram is recovered, by the tail of the
  following packet, provided that following packet arrives and the lost
  frame has not yet been played or concealed (`crates/core/src/media/receiver.rs:194`).
  Two consecutive lost datagrams lose both frames (the tail of the second
  surviving packet is the copy of the first lost frame, because the encoder
  stashes every frame it encodes regardless of transport outcome —
  `crates/core/src/media/codec.rs:147` runs on encode, before any send
  result exists). There is no multi-frame redundancy.

`payload_parts` validation: non-redundant payloads pass through
(`crates/core/src/media/codec.rs:27`); redundant payloads shorter than 5
bytes are rejected (`crates/core/src/media/codec.rs:30`); a tail length of
zero or one that would consume the whole payload is rejected
(`crates/core/src/media/codec.rs:35`). The length extraction uses
`.expect("two bytes")` on a guaranteed 2-byte slice
(`crates/core/src/media/codec.rs:34`) — see Section 9 for the panic audit.

### 4.4 Decoder

The decoder is `crates/core/src/media/codec.rs:160::Decoder`, holding
`decoder: opusic_c::Decoder` and `channels: usize`
(`crates/core/src/media/codec.rs:161`). Construction at
`crates/core/src/media/codec.rs:168::Decoder::try_new`:

- Sample rate: `SampleRate::Hz48000` (`crates/core/src/media/codec.rs:169`).
- Complexity: `set_complexity(DEEP_PLC_COMPLEXITY)` where
  `const DEEP_PLC_COMPLEXITY: u8 = 5` (`crates/core/src/media/codec.rs:7`,
  applied at `crates/core/src/media/codec.rs:172`). The comment at
  `crates/core/src/media/codec.rs:5` claims libopus 1.6 switches to a
  DNN-based packet-loss concealment at complexity 5; whether that switch
  occurs in the pinned `opusic-c =1.6.1` build is a library-internal claim
  [UNVERIFIED / AMBIGUOUS from assigned files]. What is code-fact: the
  setter is called with 5, and no other decoder setter is called anywhere in
  `codec.rs` — no FEC flag setter, no packet-loss setter, no DRED setter, no
  gain setter.
- `reset()` calls `decoder.reset()` and discards its result
  (`crates/core/src/media/codec.rs:165`).

Decode path, `crates/core/src/media/codec.rs:179::Decoder::decode`:

- Output buffer must be exactly `FRAME * channels` samples, else
  `"decode buffer"` error (`crates/core/src/media/codec.rs:180`).
- For a non-empty packet, `get_nb_samples(packet)` must equal `FRAME`
  samples, else `"Opus duration"` error
  (`crates/core/src/media/codec.rs:183`, `crates/core/src/media/codec.rs:190`).
  This rejects any packet that is not exactly one 10 ms frame, including
  multi-frame packets.
- `decode_float_to_slice(packet, out, false)` is called with the third
  argument the literal `false` (`crates/core/src/media/codec.rs:194`). The
  parameter's meaning belongs to the `opusic-c` API [UNVERIFIED from
  assigned files]; the literal value in omamic code is `false`.
- If the returned frame count is not `FRAME`, the result is an
  `"Opus duration"` error (`crates/core/src/media/codec.rs:196`).
- Empty-packet decode is the PLC path: `packet.is_empty()` skips the
  duration pre-check, and `decode_float_to_slice(&[], out, false)` generates
  one concealed 10 ms frame (`crates/core/src/media/codec.rs:183`,
  `crates/core/src/media/codec.rs:192`). The receiver uses this for every
  concealment event (`crates/core/src/media/receiver.rs:316`,
  `crates/core/src/media/receiver.rs:333`, `crates/core/src/media/receiver.rs:336`).
- No finite-value check is applied to decoded output in `Decoder::decode`
  or anywhere in `Receiver`; downstream guards are listed in Section 3.

Header validation on the receive side is strict:
`crates/core/src/protocol.rs:116::Header::parse` rejects packets at or below
20 bytes, above `min(limit, MAX_DATAGRAM)`, with wrong version, unknown flag
bits (`bytes[1] & !FLAG_KNOWN`, where `FLAG_KNOWN = FLAG_REDUNDANT = 1` at
`crates/core/src/protocol.rs:93`), wrong stream wire value, or wrong epoch
(`crates/core/src/protocol.rs:121`). `FLAG_REDUNDANT` is bit 0
(`crates/core/src/protocol.rs:93`).

## 5. `crates/core/src/pcm.rs` — the virtual-mic ring

Signatures verbatim:

```rust
pub struct PcmProducer(Producer<f32>);          // crates/core/src/pcm.rs:6
pub struct PcmConsumer(Consumer<f32>);          // crates/core/src/pcm.rs:7
pub fn channel() -> (PcmProducer, PcmConsumer)  // crates/core/src/pcm.rs:9
pub fn push(&mut self, samples: &[f32]) -> usize // crates/core/src/pcm.rs:15
pub fn render(&mut self, bytes: &mut [u8]) -> usize // crates/core/src/pcm.rs:31
pub fn clear(&mut self)                          // crates/core/src/pcm.rs:55
```

- Capacity is exactly `CAPACITY = 4096` f32 slots (`crates/core/src/pcm.rs:4`),
  i.e. 85.333 ms of mono audio at 48 kHz. `RingBuffer::new(CAPACITY)` at
  `crates/core/src/pcm.rs:10`.
- `push` truncates silently to the number of free slots and returns the
  count actually written (`crates/core/src/pcm.rs:16`). Callers: `fill_mic`
  pre-limits its slice with `producer.free_samples()` and ignores the return
  value (`crates/desktop/src/stream.rs:978`, `crates/desktop/src/stream.rs:990`),
  so truncation there requires the free count to shrink between the check
  and the push, which cannot happen with a single producer. The tone fixture
  likewise computes the free count first and ignores the result
  (`crates/desktop/src/audio/tone.rs:33`, `crates/desktop/src/audio/tone.rs:39`).
- `render` behaviour: if the producer has been dropped (`is_abandoned()`),
  the ring is cleared, the output buffer is zeroed and 0 is returned
  (`crates/core/src/pcm.rs:32`). Otherwise it writes `min(byte_frames, slots)`
  samples as little-endian f32, zero-fills the remaining whole frames and any
  trailing partial-byte remainder, and returns the ring sample count
  (`crates/core/src/pcm.rs:37`, `crates/core/src/pcm.rs:49`,
  `crates/core/src/pcm.rs:50`). If `read_chunk` fails the whole buffer is
  zeroed and 0 returned (`crates/core/src/pcm.rs:39`). No finite check is
  applied to samples on their way out of this ring.
- `clear` drains the ring in a loop (`crates/core/src/pcm.rs:55`); it is
  called from the render path after a reset request
  (`crates/desktop/src/audio/mic.rs:35`).
- `crates/desktop/src/audio/mic.rs:29::render` bounds the request:
  `frames = capacity.min(requested)` when `requested != 0`, else the full
  byte capacity (`crates/desktop/src/audio/mic.rs:39`). It writes exactly
  `frames * 4` bytes and returns that byte count (`crates/desktop/src/audio/mic.rs:56`),
  counting callbacks, frames and silent frames in relaxed atomics
  (`crates/desktop/src/audio/mic.rs:51`). This function runs on backend
  render threads (subagent 5 owns the callbacks); its body is lock-free and
  allocation-free apart from the ring operations.
- `crates/desktop/src/audio/mic.rs:60::Backoff::next` computes reconnect
  backoff for the backend layer: base `250 ms << min(attempt, 5)`, jitter
  `(base/4 + 1)` ns-resolution values from the wall clock, result in
  `[187 ms, 8 s]` (`crates/desktop/src/audio/mic.rs:66`,
  `crates/desktop/src/audio/mic.rs:73`). It uses
  `SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()`
  (`crates/desktop/src/audio/mic.rs:70`) — the only `unwrap_or` on a
  non-test audio-adjacent path in the assigned desktop files, and it cannot
  panic.

### 5.1 Test-tone fixture

`crates/desktop/src/audio/tone.rs` is compiled only under
`#[cfg(all(feature = "test-tone", target_os = "linux"))]`
(`crates/desktop/src/audio/mod.rs:7`). The feature itself is the empty flag
`test-tone = []` (`crates/desktop/Cargo.toml:10`). The `--test-tone` CLI
flag is parsed only when the feature is enabled
(`crates/desktop/src/cli.rs:61`, `crates/desktop/src/cli.rs:62`), and the
audio runner refuses the PulseAudio shortcut when a tone is requested
(`crates/desktop/src/audio/mod.rs:41::run`: `if !tone && pulse::serves_audio()`),
routing tone mode to PipeWire (`crates/desktop/src/audio/mod.rs:46`). On
Windows, `wasapi::run` returns an error for tone mode
(`crates/desktop/src/audio/wasapi/mod.rs:484` range, error string
"The PipeWire tone fixture is Linux-only", line 485 by grep).

Fixture behaviour (`crates/desktop/src/audio/tone.rs:15::Fixture`):

- `Fixture::new(producer, enabled)` spawns one thread
  (`crates/desktop/src/audio/tone.rs:24`).
- Shared state is `Mutex<State>` + `Condvar` behind an `Arc`
  (`crates/desktop/src/audio/tone.rs:13::Control`). The worker locks it with
  `.unwrap()` at `crates/desktop/src/audio/tone.rs:26`,
  `crates/desktop/src/audio/tone.rs:30` and
  `crates/desktop/src/audio/tone.rs:42`. A poisoned mutex would panic this
  dedicated thread; no other thread can poison it without panicking while
  holding it, and the only other lock sites are `set_streaming`
  (`crates/desktop/src/audio/tone.rs:60`, `.unwrap()`) and `Drop`
  (`crates/desktop/src/audio/tone.rs:68`, `.unwrap()`).
- While `streaming && enabled`, each iteration fills a stack array
  `[f32; CAPACITY]` (4096 × 4 B = 16 KiB on the worker stack) with
  `0.1 * sin(TAU * phase / 48.0)`, `phase` cycling 0..47
  (`crates/desktop/src/audio/tone.rs:34`, `crates/desktop/src/audio/tone.rs:37`).
  That is a **1000 Hz sine at amplitude 0.1** (48000 / 48), mono, pushed into
  the virtual-mic PCM ring (`crates/desktop/src/audio/tone.rs:39`).
- After each block the worker waits up to 5 ms on the condvar
  (`crates/desktop/src/audio/tone.rs:41`). When not streaming it waits
  indefinitely (`crates/desktop/src/audio/tone.rs:30`).
- `set_streaming(bool)` sets the flag under the mutex and notifies
  (`crates/desktop/src/audio/tone.rs:58`). The PipeWire serve loop creates
  the fixture with `enabled = true` when tone mode is compiled in
  (`crates/desktop/src/audio/pipewire/mod.rs:184`).
- `Drop` sets `stop`, notifies and joins the thread
  (`crates/desktop/src/audio/tone.rs:65`).

The tone path bypasses the phone, the network, the receiver and the voice
DSP entirely; it writes directly to the same `PcmProducer` the streaming
loop would own. It never runs in a build without the `test-tone` feature.

## 6. Jitter buffer — `crates/core/src/media/receiver.rs`

### 6.1 Structure and construction

`crates/core/src/media/receiver.rs:48::Receiver` holds: `config`,
`slots: [Slot; SLOTS]` (16 fixed slots), `decoder`, `asrc: Async<f32>`,
`pcm: [f32; FRAME * 4]` (1920 frames = 40 ms of decoded staging, per the
comment at `crates/core/src/media/receiver.rs:53` and the array at
`crates/core/src/media/receiver.rs:54`), `pcm_frames`, `next: Option<(u32, u64)>`
(next expected `(sequence, timestamp)`), `first_deadline`, `render_quantum`,
`window_max_quantum`, `started`, `holding`, `clock_anchor: Option<(u64, f64)>`,
`rate`, `ratio`, `latest_timestamp`, `last_arrival`, `window_start`,
`window_min`, `previous_min`, `adjust`, `delay`, `late`, `concealed`,
`resets`, `generation` (`crates/core/src/media/receiver.rs:48`).

Each `Slot` (`crates/core/src/media/receiver.rs:31`) holds `sequence: u32`,
`len: usize`, `arrival: f64`, `missed: bool` and `data: [u8; MAX_DATAGRAM - HEADER]`
= 1080 bytes (`crates/core/src/media/receiver.rs:37`). Slots are never
allocated after construction; `try_new` builds them with
`std::array::from_fn` (`crates/core/src/media/receiver.rs:86`).

### 6.2 Constants

| Constant | Value | Cite |
|---|---|---|
| `INITIAL_DELAY` | `0.012` s = 12 ms | `crates/core/src/media/receiver.rs:21` |
| `MARGIN` | `0.003` s = 3 ms | `crates/core/src/media/receiver.rs:22` |
| `RESCUE_HEADROOM` | `FRAME_SECONDS` = 480/48000 = 0.010 s = 10 ms | `crates/core/src/media/receiver.rs:25` |
| `WINDOW` | `2.0` s | `crates/core/src/media/receiver.rs:26` |
| `STRETCH` | `0.005` (0.5%) | `crates/core/src/media/receiver.rs:27` |
| `SKIP_SURPLUS` | `0.040` s = 40 ms | `crates/core/src/media/receiver.rs:28` |
| `STALL` | `0.080` s = 80 ms | `crates/core/src/media/receiver.rs:29` |
| `SLOTS` | 16 | `crates/core/src/media/receiver.rs:15` |
| `CHUNK` | 120 frames = 2.5 ms | `crates/core/src/media/receiver.rs:10` |

### 6.3 `push` — step by step

`crates/core/src/media/receiver.rs:149::Receiver::push(packet, arrival)`:

1. Non-finite `arrival` is rejected (`crates/core/src/media/receiver.rs:150`).
2. The header is parsed and validated; failures return `Err`
   (`crates/core/src/media/receiver.rs:153`, validation rules in Section 4.4).
3. Anchoring: if `next` is `None`, `latest_timestamp` is set to this packet's
   timestamp and `first_deadline = arrival + INITIAL_DELAY + render_quantum/RATE`
   (`crates/core/src/media/receiver.rs:157`); `next` is inserted as this
   packet's `(sequence, timestamp)` (`crates/core/src/media/receiver.rs:159`).
   The initial playout delay is therefore **12 ms + one render quantum**
   (2.5 ms at the initial `CHUNK` quantum, more after
   `set_render_quantum` growth — but note step 6 below).
4. `distance = sequence − next.sequence` (wrapping `i32` subtraction,
   `crates/core/src/media/receiver.rs:162`).
5. **Late/duplicate packets** (`distance < 0`): the packet's slot is examined.
   Only if the slot is marked `missed`, its sequence matches, and
   `distance >= −16` is the arrival recorded: `missed` cleared,
   `last_arrival` updated, `late` incremented, and
   `window_min = min(window_min, slot.arrival − arrival)` — a negative slack
   sample (`crates/core/src/media/receiver.rs:163`). The packet's audio is
   **not stored** in this branch under any circumstances; a frame that was
   already concealed-as-missed stays concealed, and a frame already filled
   by a redundant tail keeps the tail copy. The function returns `Ok(())`
   (`crates/core/src/media/receiver.rs:171`).
6. **Overrun / resync** (`distance >= 16`): `clear()` is called, `resets`
   incremented, and `push` recurses so the packet re-anchors as the first
   packet of a fresh stream (`crates/core/src/media/receiver.rs:173`).
   `clear()` resets `delay` to `INITIAL_DELAY`, `render_quantum` and
   `window_max_quantum` to `CHUNK`, `rate`/`ratio` to 1.0, `adjust` to 0,
   `window_start` to NaN, `window_min`/`previous_min` to +∞, `clock_anchor`
   to `None`, increments `generation`, empties all slots, and resets both
   the ASRC and the Opus decoder (`crates/core/src/media/receiver.rs:232`).
   Up to 15 buffered frames (150 ms) are discarded by this path.
7. **Timestamp continuity**: `header.timestamp` must equal
   `next.timestamp + distance × 480`, else `Err("timestamp discontinuity")`
   (`crates/core/src/media/receiver.rs:178`). This check runs before any
   slot write, and the error aborts the push: `last_arrival`, `latest_timestamp`
   and the clock anchor are not updated by the rejected packet.
8. The slot at `sequence % 16` is written **only if empty** (`slot.len == 0`,
   `crates/core/src/media/receiver.rs:184`): sequence, length, arrival time
   and payload copy (`crates/core/src/media/receiver.rs:185`). A duplicate
   datagram for a slot that already holds audio is ignored; the first copy
   wins, including its arrival timestamp.
9. **Redundant-tail rescue**: if the packet carries a tail, the previous
   sequence (`header.sequence − 1`) is computed; if it lies within
   `[next, next+16)` and its slot is empty, the slot is filled from the tail
   with `arrival` = this packet's arrival and `missed = false`
   (`crates/core/src/media/receiver.rs:194`). The rescue therefore records
   the *next* packet's arrival time, so its measured slack is one frame
   (10 ms) smaller than a directly received frame's.
10. `latest_timestamp` advances monotonically in wrapping-`i64` comparison
    (`crates/core/src/media/receiver.rs:208`).
11. **Clock-drift estimation** (Section 6.6) runs per accepted packet
    (`crates/core/src/media/receiver.rs:211`).
12. `last_arrival` is updated at step 8's point in the function
    (`crates/core/src/media/receiver.rs:182`), i.e. only for packets that
    pass steps 1–7. Packets rejected at step 2 or 7, and duplicate/late
    packets that take the step-5 early return without the rescue condition,
    do not refresh `last_arrival` — see the stall interaction in Section 6.5.

### 6.4 ASRC (rubato) configuration

Construction at `crates/core/src/media/receiver.rs:80::Receiver::try_new`:

- Sinc parameters: `SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2)`
  (sinc length 128, Blackman-Harris-2 window),
  `.oversampling_factor(256)`, `.interpolation(SincInterpolationType::Linear)`
  (`crates/core/src/media/receiver.rs:81`).
- Resampler: `Async::new_sinc(1.0, 1.01, &params, CHUNK, channels, FixedAsync::Output)`
  (`crates/core/src/media/receiver.rs:94`). Initial ratio 1.0, second
  argument `1.01`, fixed output chunk `CHUNK = 120` frames. The meaning of
  the `1.01` argument belongs to the rubato 5.1 API pinned at
  `Cargo.toml:29` [UNVERIFIED / AMBIGUOUS from assigned files]; the literal
  is `1.01`. `FixedAsync::Output` is the rubato mode in which the output
  chunk size (120) is fixed and the input consumption varies — this is the
  mode name as written in code; the behavioural description is the
  [UNVERIFIED] library semantics, while the observable contract in omamic
  code is: `input_frames_next()` frames are consumed to produce exactly 120
  output frames (`crates/core/src/media/receiver.rs:380`,
  `crates/core/src/media/receiver.rs:389`).
- Per-render ratio control: the target speed is `1 − STRETCH = 0.995` when
  `adjust > 0`, `1.0` when `adjust == 0`, `1 + STRETCH = 1.005` when
  `adjust < 0` (`crates/core/src/media/receiver.rs:367`). The applied ratio
  is `speed / rate` (dividing out the drift estimate), slewed toward that
  target by at most `±0.000125` per `render` call
  (`crates/core/src/media/receiver.rs:374`), then set with
  `set_resample_ratio(ratio, true)` (`crates/core/src/media/receiver.rs:378`,
  second argument literal `true`, semantics [UNVERIFIED] from assigned
  files). At a 2.5 ms render cadence the slew reaches a 0.005 offset in
  40 calls ≈ 100 ms of audio; when a caller renders several CHUNKs back to
  back at one `now` (desktop `fill_mic` loop,
  `crates/desktop/src/stream.rs:964`), the slew advances once per CHUNK.
- Ratio bounds implied by the code: `rate` is an EMA of measurements gated
  to `[0.998, 1.002]` (Section 6.6), and `speed ∈ {0.995, 1.0, 1.005}`, so
  the target ratio lies in approximately `[0.993, 1.007]`. No explicit clamp
  on `ratio` exists outside the slew step itself.

### 6.5 `render` and `decode_next` — playout, concealment, stall

`crates/core/src/media/receiver.rs:346::Receiver::render(now, out)`:

1. `out.len()` must be exactly `CHUNK × channels`, else error
   (`crates/core/src/media/receiver.rs:348`).
2. Non-finite `now`: output zeroed, `Ok(())`, no state change — importantly
   the `delay` telemetry is not poisoned (test at
   `crates/core/src/media/receiver.rs:577`).
3. No anchor (`next == None`) or `now < first_deadline`: silence, `Ok(())`
   (`crates/core/src/media/receiver.rs:355`). `started` remains false, which
   matters for `set_render_quantum` (Section 6.7).
4. **Stall**: if `now − last_arrival > STALL (80 ms)`, `clear()` is called,
   `last_arrival` is reset to `now`, and silence is returned
   (`crates/core/src/media/receiver.rs:359`). The first packet after a stall
   re-anchors `first_deadline` at its arrival + 12 ms + quantum (step 3 of
   `push`), so resumption costs one initial-delay period of silence.
5. `started = true`, then `evaluate(now)` (Section 6.6 for window logic),
   ASRC ratio update (Section 6.4), then decode-ahead: while
   `pcm_frames < asrc.input_frames_next()`, `decode_next` is called
   (`crates/core/src/media/receiver.rs:380`). A guard rejects decode-ahead
   beyond the 1920-frame staging buffer with `"ASRC capacity"`
   (`crates/core/src/media/receiver.rs:382`).
6. ASRC processing into the 120-frame output, leftover copy within the
   staging buffer (`crates/core/src/media/receiver.rs:387`,
   `crates/core/src/media/receiver.rs:395`), `adjust` decay by
   `removed = (used − CHUNK × rate) / RATE` seconds
   (`crates/core/src/media/receiver.rs:398`).

`crates/core/src/media/receiver.rs:305::Receiver::decode_next(now, needed)`
decodes exactly one 10 ms frame per successful call and advances
`pcm_frames` by `FRAME`, with three mutually exclusive paths:

- **Slot present** (`slot.len != 0 && slot.sequence == seq`,
  `crates/core/src/media/receiver.rs:313`): decode the stored payload into
  the staging buffer. On decode error, `concealed` is incremented and an
  empty-packet PLC decode is substituted; if the PLC decode itself errors,
  the error propagates (`crates/core/src/media/receiver.rs:314`). Slack is
  recorded: `needed_at = now + (pcm_frames + CHUNK − needed)/RATE`
  (saturating subtraction, `crates/core/src/media/receiver.rs:309`),
  `slack = needed_at − slot.arrival`, folded into `window_min`, and the
  `delay` telemetry EMA is updated: `delay += 0.05 × (slack − delay)`
  (`crates/core/src/media/receiver.rs:318`). `holding` is cleared and `next`
  advances (`crates/core/src/media/receiver.rs:322`).
- **Slot missing, but a newer packet exists** (`newer`, computed as
  `latest_timestamp − ts > 0` at `crates/core/src/media/receiver.rs:310`):
  the slot is marked `missed` with `arrival = needed_at`, `next` advances.
  If `holding` was set (a previous frame was starvation-concealed), the
  function returns `Ok(())` immediately **without** emitting audio and
  without incrementing `pcm_frames` — the caller loop simply calls
  `decode_next` again for the following sequence
  (`crates/core/src/media/receiver.rs:329`). Otherwise `concealed` is
  incremented and one PLC frame is emitted
  (`crates/core/src/media/receiver.rs:332`).
- **Slot missing and nothing newer exists** (starvation): `concealed` is
  incremented and a PLC frame emitted (`crates/core/src/media/receiver.rs:335`).
  On the first starved frame only (`holding` false → true), `adjust` is
  capped at zero (`adjust.min(0.0)`) and the evaluation window is restarted
  (`crates/core/src/media/receiver.rs:337`). Starved PLC continues on
  subsequent calls until the 80 ms stall check in `render` clears the
  receiver; the unit test at `crates/core/src/media/receiver.rs:544`
  verifies silence rather than endless PLC after the stall.

Note the asymmetry: a missing frame with a newer packet present is
concealed immediately (no waiting for the redundant tail beyond the packet
that proved a newer frame exists), while the tail rescue in `push` can
still fill the slot before `decode_next` reaches it.

### 6.6 Adaptation law (`evaluate`) and clock-drift estimation

**Windowed slack evaluation**, `crates/core/src/media/receiver.rs:263::Receiver::evaluate`:

- If `window_start` is NaN (just cleared) **or `adjust != 0.0`**, the window
  is restarted (`window_start = now`, `window_min = previous_min = +∞`) and
  the function returns (`crates/core/src/media/receiver.rs:264`,
  `crates/core/src/media/receiver.rs:257`). Because this branch is taken on
  every `render` while an adjustment is in progress, slack samples gathered
  during adjustment are discarded, and the window clock restarts each time.
- If less than `WINDOW = 2.0` s elapsed, nothing happens
  (`crates/core/src/media/receiver.rs:268`).
- On a window boundary: `complete = previous_min.is_finite()`;
  `slack = min(window_min, previous_min)` — the minimum slack over the last
  two windows (up to 4 s of history)
  (`crates/core/src/media/receiver.rs:271`); `previous_min` takes the old
  `window_min`, both windows reset (`crates/core/src/media/receiver.rs:273`).
  The first boundary after a restart therefore has `complete == false` and
  produces no adjustment (`crates/core/src/media/receiver.rs:280`).
- `render_quantum` may shrink here: if `window_max_quantum < render_quantum`,
  `render_quantum = window_max_quantum` (`crates/core/src/media/receiver.rs:276`).
- Floor: `floor = render_quantum/RATE + MARGIN (3 ms) + RESCUE_HEADROOM (10 ms)`
  (`crates/core/src/media/receiver.rs:285`). At the minimum quantum (120
  frames) the floor is `2.5 + 3 + 10 = 15.5` ms. At a 480-frame quantum it is
  `10 + 3 + 10 = 23` ms; at 1024 frames, `21.33 + 13 = 34.33` ms; at 2048
  frames, `42.67 + 13 = 55.67` ms.
- `surplus = slack − floor` (`crates/core/src/media/receiver.rs:286`).
  **Instant skip**: if `surplus >= SKIP_SURPLUS (40 ms)`, whole buffered
  frames are dropped (`slot.len = 0`, `next` advanced) while
  `surplus > FRAME_SECONDS + floor`, each drop reducing `surplus` by 10 ms
  (`crates/core/src/media/receiver.rs:287`). This is the only fast path; it
  discards audio (up to `surplus − (10 ms + floor)` worth) in one evaluation.
- **Slow path**: if `|surplus| >= 1 ms`, `adjust = max(surplus, −10 ms)`
  (negative adjustments are capped at `−FRAME_SECONDS` per evaluation;
  positive adjustments arriving here are already bounded by the skip loop
  to at most `floor + 10 ms` when the skip ran, or below 40 ms when it did
  not) and the window restarts (`crates/core/src/media/receiver.rs:299`).
- Minimum interval between slow adjustments: after an adjustment completes,
  the window needs one full 2 s window with `complete == false`, then a
  second 2 s window before `complete == true` permits the next adjustment
  — **at least 4 s between slow adjustments**, plus the duration of the
  adjustment itself, during which the window keeps restarting. The ASRC
  then removes or adds the `adjust` amount at the 0.5% stretch rate:
  adding 10 ms of delay at 0.5% takes 2 s of audio
  (`removed` accounting at `crates/core/src/media/receiver.rs:398`).

**Clock-drift estimation**, inside `push` at
`crates/core/src/media/receiver.rs:211`:

- Anchor state: `clock_anchor: Option<(timestamp, arrival_time)>`, set from
  the first accepted packet (`crates/core/src/media/receiver.rs:227`) and
  cleared by `clear()` (`crates/core/src/media/receiver.rs:242`).
- On each accepted packet, if an anchor exists and
  `arrival − anchor_time >= 10.0` s and `delta_ts > 0` (samples elapsed
  since the anchor): `measured = delta_ts / (RATE × (arrival − anchor_time))`
  (`crates/core/src/media/receiver.rs:217`).
- The measurement is accepted only if `0.998 <= measured <= 1.002`
  (±2000 ppm) (`crates/core/src/media/receiver.rs:218`). Accepted
  measurements update the estimate with EMA gain 0.25:
  `rate += 0.25 × (measured − rate)` (`crates/core/src/media/receiver.rs:220`).
  `rate` starts at 1.0 and is a convex combination of 1.0 and accepted
  measurements, so it remains inside `[0.998, 1.002]`.
- The anchor is refreshed if the measurement was in range **or** at least
  60 s elapsed (`crates/core/src/media/receiver.rs:222`): an out-of-range
  measurement leaves the old anchor in place for up to 60 s (verified by
  the test at `crates/core/src/media/receiver.rs:629`), after which the
  anchor is forcibly rebased on the current packet without updating `rate`.
- `rate` is applied every render as `ratio` target `speed / rate`
  (`crates/core/src/media/receiver.rs:374`) and every `adjust` accounting
  step (`crates/core/src/media/receiver.rs:398`). There is no other
  drift compensation: no sample dropping/insertion outside the ASRC ratio
  and the `evaluate` skip.

**Timestamp-to-playout mapping**: there is no absolute mapping from Opus
timestamps to wall-clock playout times. Timestamps are used only for (a)
sequence/timestamp continuity validation, (b) the `latest_timestamp`
monotonicity test that decides "newer exists",
`crates/core/src/media/receiver.rs:310`, and (c) the drift estimator's
`delta_ts`. Playout pace is entirely driven by the caller's render cadence
(backend callback quantum on the desktop via demand frames; device callback
frames on the phone), the initial `first_deadline`, and the ASRC ratio.
`buffer_ms()` (`crates/core/src/media/receiver.rs:126`) returns the `delay`
EMA in milliseconds; `delay` is updated **only** on successful slot decode
(`crates/core/src/media/receiver.rs:321`) and is never clamped — see Issues,
MEDIUM #3.

### 6.7 `set_render_quantum`

`crates/core/src/media/receiver.rs:138::Receiver::set_render_quantum(frames)`:

- The value is clamped to `[CHUNK, pcm::CAPACITY]` = `[120, 4096]` frames
  (`crates/core/src/media/receiver.rs:139`).
- `window_max_quantum` tracks the maximum seen in the current window
  (`crates/core/src/media/receiver.rs:140`).
- `render_quantum` only ever **increases** here: if the new value is larger,
  it replaces the current quantum, and if the receiver has not started yet,
  `first_deadline` is pushed later by the increase
  (`crates/core/src/media/receiver.rs:141`). Decreases take effect only
  through the `evaluate` shrink path (Section 6.6), so a transient large
  quantum inflates the floor (Section 6.6) for at least one full 2 s window
  and, because the first boundary after a restart is incomplete, the shrink
  applies at the first boundary where `window_max_quantum` reflects only
  small quanta — the test at `crates/core/src/media/receiver.rs:593` pins
  the "no shrink on a single partial callback" property.
- Callers: desktop `fill_mic` passes `frames.max(lookahead)`
  (`crates/desktop/src/stream.rs:958`); phone render passes the device's
  callback frame count on every callback (`crates/phone/src/audio.rs:384`).

### 6.8 Overrun policy summary

- Duplicate datagram for a filled slot: ignored, first copy wins
  (`crates/core/src/media/receiver.rs:184`).
- Packet 16 or more sequences ahead of `next`: full clear and re-anchor,
  dropping all buffered audio (`crates/core/src/media/receiver.rs:173`).
- Packet behind `next` that is not a salvageable missed slot: dropped
  silently (`crates/core/src/media/receiver.rs:163`).
- Phone-side packet ring full: newest packet dropped, counter incremented
  (`crates/phone/src/audio.rs:262`).
- Desktop-side: QUIC datagram handling and its receive buffer are owned by
  subagent 3; the receiver itself never queues beyond its 16 slots.

## 7. DSP chain — `crates/desktop/src/audio/voice/`

### 7.1 Module layout and settings plumbing

`crates/desktop/src/audio/voice.rs:1` declares `audit` (test-only), `suppression`
and `worker`, and re-exports `available_suppression`, `model_file` and
`Worker` (`crates/desktop/src/audio/voice.rs:6`).

Settings type: `VoiceSettings { suppression, level, voice_chain, eq_db }`
(`crates/core/src/protocol.rs:317`), where `VoiceChainConfig` defaults are
all `true` — high-pass on, voice-gate expander on, auto-leveling on
(`crates/core/src/protocol.rs:344`, `crates/core/src/protocol.rs:353`).
`VoiceSettings::enabled()` is true if suppression is not `None`, any
voice-chain toggle is on, or `eq_db != [0; 3]`
(`crates/core/src/protocol.rs:331`). `SuppressionLevel::atten_lim_db` maps
Light → 9.0 dB, Balanced → 18.0 dB, Max → 100.0 dB, CustomDb(db) →
`db.clamp(3, 100)` as f32 (`crates/core/src/protocol.rs:394`,
`crates/core/src/protocol.rs:399`).

Where the selection is read:

- At mic start, the streaming loop takes `ports.voice`, downgrades an
  unavailable suppression algorithm to `None` with a warning, and builds the
  worker and receiver on a blocking thread
  (`crates/desktop/src/stream.rs:591`, `crates/desktop/src/stream.rs:592`,
  `crates/desktop/src/stream.rs:599`). "Unavailable" means not present in
  `available_suppression()` (`crates/desktop/src/audio/voice/suppression.rs:94`):
  model-less algorithms always available; DeepFilterNet only if
  `deep_filter_model()` finds its file. The downgrade is to `None`
  suppression only — the default voice chain (high-pass, expander,
  auto-leveling all on by default) still runs, because `enabled()` remains
  true via the chain toggles (`crates/core/src/protocol.rs:331`).
- At `ApplyVoice`, an unavailable algorithm is rejected with
  `Code::Unsupported` (`crates/desktop/src/stream.rs:719`).
- If the existing worker `can_configure` (not disabled and same suppression
  algorithm, `crates/desktop/src/audio/voice/worker.rs:585`), the new worker
  is `None` and the live worker is reconfigured in place
  (`crates/desktop/src/stream.rs:723`, `crates/desktop/src/stream.rs:408`,
  `crates/desktop/src/audio/voice/worker.rs:588`). `configure` advances the
  generation, clears the cached level and sets a transition flag **only
  when the enabled/disabled state flips** (`crates/desktop/src/audio/voice/worker.rs:589`);
  EQ and level changes within the same enabled state are applied live
  without a reset (`crates/desktop/src/audio/voice/worker.rs:273::Effects::configure`
  ramps EQ coefficients, `crates/desktop/src/audio/voice/worker.rs:278`
  updates the auto-leveling flag, and `set_level` updates the denoiser
  attenuation limit).
- Otherwise a new worker is warmed on a blocking thread from the old
  worker's 20-frame history and level (`crates/desktop/src/stream.rs:724`,
  `crates/desktop/src/stream.rs:730`), then installed with a 240-sample
  (5 ms) crossfade from the previous output sample
  (`crates/desktop/src/audio/voice/worker.rs:569::Worker::transition_from`,
  `crates/desktop/src/audio/voice/worker.rs:573::Worker::finish`).
- The worker's runtime state (`Off` / `Active` / `Bypassed` / `Recovering`)
  is computed at `crates/desktop/src/audio/voice/worker.rs:557::Worker::runtime`
  from `enabled()`, `disabled` and `restarting`, and published to the phone
  as a capabilities update (`crates/desktop/src/stream.rs:306::Streaming::publish_voice_runtime`).

### 7.2 Stage order (exact)

The single source of truth is
`crates/desktop/src/audio/voice/worker.rs:303::Effects::process_with`, called
by both `Pipeline::process` (`crates/desktop/src/audio/voice/worker.rs:398`,
background thread) and `InlinePipeline::process`
(`crates/desktop/src/audio/voice/worker.rs:437`, decode task). For each
480-sample frame, in order:

1. **Validate**: any sample non-finite or `|s| > 16.0` → `Err`
   (`crates/desktop/src/audio/voice/worker.rs:308`).
2. **Whole-chain bypass**: if `!settings.enabled() && settling == 0 &&
   level.gain_db == 0.0`, zero the high-pass state and return the frame
   untouched (`crates/desktop/src/audio/voice/worker.rs:311`). Note this
   zeroes only the high-pass state; EQ, expander and level states are left
   as they were. In the `Worker` wrapper this path is normally unreachable
   because `Worker::process` bypasses earlier (step 0 below).
3. **High-pass filter** (optional): if `voice_chain.high_pass`, each sample
   passes the 80 Hz biquad (`crates/desktop/src/audio/voice/worker.rs:315`).
4. Snapshot `input = *samples` — the post-high-pass, pre-denoise signal —
   used later for the VAD scratch computation
   (`crates/desktop/src/audio/voice/worker.rs:320`).
5. **Denoiser**: `noise(samples)?` mutates the frame in place and returns a
   VAD value (RNNoise probability for RNNoise, `0.0` otherwise)
   (`crates/desktop/src/audio/voice/worker.rs:321`).
6. **EQ** (3 biquads): if `settling == 0 && eq_db == [0; 3]`, each filter's
   delay state is zeroed and the filters are skipped
   (`crates/desktop/src/audio/voice/worker.rs:322`). Otherwise all three
   filters process every sample, with coefficient ramping while
   `settling > 0` (`crates/desktop/src/audio/voice/worker.rs:325`).
7. **VAD selection**: if suppression is RNNoise, the denoiser's returned
   probability is used. Else if the voice-gate expander is enabled, a
   separate RNNoise state (`vad_state`) processes a `×32768` copy of the
   step-4 snapshot and its discarded scratch output yields the probability
   (`crates/desktop/src/audio/voice/worker.rs:342`). Else VAD is `0.0`
   (`crates/desktop/src/audio/voice/worker.rs:349`).
8. **Voice-gate expander**: `expander.process(samples, vad, gate_enabled)`
   (`crates/desktop/src/audio/voice/worker.rs:351`). One frame of lookahead
   delay lives here (Section 7.4).
9. **Level** (AGC + compressor + limiter):
   `level.process(samples, !gate_enabled || open)` — the `voiced` argument
   is true when the gate is disabled or the expander is open
   (`crates/desktop/src/audio/voice/worker.rs:354`).
10. **Validate output**: any non-finite sample → `Err`
    (`crates/desktop/src/audio/voice/worker.rs:358`).
11. **Clamp** every sample to `[-1.0, 1.0]` (`crates/desktop/src/audio/voice/worker.rs:361`).

Surrounding `Worker::process` logic
(`crates/desktop/src/audio/voice/worker.rs:775::Worker::process`):

0. Pre-validation: any non-finite or `|x| > 16.0` sample → frame zeroed,
   worker reset, `Ok(())` — one frame of silence, not an error
   (`crates/desktop/src/audio/voice/worker.rs:776`).
1. If `!settings.enabled()`: remember the dry frame in history, apply the
   transition crossfade, return the frame exactly unchanged — no pipeline
   call at all (`crates/desktop/src/audio/voice/worker.rs:783`).
2. If the worker is `disabled` (a previous error bypassed it): process
   restart bookkeeping inline; while disabled, frames pass through dry
   (`crates/desktop/src/audio/voice/worker.rs:788`,
   `crates/desktop/src/audio/voice/worker.rs:803`). A finished restart task
   replaces the worker (`crates/desktop/src/audio/voice/worker.rs:789`); if
   the underlying thread is alive and the backoff instant has passed, the
   worker simply re-enables with a generation advance — which forces a
   pipeline reset on the next frame — without reloading the model
   (`crates/desktop/src/audio/voice/worker.rs:799`). If the thread is dead,
   a blocking warm-up of a fresh worker is spawned
   (`crates/desktop/src/audio/voice/worker.rs:809`).
3. Otherwise frames go to `process_background` or `process_inline` by engine
   kind (`crates/desktop/src/audio/voice/worker.rs:818`). A dry copy is kept
   before the call (`crates/desktop/src/audio/voice/worker.rs:817`). On any
   error: warning logged, dry frame restored, `disabled = true`,
   transition crossfade armed, backoff set
   (`crates/desktop/src/audio/voice/worker.rs:823`). The pipeline's internal
   state at that point may already be partially mutated (denoiser, EQ state,
   expander buffer, level power/gain); restoring `samples` does not roll
   pipeline state back. The subsequent generation advance on recovery forces
   a reset, which contains the pollution to the bypass interval.
4. `finish` applies the 240-sample crossfade after a transition and records
   the last output sample (`crates/desktop/src/audio/voice/worker.rs:573`).

Backoff: `retry_at = now + (2 << min(attempt,4))` seconds, i.e. delays
2 s, 4 s, 8 s, 16 s, 32 s across attempts, with the attempt counter reset
after 30 s of successful processing
(`crates/desktop/src/audio/voice/worker.rs:938::Worker::back_off`,
`crates/desktop/src/audio/voice/worker.rs:829`).

### 7.3 Denoisers

**Registry.** `crates/desktop/src/audio/voice/suppression.rs:53::ALGORITHMS`
lists exactly three advertised algorithms: `None` (inline, delay_samples
`FRAME` = 480, no model), `Rnnoise` (inline, delay `2 * FRAME` = 960),
`DeepFilterNet` (background, delay `4 * FRAME` = 1920, model
`DeepFilterNet3_onnx.tar.gz`) (`crates/desktop/src/audio/voice/suppression.rs:55`,
`crates/desktop/src/audio/voice/suppression.rs:61`,
`crates/desktop/src/audio/voice/suppression.rs:67`). The delay figures are
offline-scoring aids (`crates/desktop/src/audio/voice/suppression.rs:47`) and
include the expander's one-frame lookahead with the gate on (comment at
`crates/desktop/src/audio/voice/suppression.rs:54`). `is_background`
returns the registry flag for known algorithms and `true` for unknown ones
(`crates/desktop/src/audio/voice/suppression.rs:86`):
`algorithm(suppression).is_none_or(|e| e.background)` — so the parked
DPDFNet variant and any future variant route to the background thread by
default.

**DeepFilterNet3.** `Processor::DeepFilterNet` holds two boxed
`df::tract::DfTract` instances, `active` and `pristine`, plus the stored
level (`crates/desktop/src/audio/voice/suppression.rs:105`).

- Model file: `DeepFilterNet3_onnx.tar.gz`
  (`crates/desktop/src/audio/voice/suppression.rs:9`), located by
  `model_file` (`crates/desktop/src/audio/voice/suppression.rs:20`) searching
  in order: `$OMAMIC_DATA_DIR/<name>`, `<exe_dir>/../share/omamic/<name>`,
  `<exe_dir>/<name>`, then `$XDG_DATA_HOME/omamic/<name>` or
  `$HOME/.local/share/omamic/<name>`; the first existing regular file wins
  (`crates/desktop/src/audio/voice/suppression.rs:27`,
  `crates/desktop/src/audio/voice/suppression.rs:36`). The `.tar.gz` path is
  passed directly to `DfParams::new(path)`
  (`crates/desktop/src/audio/voice/suppression.rs:119`) — archive extraction,
  if any, happens inside the `deep_filter` crate (git dependency pinned at
  `crates/desktop/Cargo.toml:24`), not in omamic code.
- Runtime parameters: `RuntimeParams::default_with_ch(1)`
  (1 channel) `.with_atten_lim(level.atten_lim_db())`
  `.with_thresholds(-15.0, 35.0, 35.0)`
  (`crates/desktop/src/audio/voice/suppression.rs:123`). The three threshold
  arguments are literals `−15.0, 35.0, 35.0`; their semantics belong to the
  `deep_filter` crate [UNVERIFIED from assigned files].
- Frame-size gate: construction fails with `"Unsupported DeepFilterNet frame
  size"` unless `model.hop_size == FRAME` (480)
  (`crates/desktop/src/audio/voice/suppression.rs:128`).
- Inference granularity: one call per pipeline frame, 480 samples at 48 kHz
  mono, with the input presented as an `ndarray` shape `(1, FRAME)` view and
  the output written into a `(1, FRAME)` mutable view over the same frame
  buffer (`crates/desktop/src/audio/voice/suppression.rs:157`,
  `crates/desktop/src/audio/voice/suppression.rs:159`,
  `crates/desktop/src/audio/voice/suppression.rs:163`). **No sample-rate
  conversion is performed by omamic code**: the 48 kHz mono frame is handed
  to the df-tract model directly. Any internal resampling, STFT framing or
  ERB processing is inside the external `deep_filter` crate
  [UNVERIFIED / AMBIGUOUS from assigned files] — the only in-repo facts are
  the `(1, 480)` shape, 1 channel, and the `hop_size == 480` gate.
- State handling: `active` starts as a clone of the constructed model
  (`crates/desktop/src/audio/voice/suppression.rs:132`); `reset` replaces
  `active` with a fresh clone of `pristine` and re-applies the attenuation
  limit (`crates/desktop/src/audio/voice/suppression.rs:194`). `set_level`
  mutates only `active` (`crates/desktop/src/audio/voice/suppression.rs:180`).
  `pristine` is never processed through, so reset does not depend on any
  state-restoration API.
- Thread placement: background only. `InlineProcessor::try_new` rejects
  DeepFilterNet with `"{algorithm:?} requires its worker"`
  (`crates/desktop/src/audio/voice/suppression.rs:219`). The stated reason is
  in-code at `crates/desktop/src/audio/voice/worker.rs:661`: "Tract owns
  thread-local inference state. Build and use it on this worker."
- Bypass conditions: none inside the denoiser itself. Bypass happens at the
  `Worker` level (Section 7.2 step 3) or by algorithm selection. If the
  model file is missing, `Processor::try_new` fails with
  `"DeepFilterNet model not installed"`
  (`crates/desktop/src/audio/voice/suppression.rs:118`) — handled by the
  availability downgrade at mic start (Section 7.1) or the `ApplyVoice`
  rejection. If the file exists but is corrupt, construction fails and the
  whole mic start fails — see Issues, HIGH #2.

**RNNoise (nnnoiseless).** `Processor::Rnnoise(Box<DenoiseState<'static>>)`
(`crates/desktop/src/audio/voice/suppression.rs:104`), dependency pinned at
`crates/desktop/Cargo.toml:22` (`nnnoiseless = "=0.5.2"`,
`default-features = false`).

- State init: `DenoiseState::new()` at construction
  (`crates/desktop/src/audio/voice/suppression.rs:116` background processor;
  `crates/desktop/src/audio/voice/suppression.rs:218` inline processor).
  Reset reconstructs the whole processor (`*self = Self::try_new(...)` at
  `crates/desktop/src/audio/voice/suppression.rs:202` for the background
  processor, `crates/desktop/src/audio/voice/suppression.rs:242` inline).
- Frame: the full 480-sample pipeline frame is passed in one
  `process_frame` call, with input scaled by `32768.0` and output divided by
  `32768.0` (`crates/desktop/src/audio/voice/suppression.rs:150`,
  `crates/desktop/src/audio/voice/suppression.rs:153`). 480 samples at
  48 kHz = 10 ms per call. No resampling is performed by omamic code.
- Returns the VAD probability from `process_frame`
  (`crates/desktop/src/audio/voice/suppression.rs:151`).
- Level has no effect: `Processor::set_level` matches `Rnnoise` with an
  empty arm (`crates/desktop/src/audio/voice/suppression.rs:184`) and
  `InlineProcessor::set_level` is an explicit no-op with the comment
  "RNNoise has no attenuation-limit API; it is the fixed-strength tier"
  (`crates/desktop/src/audio/voice/suppression.rs:238`).
- A second `DenoiseState` exists inside `Effects` (`vad_state`,
  `Box<DenoiseState<'static>>`, `crates/desktop/src/audio/voice/worker.rs:260`),
  created at `crates/desktop/src/audio/voice/worker.rs:300` and recreated on
  every `Effects::reset` (`crates/desktop/src/audio/voice/worker.rs:289`).
  It is used only for its VAD return value when the active denoiser is not
  RNNoise and the expander is enabled (Section 7.2 step 7); its denoised
  scratch output is discarded (`crates/desktop/src/audio/voice/worker.rs:346`).
  With DeepFilterNet selected, RNNoise therefore runs twice per frame: once
  (inside df-tract processing is separate) — concretely, the VAD RNNoise at
  `crates/desktop/src/audio/voice/worker.rs:347` is the only nnnoiseless
  call on the DFN path.

**None.** `Processor::None` returns VAD `0.0` and leaves samples untouched
(`crates/desktop/src/audio/voice/suppression.rs:147`); the test at
`crates/desktop/src/audio/voice/suppression.rs:838` asserts exact bypass
identity. `Suppression::None` with the default voice chain still runs
high-pass, VAD-RNNoise-driven expander and level stages (Section 7.4),
because those stages key off `VoiceChainConfig`, not off the suppression
algorithm (`crates/desktop/src/audio/voice/worker.rs:315`,
`crates/desktop/src/audio/voice/worker.rs:344`, `crates/desktop/src/audio/voice/worker.rs:278`).

### 7.4 Fixed stages: high-pass, EQ, expander, level

**High-pass.** One biquad at `HIGH_PASS_HZ = 80.0`
(`crates/desktop/src/audio/voice/worker.rs:24`), designed by
`Biquad::high_pass` with the W3C Audio EQ Cookbook RBJ formulas at 48 kHz,
Q = 1/√2 (`crates/desktop/src/audio/voice/worker.rs:195`,
`crates/desktop/src/audio/voice/worker.rs:191`). Applied per sample before
the denoiser when `voice_chain.high_pass` is set
(`crates/desktop/src/audio/voice/worker.rs:315`). Response pinned by test:
at 30 Hz better than −15 dB, at 80 Hz −3 dB ± 0.1 dB, at 300 Hz within
±0.1 dB (`crates/desktop/src/audio/voice/worker.rs:1414`).

**Biquad core.** Direct-Form-II-transposed structure with state `z[2]`
(`crates/desktop/src/audio/voice/worker.rs:177`): `y = b0·x + z0`;
`z0 = b1·x − a0·y + z1`; `z1 = b2·x − a1·y`; output cast to f32
(`crates/desktop/src/audio/voice/worker.rs:244`). Coefficients are normalised
by `a[0]` at design time (`crates/desktop/src/audio/voice/worker.rs:184`).
`omega(hz) = (cos(2π·hz/48000), sin(2π·hz/48000)/√2)`
(`crates/desktop/src/audio/voice/worker.rs:191`). All internal arithmetic
is f64; only the returned sample is f32 (`crates/desktop/src/audio/voice/worker.rs:249`).

**EQ.** Three bands from cached, derived parameters — coefficients are
recomputed from the integer dB settings whenever they change, never read
from a file. `equalizer([i8; 3])` returns
`[low_shelf(200 Hz, db[0]), peak(1200 Hz, db[1]), high_shelf(5000 Hz, db[2])]`
(`crates/desktop/src/audio/voice/worker.rs:265`). Shelf/peak designs are the
RBJ cookbook formulas with `A = 10^(db/40)` for shelf/peak gains
(`crates/desktop/src/audio/voice/worker.rs:202`,
`crates/desktop/src/audio/voice/worker.rs:210`,
`crates/desktop/src/audio/voice/worker.rs:227`). Wire bounds on `eq_db`
entries come from the protocol deserialiser (`bounds::gains`,
`crates/core/src/protocol.rs:327`); tests exercise −12..=+12 dB
(`crates/desktop/src/audio/voice/worker.rs:1386`). Transition behaviour:
`Effects::configure` recomputes `eq_target` and sets `settling = 2400`
samples (50 ms) only when `eq_db` changed
(`crates/desktop/src/audio/voice/worker.rs:274`). During settling, each
sample moves every `b` and `a` coefficient by `(goal − value)/settling`
with `settling` counting down per sample
(`crates/desktop/src/audio/voice/worker.rs:326`), so the coefficient step
grows as the ramp progresses and reaches the goal exactly when the counter
expires (at `settling == 1` the step is the full remaining difference).
Delay states `z` are explicitly retained across the ramp
(`crates/desktop/src/audio/voice/worker.rs:276` comment; the code never
zeroes `z` on this path). When settled and all gains are 0 dB, the filter
states are zeroed each frame and the filters are skipped
(`crates/desktop/src/audio/voice/worker.rs:322`) — a 0 dB RBJ peak/shelf is
already an identity filter, so this is a state hygiene measure, not a
coefficient bypass.

**Expander (voice gate).** `crates/desktop/src/audio/voice/worker.rs:125::Expander`.

- Floor: `EXPANDER_FLOOR = 0.1259` (−18 dB)
  (`crates/desktop/src/audio/voice/worker.rs:33`). Hold:
  `EXPANDER_HOLD_FRAMES = 12` frames = 120 ms
  (`crates/desktop/src/audio/voice/worker.rs:34`).
- Thresholds with hysteresis: open when `vad >= 0.55` (hold reloads to 12);
  close progressively when `vad <= 0.30` (hold decrements; gate closes when
  the counter reaches 0) (`crates/desktop/src/audio/voice/worker.rs:150`).
  For `0.30 < vad < 0.55` neither branch runs: an open gate stays open
  indefinitely and the hold counter does not decrement.
- One-frame lookahead delay: the current frame is stored and the *previous*
  frame is emitted scaled by the gain trajectory computed from the current
  frame's VAD (`crates/desktop/src/audio/voice/worker.rs:157`). The very
  first frame after construction/reset is emitted as silence
  (`crates/desktop/src/audio/voice/worker.rs:160`). This delay is the reason
  the `None` algorithm's registry delay is `FRAME` samples
  (`crates/desktop/src/audio/voice/suppression.rs:58`).
- Gain attack: `gain += (1 − gain) × (1/240)` per sample (≈5 ms time
  constant at 48 kHz) (`crates/desktop/src/audio/voice/worker.rs:168`).
  Gain release: multiply by `EXPANDER_FLOOR^(1/9600)` per sample and floor
  at `EXPANDER_FLOOR` — a 200 ms exponential settle to −18 dB
  (`crates/desktop/src/audio/voice/worker.rs:165`).
- Disabled: `process` resets itself to `Default` and returns `true`
  (open) with samples untouched — **no lookahead delay when disabled**
  (`crates/desktop/src/audio/voice/worker.rs:146`).

**Level (auto-level + compressor + limiter).**
`crates/desktop/src/audio/voice/worker.rs:41::Level`, constants at
`crates/desktop/src/audio/voice/worker.rs:22`:

- `LEVEL_RELEASE_FRAMES = (0.200 × 48000 / 480) as u16 = 20` frames = 200 ms
  (`crates/desktop/src/audio/voice/worker.rs:22`).
- Compressor threshold `−10.0` dB, ratio `2.5`, knee `6.0` dB
  (`crates/desktop/src/audio/voice/worker.rs:25`).
- Power-window coefficient `1/480` per sample (480-sample ≈ 10 ms one-pole
  time constant), attack `1/720` per sample (720 samples = 15 ms),
  release `1/7200` per sample (7200 samples = 150 ms)
  (`crates/desktop/src/audio/voice/worker.rs:30`). The block comment at
  `crates/desktop/src/audio/voice/worker.rs:28` says "5 ms attack"; the
  constant's own trailing comment says "15 ms" and the arithmetic
  (1/720 at 48 kHz) is 15 ms. See Issues, LOW #3.
- AGC law (`crates/desktop/src/audio/voice/worker.rs:60::Level::process`):
  frame RMS is computed in f32 (`crates/desktop/src/audio/voice/worker.rs:61`).
  "Speech" requires `automatic && rms > 0.001 && voiced`
  (`crates/desktop/src/audio/voice/worker.rs:62`). On speech, the target
  gain is `(−16 − 20·log10(rms))` dB clamped to `[0, 18]` dB — i.e. it aims
  for −16 dBFS RMS and can only boost, up to +18 dB — and `gain_db` moves
  toward it by at most `+0.03` dB/frame upward (3 dB/s at 100 fps) or
  `−0.12` dB/frame downward (12 dB/s)
  (`crates/desktop/src/audio/voice/worker.rs:65`). On non-speech automatic
  frames: `inactive_frames` increments; if `rms > 0.01` the gain may only
  decrease (clamp `(−0.12, 0.0)`) toward the same target formula
  (`crates/desktop/src/audio/voice/worker.rs:70`); after 20 inactive frames
  the gain additionally decays toward 0 by at most 0.06 dB/frame (6 dB/s)
  (`crates/desktop/src/audio/voice/worker.rs:74`). Both adjustments can apply
  in the same frame (the decrease step and then the release decay). With
  auto-leveling off, `gain_db` decays toward 0 by at most 0.3 dB/frame
  (`crates/desktop/src/audio/voice/worker.rs:78`).
- Compressor gain computer (`crates/desktop/src/audio/voice/worker.rs:106::compression`):
  `over = 10·log10(max(power, 1e−12)) − (−10 dB)`; below `−knee/2` the gain
  is 1.0; inside the 6 dB knee the reduction follows the standard soft-knee
  quadratic `slope·(over+3)²/(2·6)`; above the knee it is linear with
  `slope = 1 − 1/2.5 = 0.6`; result `10^(−reduction/20)`
  (`crates/desktop/src/audio/voice/worker.rs:107`).
- Per-sample application (`crates/desktop/src/audio/voice/worker.rs:83`):
  gain `10^(gain_db/20)` applied; power one-pole updated **per sample**
  against the gained signal; compressor target from the current power only
  when `automatic` is true, else target 1.0
  (`crates/desktop/src/audio/voice/worker.rs:86`); compressor state moves
  with the attack/release coefficient selected by direction
  (`crates/desktop/src/audio/voice/worker.rs:91`); then the **limiter**:
  ceiling `0.891` (−1 dBFS), `required = min(0.891 / max(|x|, 0.891), 1.0)`,
  limiter state drops instantly to `required` and recovers upward with
  coefficient `0.0002` per sample (≈104 ms time constant)
  (`crates/desktop/src/audio/voice/worker.rs:98`). The limiter runs even
  when auto-leveling is off (only the compressor target is forced to 1.0);
  it is instant-attack per sample including the current sample, so the
  emitted sample cannot exceed 0.891 in magnitude from this stage.
- The final `clamp(−1.0, 1.0)` in `Effects` (step 11 above) is therefore
  not the binding ceiling on the normal path; the binding ceiling is the
  limiter's 0.891.

There is no separate standalone gain stage, dynamics processor or loudness
normaliser in the chain beyond the elements above. No dither, no DC blocker
other than the optional 80 Hz high-pass, and no sample-rate conversion exist
in `Effects`.

### 7.5 DPDFNet — parked variant [DEAD CODE]

`Suppression::DpdfNet` remains on the wire enum
(`crates/core/src/protocol.rs:374`) and a complete implementation exists:
`Processor::DpdfNet(Box<DpdfNet>)`
(`crates/desktop/src/audio/voice/suppression.rs:110`), constructed only when
`Suppression::DpdfNet` is requested
(`crates/desktop/src/audio/voice/suppression.rs:137`). It is **not** in
`ALGORITHMS` (`crates/desktop/src/audio/voice/suppression.rs:53`), so
`algorithm(DpdfNet)` returns `None` (asserted at
`crates/desktop/src/audio/voice/suppression.rs:815`),
`available_suppression()` excludes it
(`crates/desktop/src/audio/voice/suppression.rs:94`), mic start downgrades
it to `None` (`crates/desktop/src/stream.rs:592`), and `ApplyVoice` rejects
it as unsupported (`crates/desktop/src/stream.rs:719`). The in-code reason
is at `crates/desktop/src/audio/voice/suppression.rs:73`: Tract's
bidirectional-GRU lowering diverges from ONNX Runtime inside the full
48 kHz graph.

For completeness, the parked implementation's parameters: model file
`dpdfnet_baseline.onnx` (`crates/desktop/src/audio/voice/suppression.rs:10`);
profile read from ONNX metadata (`sample_rate`, `hop_length`, `n_fft`,
`freq_bins`, `state_size`, `erb_norm_init`, `spec_norm_init`) at
`crates/desktop/src/audio/voice/suppression.rs:290`; exactly two profiles
accepted — 16 kHz (hop 160, FFT 320, 161 bins) behind FIR resamplers, or
48 kHz (hop 480, FFT 960, 481 bins) native
(`crates/desktop/src/audio/voice/suppression.rs:296`). Compile-time assert
`FRAME == 480` at `crates/desktop/src/audio/voice/suppression.rs:251`.
Downsampler: 96-tap Kaiser-windowed sinc decimation by 3, cutoff factor
0.30, Kaiser β = 9.0, normalised to unit DC gain
(`crates/desktop/src/audio/voice/suppression.rs:542`,
`crates/desktop/src/audio/voice/suppression.rs:549`). Upsampler: 3-phase,
17 taps per phase, Kaiser β = 9.0, cutoff factor 0.92, normalised per phase
(`crates/desktop/src/audio/voice/suppression.rs:580`,
`crates/desktop/src/audio/voice/suppression.rs:588`). Spectral attenuation
limiting floors each bin at `10^(−atten_db/20)` of its noisy magnitude
(`crates/desktop/src/audio/voice/suppression.rs:489::limit_attenuation`),
skipped entirely when the floor is ≤ 1e−4 (atten ≳ 80 dB).
`set_level` for DPDFNet only stores `atten_db`
(`crates/desktop/src/audio/voice/suppression.rs:369`).

Per-frame allocations inside `DpdfNet::process` (background thread only):
a `Vec<Complex<f32>>` spectrum built by collect
(`crates/desktop/src/audio/voice/suppression.rs:405`), a
`Vec::with_capacity(bins*2)` spec vector filled by push
(`crates/desktop/src/audio/voice/suppression.rs:412`), two
`Tensor::from_shape` constructions (`crates/desktop/src/audio/voice/suppression.rs:418`,
`crates/desktop/src/audio/voice/suppression.rs:420`), an `enhanced.to_vec()`
copy (`crates/desktop/src/audio/voice/suppression.rs:447`), a
`vec![Complex; fft]` time spectrum (`crates/desktop/src/audio/voice/suppression.rs:450`),
and `plan_fft_forward`/`plan_fft_inverse` calls per frame
(`crates/desktop/src/audio/voice/suppression.rs:409`,
`crates/desktop/src/audio/voice/suppression.rs:461`; planner caching
behaviour is rustfft-internal [UNVERIFIED from assigned files]). Because
the variant is unreachable through both settings entry points named above,
these costs are currently dead; they become live only if someone registers
the algorithm in `ALGORITHMS` or calls `Processor::try_new` directly.

### 7.6 Worker threading, deadlines and history

Two engines (`crates/desktop/src/audio/voice/worker.rs:530::Engine`):

- **Inline** (`Box<InlinePipeline>`): runs on the streaming-loop task inside
  `fill_mic`. Used for `None` and `Rnnoise`
  (`crates/desktop/src/audio/voice/suppression.rs:86::is_background` false).
  Deadline behaviour: `process_inline` timestamps entry, handles
  generation/history resets, then checks `at.elapsed() > 20 ms` **before**
  calling `pipeline.process` (`crates/desktop/src/audio/voice/worker.rs:856`).
  The check therefore measures reset+bookkeeping time, not inference time;
  the inference itself is uninterruptible synchronous code on the tokio
  task. The surrounding `fill_mic` 40 ms timeout
  (`crates/desktop/src/stream.rs:837`) is the only bound on the whole fill,
  and as an async timeout it can only fire at await points — for the inline
  engine the first await after the process call is the next loop iteration's
  work, so an overrun is detected late or not at all within that frame.
- **Background** (`Background` struct,
  `crates/desktop/src/audio/voice/worker.rs:514`): one `omamic-voice`
  thread created in `warm_background`
  (`crates/desktop/src/audio/voice/worker.rs:659`), with rtrb job/reply
  rings of 8 (`crates/desktop/src/audio/voice/worker.rs:512::VOICE_RING`,
  `crates/desktop/src/audio/voice/worker.rs:650`). The thread builds its own
  current-thread tokio runtime (`crates/desktop/src/audio/voice/worker.rs:671`),
  builds the pipeline on that thread via a sync-channel handshake
  (`crates/desktop/src/audio/voice/worker.rs:658`, received at
  `crates/desktop/src/audio/voice/worker.rs:720`), then loops: drain all
  queued jobs, skip jobs whose generation no longer matches the shared
  `desired_generation` atomic (`crates/desktop/src/audio/voice/worker.rs:695`),
  answer each remaining job, push the reply; if the reply ring is full the
  reply is dropped (`crates/desktop/src/audio/voice/worker.rs:703`). The
  caller side (`crates/desktop/src/audio/voice/worker.rs:864::Worker::process_background`)
  pushes one job, signals the wake, and polls the reply ring with a wake
  listener under a **20 ms deadline** from the push
  (`crates/desktop/src/audio/voice/worker.rs:894`); on expiry it returns
  `Err("Voice processing deadline missed")`
  (`crates/desktop/src/audio/voice/worker.rs:913`), which the caller turns
  into dry bypass + backoff (Section 7.2). A dead worker thread is detected
  via `alive()` polling inside the same loop
  (`crates/desktop/src/audio/voice/worker.rs:902`). Because the caller
  awaits each reply before sending the next job, at most one job is ever
  outstanding per worker in normal operation, independent of the ring size
  of 8.
- `Voice::answer` (`crates/desktop/src/audio/voice/worker.rs:489`) applies
  generation resets and the 20 ms job-age check:
  `if job.at.elapsed() > 20 ms { Err }` at
  `crates/desktop/src/audio/voice/worker.rs:503`, evaluated **after** a
  possible `pipeline.reset` (which for DeepFilterNet is a pristine-model
  clone, `crates/desktop/src/audio/voice/suppression.rs:194`) and before
  `configure`+`process` (`crates/desktop/src/audio/voice/worker.rs:506`).
  The job's `at` stamp is taken by the caller before the ring push
  (`crates/desktop/src/audio/voice/worker.rs:865`), so wake latency, reset
  time and inference time all count against the same 20 ms budget that the
  caller independently enforces.
- History warm-up: `Worker::warm` replays up to 20 retained dry frames
  (200 ms) through the new pipeline before it goes live
  (`crates/desktop/src/audio/voice/worker.rs:613` inline,
  `crates/desktop/src/audio/voice/worker.rs:472` background `Voice::warm`),
  then restores the previous `gain_db`/`limiter`
  (`crates/desktop/src/audio/voice/worker.rs:616`). The history replay is
  skipped as stale if more than 20 ms pass between warm-up and the first
  real job: both engines then reset the pipeline but keep the level
  (`crates/desktop/src/audio/voice/worker.rs:490`,
  `crates/desktop/src/audio/voice/worker.rs:838`). `remember` keeps the
  newest 20 dry input frames in a `VecDeque`
  (`crates/desktop/src/audio/voice/worker.rs:942`); it runs on the decode
  task once per frame. `history()` clones the deque
  (`crates/desktop/src/audio/voice/worker.rs:596`) — 20 × 480 f32 = 9600
  floats copied on settings-change and restart paths only, which run on
  blocking threads (`crates/desktop/src/stream.rs:726`,
  `crates/desktop/src/audio/voice/worker.rs:809`).
- Drop: `Worker` drop signals stop and joins the background thread
  (`crates/desktop/src/audio/voice/worker.rs:949`). The streaming loop
  retires workers via `spawn_blocking(drop)` and never drops one on the
  runtime thread (`crates/desktop/src/stream.rs:117::retire`,
  `crates/desktop/src/stream.rs:167`).

Allocation/lock audit for the voice path:

- No heap allocation per frame in the inline path or in `Effects` for
  None/RNNoise/DFN: all scratch is stack arrays (`[f32; FRAME]` copies at
  `crates/desktop/src/audio/voice/worker.rs:320`,
  `crates/desktop/src/audio/voice/worker.rs:346`;
  `samples.map(...)` at `crates/desktop/src/audio/voice/suppression.rs:150`).
  `Box::new` occurs only at construction
  (`crates/desktop/src/audio/voice/suppression.rs:132`,
  `crates/desktop/src/audio/voice/worker.rs:260`).
  `format!` string construction occurs only on error paths in
  `suppression.rs` (e.g. `crates/desktop/src/audio/voice/suppression.rs:164`,
  `crates/desktop/src/audio/voice/suppression.rs:220`) — these allocate only
  when an error is already being returned.
- `Reply` is `Clone` and is cloned per background job
  (`crates/desktop/src/audio/voice/worker.rs:698`,
  `crates/desktop/src/audio/voice/worker.rs:703`): the clone copies the
  480-sample array and the `Level` struct by value; no heap copy.
- Internal allocations of the external `deep_filter`/tract inference
  (`crates/desktop/src/audio/voice/suppression.rs:163::Processor::process`)
  and of nnnoiseless `process_frame` are [UNVERIFIED / AMBIGUOUS] from the
  assigned files; no allocation is visible in omamic code around those
  calls.
- No mutex is taken anywhere in `worker.rs` or `suppression.rs`. Cross-thread
  synchronisation is atomics (`desired_generation`, `stop`) plus the two
  rtrb rings and the wake pair. The only `Mutex` in the assigned audio files
  is the tone fixture's (Section 5.1), which is not on any realtime callback.
- `Instant::now()` / `elapsed()` calls on the voice path:
  `crates/desktop/src/audio/voice/worker.rs:503`, `crates/desktop/src/audio/voice/worker.rs:836`,
  `crates/desktop/src/audio/voice/worker.rs:856`, `crates/desktop/src/audio/voice/worker.rs:865`,
  `crates/desktop/src/audio/voice/worker.rs:894`, `crates/desktop/src/audio/voice/worker.rs:905`
  — clock reads are vDSO-strength on Linux/Android and are not allocations
  or locks, but they are per-frame syscalls whose cost is unmeasured in
  this repo beyond the audit harness (Section 8).

### 7.7 Failure behaviour summary

- Model file absent at mic start → suppression downgraded to `None`, mic
  starts with the fixed chain only (`crates/desktop/src/stream.rs:592`).
- Model file present but unreadable/corrupt, or `hop_size != 480` → worker
  construction error → mic start rejected with `Code::Invalid`, no fallback
  (`crates/desktop/src/stream.rs:287::Streaming::mic_ready`,
  `crates/desktop/src/audio/voice/suppression.rs:118`,
  `crates/desktop/src/audio/voice/suppression.rs:128`); see Issues, HIGH #2.
- Runtime inference error, deadline miss, worker death or invalid PCM →
  current frame restored dry, worker disabled, exponential backoff
  2 s…32 s, automatic retry on the same loaded thread if it is alive
  (`crates/desktop/src/audio/voice/worker.rs:823`,
  `crates/desktop/src/audio/voice/worker.rs:799`,
  `crates/desktop/src/audio/voice/worker.rs:938`). While disabled, audio is
  the raw decoded mic signal — high-pass, EQ, expander and level are all
  bypassed, not merely the denoiser.
- Invalid input samples (`|x| > 16` or non-finite) at `Worker::process` →
  one silent frame + reset, no disable
  (`crates/desktop/src/audio/voice/worker.rs:776`).
- Invalid samples inside `Effects` (possible only via direct `Pipeline`
  use, since `Worker` pre-validates) → `Err`, handled as bypass by the
  caller (`crates/desktop/src/audio/voice/worker.rs:308`).

## 8. Phone-side glue in Rust — `crates/phone/src/audio.rs`

### 8.1 `GainLimiter`

`crates/phone/src/audio.rs:46::GainLimiter { gain, limiter }`, constructed
with `limiter = 1.0` (`crates/phone/src/audio.rs:51`).
`process::<CHANNELS>(samples, target)` (`crates/phone/src/audio.rs:54`):

- Iterates `samples.as_chunks_mut::<CHANNELS>()` — a trailing remainder
  smaller than one channel-frame is left completely untouched
  (`crates/phone/src/audio.rs:55`). Both call sites pass exact multiples
  (480 mono, 240 stereo samples), so the remainder path is unreachable from
  current callers.
- Per frame, `gain` slews toward `target` by at most `±1/480` (≈0.002083),
  i.e. a full 0→2 swing takes at least 480 frames = 10 ms at 48 kHz
  (`crates/phone/src/audio.rs:56`). Unlike `Level` in the desktop chain,
  this slew is clamped as an absolute delta, not a one-pole.
- Per sample: non-finite → `0.0`, finite → `sample × gain`
  (`crates/phone/src/audio.rs:59`). Peak is tracked across the frame's
  channels after gain (`crates/phone/src/audio.rs:64`).
- Limiter: ceiling `0.95`, `required = min(0.95 / max(peak, 0.95), 1.0)`,
  state drops instantly to `required`, recovers with coefficient `0.0002`
  per channel-frame (≈104 ms time constant at 48 kHz)
  (`crates/phone/src/audio.rs:66`).
- No compress­ion, no AGC law and no lookahead exist in this type. The
  desktop twin differs: ceiling 0.891, recovery coefficient also 0.0002 but
  per *sample* (`crates/desktop/src/audio/voice/worker.rs:98`), plus
  compressor and AGC around it.

Uses: microphone path with fixed target `1.0`
(`crates/phone/src/engine.rs:615`); playback path with the user playback
gain (`crates/phone/src/audio.rs:398`, gain loaded from an atomic bit pattern
at `crates/phone/src/audio.rs:381`, stored by
`crates/phone/src/audio.rs:235::Audio::set_playback_gain`). The engine
validates the user gain to finite `[0.0, 2.0]` before storing it
(`crates/phone/src/engine.rs:76` range): `!is_finite || !(0.0..=2.0)` is
rejected at `crates/phone/src/engine.rs:77`. `Audio::set_playback_gain`
itself performs no validation — it stores `gain.to_bits()` unconditionally
(`crates/phone/src/audio.rs:236`).

Defect-relevant detail: if `target` were NaN, `gain` would become NaN via
`crates/phone/src/audio.rs:56` (f32 `clamp` with a NaN delta returns NaN in
Rust semantics as implemented by `f32::clamp` — the exact propagation is
[UNVERIFIED] against the standard library version, but the subsequent
`× gain` at `crates/phone/src/audio.rs:60` is applied to finite samples
without a post-multiplication finite check, and `peak.max(0.95)` at
`crates/phone/src/audio.rs:66` uses `f32::max`, which discards a NaN operand
in favour of the other operand). Reachability requires bypassing the engine
validation at `crates/phone/src/engine.rs:77`; logged as LOW #6.

### 8.2 Bridge rings and callback contracts

`Bridge::try_new` (`crates/phone/src/audio.rs:127`) creates all five rings
listed in Section 2.3 plus the `Wake`, the `origin` instant, the `active`
flag, the gain bits and the telemetry atomics
(`crates/phone/src/audio.rs:148`). `Audio::open`
(`crates/phone/src/audio.rs:202`) boxes the bridge, takes a raw pointer to it
for the device, and opens the platform device; the bridge address is stable
(heap-boxed) and the device is dropped before the bridge (field order at
`crates/phone/src/audio.rs:194`, with the comment at
`crates/phone/src/audio.rs:195`). `unsafe impl Send/Sync for Bridge` are
asserted at `crates/phone/src/audio.rs:294` through
`crates/phone/src/audio.rs:299` with the hygiene comments there; the mutable
`Capture`/`Render` fields are reached through `UnsafeCell`
(`crates/phone/src/audio.rs:89`) and the safety argument is callback
serialisation per direction (comment at `crates/phone/src/audio.rs:320`).

Render callback specifics beyond Section 2.2:

- Install drain loop (`crates/phone/src/audio.rs:373`): for each pending
  install, the old receiver is retired with `let _ = r.retired.push(old);`
  (`crates/phone/src/audio.rs:375`). `rtrb` push returns the value back in
  the error case; discarding it drops the `Box<Receiver>` — see Issues,
  HIGH #4.
- `receiver.set_render_quantum(frames as usize)` runs on every callback
  before packet push (`crates/phone/src/audio.rs:384`).
- Packet push errors are discarded (`crates/phone/src/audio.rs:386`).
- `pcm` staging and `offset` persist across callbacks
  (`crates/phone/src/audio.rs:83`), so a callback whose frame count is not a
  multiple of 120 continues a partially consumed CHUNK from the previous
  callback; `offset` resets to `CHUNK` on receiver install
  (`crates/phone/src/audio.rs:378`) forcing a fresh render.
- Telemetry stores use `Ordering::Relaxed` throughout
  (`crates/phone/src/audio.rs:408`).

Capture callback specifics beyond Section 2.1:

- `frames <= 0` or inactive → return immediately
  (`crates/phone/src/audio.rs:336`).
- Input slice is constructed from raw parts with the device-supplied frame
  count (`crates/phone/src/audio.rs:340`); trust in that length is delegated
  to the device contract (comment at `crates/phone/src/audio.rs:339`).
- `Ends::capture` pops the block descriptor **before** popping its samples
  (`crates/phone/src/audio.rs:112`). If the sample pop fails, the block —
  including its `gap` flag — is lost and `None` is returned
  (`crates/phone/src/audio.rs:120`); see Issues, LOW #2.

### 8.3 Echo hazard

No acoustic echo cancellation, echo suppression or listen-back/mic
cross-gating exists in any assigned Rust file: a search for
echo/AEC/feedback mechanisms across `crates/desktop/src/audio/`,
`crates/phone/src/audio.rs`, `crates/phone/src/engine.rs` and
`crates/core/src/` finds only the PipeWire node-exclusion helper at
`crates/desktop/src/audio/pipewire/capture.rs:24::ours`, which prevents the
*desktop* from capturing omamic's own virtual-mic nodes — it does not
address acoustic pickup. The phone can open microphone and playback
simultaneously on one duplex device (`crates/phone/src/audio.rs:202::Audio::open`
takes independent `mic`/`playback` booleans; the engine opens both together
when both directions are enabled, `crates/phone/src/engine.rs:1001` range).
With the phone speaker playing listen-back audio while the phone microphone
is live, the microphone signal sent to the PC contains the loudspeaker
output, and if a PC application routes the virtual microphone back to the
captured PC output, a feedback loop forms. Mitigation, if any, would come
from the Android audio source preset: the engine prefers source `9` when
raw capture is reported supported, else `6`
(`crates/phone/src/engine.rs:87::capture_source`), and accepts user sources
`[0, 1, 5, 6, 7, 9, 10]` (`crates/phone/src/engine.rs:59::is_capture_source`);
source selection is passed to Oboe as the input preset
(`crates/phone/src/android/oboe_adapter.cpp:117`). Android preset
semantics (any built-in AEC/NS behaviour per preset) are platform facts
[UNVERIFIED from assigned files] and are not referenced by any Rust code.
Hardware/OS echo handling is therefore the only barrier, and the code offers
no interlock preventing simultaneous speaker listen-back and live microphone
capture. See Issues, HIGH #1.

## 9. Panic / unwrap audit (assigned files, non-test code)

- `crates/core/src/media/codec.rs:34` — `.expect("two bytes")` on a 2-byte
  slice whose length is guaranteed by the check at
  `crates/core/src/media/codec.rs:30`. Cannot fire.
- `crates/core/src/media/codec.rs:142` — `.expect("checked above")` guarded
  by the `is_some_and` at `crates/core/src/media/codec.rs:129` in the same
  single-threaded function. Cannot fire.
- `crates/desktop/src/audio/tone.rs:26`, `:30`, `:42`, `:60`, `:68` — mutex
  `.unwrap()`s discussed in Section 5.1; panic requires poisoning by a
  panicking lock holder.
- `crates/desktop/src/audio/mic.rs:70` — `unwrap_or_default()` on
  `duration_since`; cannot panic.
- No other `unwrap`/`expect`/`panic!` exists in non-test code of
  `pcm.rs`, `codec.rs`, `receiver.rs`, `worker.rs`, `suppression.rs`,
  `phone/src/audio.rs` or the assigned desktop audio files (verified by
  grep over those files; all remaining matches are inside `#[cfg(test)]`
  modules).
- Indexing on audio paths is bounds-safe by construction: receiver slot
  index `sequence % SLOTS` (`crates/core/src/media/receiver.rs:164`),
  staging slice guarded at `crates/core/src/media/receiver.rs:382`, phone
  render slice guarded by the CHUNK-offset invariant
  (`crates/phone/src/audio.rs:391`), DPDFNet FIR indexing bounded by the
  two accepted profiles (`crates/desktop/src/audio/voice/suppression.rs:565`,
  `crates/desktop/src/audio/voice/suppression.rs:606`) [dead code, Section 7.5].

## 10. `crates/desktop/src/audio/voice/audit.rs` — what it is and is not

`audit` is compiled only under `#[cfg(test)]`
(`crates/desktop/src/audio/voice.rs:1`). It measures nothing in production
and triggers nothing at runtime; it is an offline test harness. Contents:

- `speech()` loads `crates/desktop/tests/fixtures/speech.pcm` via
  `include_bytes!`, decodes i16 LE, divides by 32768
  (`crates/desktop/src/audio/voice/audit.rs:11`). Paths are relative to the
  `voice/` directory (`../../../tests/fixtures/speech.pcm`).
- `signals()` synthesises scenarios from the clean speech: 1 s (48000
  samples) of leading silence always; `quiet` scales clean speech by 0.1;
  `noise`/`quiet` add LCG noise (seed 73, multiplier 1664525, increment
  1013904223) at amplitude 0.025 to every input sample; `impulses` adds
  noise × 0.2 for the first 48 samples of every 12000 (250 ms);
  `room` adds a 2400-sample-delayed (50 ms) echo tap at gain 0.4
  (`crates/desktop/src/audio/voice/audit.rs:43`).
- `process()` runs a `Pipeline` frame by frame, asserting every output
  sample is finite and `|x| <= 1.0` after every frame
  (`crates/desktop/src/audio/voice/audit.rs:77`), and collects per-frame
  processing times in ms, sorted (`crates/desktop/src/audio/voice/audit.rs:76`).
- The ignored matrix test `speech_quality_matrix`
  (`#[ignore = "offline WAV and timing audit; run --release --ignored --nocapture"]`,
  `crates/desktop/src/audio/voice/audit.rs:84`) writes input/clean/output
  WAVs (48 kHz mono i16, header at `crates/desktop/src/audio/voice/audit.rs:17`)
  and a `report.json` to `$OMAMIC_AUDIT_DIR` or `../../target/audio-audit`
  (`crates/desktop/src/audio/voice/audit.rs:87`). For each scenario ×
  algorithm (plus a DFN Light level) × auto-leveling on/off it reports
  `delay_samples` from the registry, input/output SNR in dB (scored against
  the clean signal passed through the 80 Hz high-pass when the chain is
  enabled, `crates/desktop/src/audio/voice/audit.rs:121`), and p50/p99/max
  frame times plus a count of frames over 10 ms
  (`crates/desktop/src/audio/voice/audit.rs:128`). **No threshold is
  asserted on SNR or on timing** — `over_10ms` is counted and reported, not
  gated; the only hard assertions are finiteness/bounds per frame.
  `OMAMIC_AUDIT_SCENARIO` filters scenarios by exact name
  (`crates/desktop/src/audio/voice/audit.rs:94`).
- Non-ignored tests: `every_voice_combination_accepts_real_speech_and_resets_cleanly`
  covers only `None` and `Rnnoise` — despite the name it does not cover
  DFN or DPDFNet (`crates/desktop/src/audio/voice/audit.rs:145`). It asserts
  finiteness/`|x| <= 1.0` for 100 frames and absolute output `< 1e−6` for one
  silent frame after reset (`crates/desktop/src/audio/voice/audit.rs:164`).
  The DFN test (`crates/desktop/src/audio/voice/audit.rs:169`) and DPDFNet
  test (`crates/desktop/src/audio/voice/audit.rs:196`) return silently
  (`return`) when the pipeline cannot be constructed — i.e. when the model
  is absent — so on a machine without the model files these tests pass
  having tested nothing.
- The ignored parameter-comparison test
  `compare_deepfilter_attenuation_on_speech`
  (`crates/desktop/src/audio/voice/audit.rs:217`) scores DFN at attenuation
  limits 24 dB and 100 dB with alignment delay `3 * FRAME`
  (`crates/desktop/src/audio/voice/audit.rs:244`), while the registry value
  used by the matrix test for DFN is `4 * FRAME`
  (`crates/desktop/src/audio/voice/suppression.rs:70`). The two scoring
  delays disagree; see Issues, LOW #4.

## 11. Interface surfaces owned by neighbouring subagents (audio endpoints only)

- `crates/desktop/src/server.rs:55::Ports` carries `mic: PcmProducer`,
  `demand: rtrb::Consumer<Demand>`, `capture: Option<CaptureRoute>`,
  `reset: Arc<AtomicBool>` and `voice: VoiceSettings`
  (`crates/desktop/src/server.rs:56`). `CaptureRoute` is
  `{ samples: rtrb::Consumer<Captured>, fault: Arc<AtomicBool>, resolved }`
  (`crates/desktop/src/server.rs:49`). `Demand` is
  `{ frames: usize, at: Instant, reset: bool }`
  (`crates/desktop/src/server.rs:38`).
- Backend entry points feeding Section 2: `crates/desktop/src/audio/pipewire/mod.rs:22::run`,
  `crates/desktop/src/audio/pulse/mod.rs:360::run`,
  `crates/desktop/src/audio/wasapi/mod.rs:478::run`, dispatched by
  `crates/desktop/src/audio/mod.rs:33::run` with Pulse preferred on Linux
  when it serves audio and the tone is off
  (`crates/desktop/src/audio/mod.rs:41`).
- `crates/desktop/src/stream.rs:125::prepare_encoder` constructs Opus
  encoders on blocking threads; `crates/desktop/src/stream.rs:794`
  (`datagram`), `:819` (`fill_demand`), `:854` (`send_capture`) and `:939`
  (`fill_mic`) are the four audio endpoints used above.

## Issues & Risks Found

- **[HIGH] No AEC or interlock guards listen-back echo into the live microphone** (`crates/phone/src/audio.rs:333::omamic_capture`)
  - **Severity:** HIGH
  - **What happens:** The capture callback at `crates/phone/src/audio.rs:333` forwards every microphone sample to the encoder with no reference to the simultaneously rendered listen-back signal, and no AEC, suppression or gating code exists in any assigned Rust file (Section 8.3). Duplex operation is a normal configuration: `Audio::open` accepts independent mic/playback flags (`crates/phone/src/audio.rs:202`) and the engine opens both at once (`crates/phone/src/engine.rs:1001` range). The engine's preferred capture sources are raw preset 9 when supported, else 6 (`crates/phone/src/engine.rs:87`), passed to Oboe as the input preset (`crates/phone/src/android/oboe_adapter.cpp:117`); preset-dependent platform AEC behaviour is not referenced or verified by any Rust code.
  - **Trigger / Impact:** User enables microphone and listen-back together with the phone speaker audible to its own microphone (not headphones). PC output played through listen-back is picked up by the phone mic, encoded, and delivered to the PC virtual microphone; if any PC application routes that virtual mic back into the captured PC output, the loop sustains itself as feedback howl or repeated echo, and PC audio is additionally leaked into every call using the virtual mic.

- **[HIGH] Corrupt DeepFilterNet model file rejects microphone start with no fallback** (`crates/desktop/src/stream.rs:599::Streaming::start`)
  - **Severity:** HIGH
  - **What happens:** Availability at mic start checks only that the model file exists (`available_suppression` filters on `locate().is_some()`, `crates/desktop/src/audio/voice/suppression.rs:94`, and the finder checks `path.is_file()` at `crates/desktop/src/audio/voice/suppression.rs:36`). A file that exists but is truncated or corrupt passes this check, then `Worker::try_new` → `Processor::try_new` fails inside `DfParams::new` (`crates/desktop/src/audio/voice/suppression.rs:119`) or `DfTract::new` (`crates/desktop/src/audio/voice/suppression.rs:121`), the blocking preparation task returns `Err`, and `mic_ready` answers the phone with `Code::Invalid` without starting the microphone (`crates/desktop/src/stream.rs:287`). The downgrade-to-`None` path at `crates/desktop/src/stream.rs:592` is unreachable in this failure mode because the file-exists check already passed.
  - **Trigger / Impact:** Partial download, disk corruption or an incompatible model archive left at any of the searched paths (`crates/desktop/src/audio/voice/suppression.rs:27`). The microphone direction is refused outright until the file is removed by hand, even though `None` or `Rnnoise` would work; the phone sees a generic invalid-configuration refusal.

- **[HIGH] A >40 ms stall in `fill_mic` terminates the whole streaming session** (`crates/desktop/src/stream.rs:837::Streaming::fill_demand`)
  - **Severity:** HIGH
  - **What happens:** `fill_demand` wraps `fill_mic` in `tokio::time::timeout(Duration::from_millis(40), ...)` and propagates with `??` (`crates/desktop/src/stream.rs:837`). The transport `Result` is `Box<dyn Error>` (`crates/core/src/transport.rs:14` type alias, by grep), so a timeout `Elapsed` becomes a fatal error returned through `audio_ready` (`crates/desktop/src/stream.rs:815`) into the serve loop's `ready?` (`crates/desktop/src/stream.rs:239`), ending `serve` and the session. This is inconsistent with the voice worker's own philosophy, where a 20 ms miss degrades to dry bypass (`crates/desktop/src/audio/voice/worker.rs:823`). For the inline engine the timeout additionally cannot fire during synchronous DSP execution because it is only polled at await points, so the detection point is after the fact and still fatal.
  - **Trigger / Impact:** Any scheduling stall, page fault, GC-free but CPU-contended period or slow reset that keeps one `fill_mic` call from completing within 40 ms of wall time tears down both audio directions and the control session, forcing the phone through a full reconnect instead of skipping one 10 ms frame.

- **[HIGH] Retired `Receiver` can be freed on the phone realtime render thread** (`crates/phone/src/audio.rs:373::omamic_render`)
  - **Severity:** HIGH
  - **What happens:** The install-drain loop replaces the receiver and pushes the old one to the 4-slot retired ring with `let _ = r.retired.push(old);` (`crates/phone/src/audio.rs:375`). On failure `rtrb` returns the value in the error, and discarding that temporary drops the `Box<Receiver>` on the spot — deallocating 16 fixed 1080-byte slots, the rubato ASRC state tables and the Opus decoder state inside the render callback. This directly contradicts the design contract stated at `crates/phone/src/audio.rs:75` ("nothing is allocated or freed on the realtime thread") and at `crates/phone/src/audio.rs:320`.
  - **Trigger / Impact:** More than four receiver installs occur while the engine task is starved of the chance to drain the retired ring via `collect()` (`crates/phone/src/audio.rs:266`, called from `listen` at `crates/phone/src/audio.rs:245` and from engine handoffs). Receiver teardown on the audio thread can overrun the callback deadline (freeing external C state is unbounded time), causing a dropout or glitch burst on the output stream.

- **[HIGH] Receiver push/render errors are silently discarded at both endpoints** (`crates/phone/src/audio.rs:386::omamic_render`)
  - **Severity:** HIGH
  - **What happens:** Phone render pushes every queued packet with `let _ = receiver.push(...)` (`crates/phone/src/audio.rs:386`) and turns any `receiver.render` error into a zeroed 120-frame chunk with no counter (`crates/phone/src/audio.rs:396`, zeroing at `crates/phone/src/audio.rs:400`). The desktop twin discards push errors the same way (`crates/desktop/src/stream.rs:794`). Rejected packets include timestamp discontinuities (`crates/core/src/media/receiver.rs:178`) and any packet whose header fails validation (`crates/core/src/protocol.rs:121`); the rejection also skips the `latest_timestamp`/anchor/staleness updates that a successful push performs (`crates/core/src/media/receiver.rs:208`, `crates/core/src/media/receiver.rs:211`, `crates/core/src/media/receiver.rs:182`). No telemetry counter (`late`/`concealed`/`resets`) records these rejections.
  - **Trigger / Impact:** A sender restart that reuses the epoch with a rebased timestamp, or any packet corruption that passes QUIC CRC but breaks timestamp continuity, produces a run of discarded packets. Playout continues on PLC/silence with no observable signal in `ListeningStats` (`crates/phone/src/audio.rs:269`) or desktop logs, making the failure indistinguishable from network loss during diagnosis; repeated `"ASRC capacity"` errors (`crates/core/src/media/receiver.rs:382`) likewise present only as coincidentally silent chunks.

- **[MEDIUM] Jitter adaptation is quantised to ≥4 s cycles with a −10 ms per-cycle cap on delay growth** (`crates/core/src/media/receiver.rs:263::Receiver::evaluate`)
  - **Severity:** MEDIUM
  - **What happens:** Slack is evaluated over 2 s windows and an adjustment requires two complete windows (`crates/core/src/media/receiver.rs:271`, `crates/core/src/media/receiver.rs:280`). While `adjust != 0` every `evaluate` call restarts the window (`crates/core/src/media/receiver.rs:264`), discarding slack gathered during the adjustment, so successive slow adjustments are separated by at least 4 s plus the adjustment duration. Negative surplus (buffer too shallow, delay must grow) is capped at `adjust = −10 ms` per cycle (`crates/core/src/media/receiver.rs:300`) and then applied at the 0.5% ASRC stretch (Section 6.4), i.e. 10 ms of added delay needs 2 s of audio. Moving the other way, the instant-skip path only engages at ≥40 ms surplus (`crates/core/src/media/receiver.rs:287`). Between these thresholds the buffer depth is controlled solely by the stretch.
  - **Trigger / Impact:** A step change in network delay or a route/capture restart that shifts arrival times by, for example, 30 ms leaves surplus in the slow band: the receiver spends ≥6 s (one 4 s evaluation cycle plus stretch time, repeated per 10 ms increment) audibly under-buffered (PLC frames) or over-buffered (extra latency) before converging, and `buffer_ms` during that period reports the EMA of a moving target rather than the settled depth.

- **[MEDIUM] Voice 20 ms deadline is checked after the expensive reset, so reset frames are counted as misses** (`crates/desktop/src/audio/voice/worker.rs:503::Voice::answer`)
  - **Severity:** MEDIUM
  - **What happens:** `Voice::answer` first performs any generation/obsolete-history reset — for DeepFilterNet that is a full pristine-model clone (`crates/desktop/src/audio/voice/suppression.rs:194`) — and only then checks `job.at.elapsed() > 20 ms` (`crates/desktop/src/audio/voice/worker.rs:503`) before configuring and processing (`crates/desktop/src/audio/voice/worker.rs:506`). The caller enforces an independent 20 ms deadline from push time (`crates/desktop/src/audio/voice/worker.rs:894`). The reset itself therefore consumes the inference budget, and a frame that misses is reported as a deadline failure even if inference alone would have fit. The inline engine has the same shape: reset work precedes the check at `crates/desktop/src/audio/voice/worker.rs:856`. No in-repo measurement gates this: the audit harness reports p99/max frame times but asserts no threshold (`crates/desktop/src/audio/voice/audit.rs:128`).
  - **Trigger / Impact:** Every settings change that flips the enabled state (`crates/desktop/src/audio/voice/worker.rs:589`), every epoch/reset-driven generation advance, and every worker replacement risks one guaranteed-slow frame; on a loaded machine that frame bypasses to dry audio and starts the 2 s…32 s backoff ladder (`crates/desktop/src/audio/voice/worker.rs:938`), audibly dropping all fixed-chain processing for seconds over a single missed deadline.

- **[MEDIUM] `delay` telemetry is an unclamped EMA that is never used for scheduling** (`crates/core/src/media/receiver.rs:321::Receiver::decode_next`)
  - **Severity:** MEDIUM
  - **What happens:** On each successful decode, `delay += 0.05 × (slack − delay)` with no clamp (`crates/core/src/media/receiver.rs:321`). Persistently negative slack (late packets, `crates/core/src/media/receiver.rs:169`) drives `delay` negative, and `buffer_ms()` (`crates/core/src/media/receiver.rs:126`) can return a negative millisecond value; the phone casts it to `u64` microseconds (`crates/phone/src/audio.rs:412`), saturating to 0, so `ListeningStats.buffer_ms` (`crates/phone/src/audio.rs:269`) reads 0.0 in exactly the under-buffered conditions it exists to expose. `delay` otherwise feeds nothing: playout is governed by `first_deadline` and the `evaluate` floor (Section 6.6), and at startup `delay` reports 12 ms (`crates/core/src/media/receiver.rs:119`) while the true initial delay also includes the render quantum (`crates/core/src/media/receiver.rs:158`).
  - **Trigger / Impact:** Operators and the phone UI cannot distinguish a healthy 15.5 ms floor buffer from a starving one via `buffer_ms` during sustained negative slack, and any future consumer that treats `buffer_ms` as a scheduling target would inherit a value that can go negative and that excludes the quantum component.

- **[MEDIUM] Render quantum only grows outside the 4-second evaluation cycle, inflating the latency floor after transient large callbacks** (`crates/core/src/media/receiver.rs:138::Receiver::set_render_quantum`)
  - **Severity:** MEDIUM
  - **What happens:** `set_render_quantum` replaces `render_quantum` only when the new value is larger (`crates/core/src/media/receiver.rs:141`); the sole shrink path is `evaluate` comparing `window_max_quantum` (the maximum quantum seen in the window, `crates/core/src/media/receiver.rs:140`) against `render_quantum` (`crates/core/src/media/receiver.rs:276`). The floor used for adaptation is `quantum/RATE + 13 ms` (`crates/core/src/media/receiver.rs:285`), so one 2048-frame callback (42.7 ms quantum) raises the floor to ≈55.7 ms until a full window boundary with only small quanta completes — at least one 2 s window after the window containing the outlier, given the two-window completeness rule (`crates/core/src/media/receiver.rs:271`). Before start, each growth also pushes `first_deadline` later by the increase (`crates/core/src/media/receiver.rs:143`).
  - **Trigger / Impact:** A single large backend callback (device renegotiation, XRUN recovery burst, or the desktop background-worker lookahead floor of 480 frames at `crates/desktop/src/stream.rs:950`) raises steady-state latency by tens of milliseconds for several seconds; on the phone, where `set_render_quantum` is called with the device frame count every callback (`crates/phone/src/audio.rs:384`), a transient device burst size similarly persists.

- **[MEDIUM] Parked DPDFNet code allocates several heap objects per frame if ever routed** (`crates/desktop/src/audio/voice/suppression.rs:405::DpdfNet::process`)
  - **Severity:** MEDIUM
  - **What happens:** `DpdfNet::process` builds a `Vec<Complex<f32>>` spectrum (`crates/desktop/src/audio/voice/suppression.rs:405`), a growable spec vector (`crates/desktop/src/audio/voice/suppression.rs:412`), two `Tensor::from_shape` values (`crates/desktop/src/audio/voice/suppression.rs:418`, `crates/desktop/src/audio/voice/suppression.rs:420`), an `enhanced.to_vec()` (`crates/desktop/src/audio/voice/suppression.rs:447`) and a fresh `vec![Complex; fft]` inverse spectrum (`crates/desktop/src/audio/voice/suppression.rs:450`) on every 10 ms frame, plus per-frame FFT planner calls (`crates/desktop/src/audio/voice/suppression.rs:409`). Today the variant is unreachable through settings (Section 7.5), so this is dormant; the allocation pattern becomes live the moment the algorithm is registered in `ALGORITHMS`.
  - **Trigger / Impact:** If DPDFNet is re-enabled without restructuring `process`, the background worker allocates/freezes multiple buffers per frame against the same 20 ms deadline enforced at `crates/desktop/src/audio/voice/worker.rs:894`, converting allocator jitter into deadline misses and dry-bypass dropouts. The dormant code also carries a silent-pass test (`crates/desktop/src/audio/voice/audit.rs:203`) that cannot catch regressions while parked.

- **[LOW] Phone capture block is popped before its samples, losing the gap flag on sample-pop failure** (`crates/phone/src/audio.rs:111::Ends::capture`)
  - **Severity:** LOW
  - **What happens:** `Ends::capture` pops the `Block` descriptor first (`crates/phone/src/audio.rs:112`) and only then pops the block's samples (`crates/phone/src/audio.rs:119`). If the sample pop fails it returns `None` (`crates/phone/src/audio.rs:120`), discarding both the descriptor and its `gap` flag; the engine treats this exactly like "no audio available" (`crates/phone/src/engine.rs:584`). By construction the two rings are filled together (`crates/phone/src/audio.rs:344`), so the failure requires ring-state divergence outside the callback's control.
  - **Trigger / Impact:** If the invariant is ever broken (e.g. a future producer change), an overrun gap is silently forgotten, the partial Opus frame is spliced across the discontinuity instead of being discarded (`crates/phone/src/engine.rs:586` gap handling never runs), and the resulting click is misattributed to the network.

- **[LOW] Redundant-tail wire layout comment contradicts the implemented byte order** (`crates/core/src/media/codec.rs:110::Encoder::encode`)
  - **Severity:** LOW
  - **What happens:** The doc comment states the layout `[header][primary][previous length][previous]` (`crates/core/src/media/codec.rs:110`), but the code writes `[primary][previous bytes][length u16 BE]` (`crates/core/src/media/codec.rs:143`, `crates/core/src/media/codec.rs:144`) and the parser expects that order (`crates/core/src/media/codec.rs:22`, `crates/core/src/media/codec.rs:33`). A reader implementing from the comment would encode the length in the wrong position and every redundant packet would fail `payload_parts` validation (`crates/core/src/media/codec.rs:35`) or decode garbage.
  - **Trigger / Impact:** Documentation-driven interop work or a refactor that "fixes" the code to match the comment breaks single-loss recovery (Section 4.3) with no test failure in the sending path, since encode/decode round-trip tests share the same `payload_parts` parser.

- **[LOW] Compressor attack comment states 5 ms; the constant is a 15 ms one-pole** (`crates/desktop/src/audio/voice/worker.rs:28::Level`)
  - **Severity:** LOW
  - **What happens:** The block comment says "5 ms attack and 150 ms release" (`crates/desktop/src/audio/voice/worker.rs:28`), but `COMPRESSOR_ATTACK = 1.0 / 720.0` with its own trailing comment "15 ms" (`crates/desktop/src/audio/voice/worker.rs:31`) — one pole of 720 samples at 48 kHz is a 15 ms time constant. The release constant `1/7200` = 150 ms agrees with both comments. Anyone tuning transient response from the header comment will misjudge attack speed by 3×.
  - **Trigger / Impact:** Mis-tuning of `COMPRESSOR_THRESHOLD_DB`/ratio (`crates/desktop/src/audio/voice/worker.rs:25`) during future level work; no runtime defect in the shipped constants themselves.

- **[LOW] Audit scoring delays disagree between the matrix and the parameter test** (`crates/desktop/src/audio/voice/audit.rs:244::compare_deepfilter_attenuation_on_speech`)
  - **Severity:** LOW
  - **What happens:** The ignored attenuation comparison aligns DFN output with a delay of `3 * FRAME` (1440 samples) (`crates/desktop/src/audio/voice/audit.rs:244`), while the registry delay used by the matrix test is `4 * FRAME` (1920 samples) (`crates/desktop/src/audio/voice/suppression.rs:70`). SNR figures from the two tests are therefore scored against different alignments for the same configuration, and at least one of them misaligns the reference by a full frame. Additionally, both delays assume the voice-gate expander is on (registry comment at `crates/desktop/src/audio/voice/suppression.rs:54`); the registry comment itself notes the expander is the source of one frame of that delay, so any future run with the gate off scores against a wrong offset ("clean" and "room" scenarios are the sensitive ones, `crates/desktop/src/audio/voice/audit.rs:93`).
  - **Trigger / Impact:** Offline quality comparisons between attenuation settings, or between this test and the matrix report, are not comparable; a change that only shifts delay by one frame would be misread as a quality change. Test-only impact; no production path uses these constants except the registry values documented in Section 7.3.

- **[LOW] DRED behaviour is a library default, not a pinned code decision** (`crates/core/src/media/codec.rs:57::Encoder::try_new`)
  - **Severity:** LOW
  - **What happens:** The workspace pins `opusic-c = "=1.6.1"` with the `dred` feature (`Cargo.toml:28`), but the complete encoder configuration block (`crates/core/src/media/codec.rs:57` through `crates/core/src/media/codec.rs:69`) and decoder block (`crates/core/src/media/codec.rs:168` through `crates/core/src/media/codec.rs:177`) contain no DRED enable/disable call, and no FEC or packet-loss setter exists anywhere in the file. Whether DRED features are generated at encoder complexity 7 (`crates/core/src/media/codec.rs:69`) and consumed at decoder complexity 5 (`crates/core/src/media/codec.rs:172`) is decided inside libopus 1.6.1 defaults, which this repository does not state or test (the proptest at `crates/core/src/media/codec.rs:321` asserts only finiteness and length bounds).
  - **Trigger / Impact:** A future `opusic-c` bump that changes DRED defaults would silently change wire behaviour and loss resilience; because both peers run the same pinned version today, the practical risk is confined to unreviewed dependency updates and to confusion about where loss protection actually lives (in fact the redundant tail, Section 4.3).

- **[LOW] Playback `gain` stored without validation can poison the phone limiter** (`crates/phone/src/audio.rs:235::Audio::set_playback_gain`)
  - **Severity:** LOW
  - **What happens:** `set_playback_gain` stores `gain.to_bits()` unconditionally (`crates/phone/src/audio.rs:236`). The only in-repo caller validates first (`crates/phone/src/engine.rs:77` rejects non-finite and out-of-`[0, 2]` values), but the setter itself is `pub` and the render path trusts the bits: `GainLimiter::process` slews `gain` toward the target (`crates/phone/src/audio.rs:56`) and multiplies finite samples by it (`crates/phone/src/audio.rs:60`) with no post-multiplication finite check, while `peak` uses `f32::max` semantics at `crates/phone/src/audio.rs:66` that do not propagate a NaN peak into the limiter. A NaN target would therefore produce NaN samples at the speaker instead of silence.
  - **Trigger / Impact:** Only reachable by a caller that bypasses engine validation (no such caller exists in the assigned files today); a future direct `Audio` consumer passing an unchecked gain turns a settings bug into full-scale NaN output rather than a clamped or rejected value.
