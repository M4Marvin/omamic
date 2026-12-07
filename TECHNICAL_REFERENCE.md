# omamic — Technical Reference

Generated strictly from source code. Every factual claim cites exact file:line or file:start-end references from the current source. No README, comment, docstring, or architecture note was treated as evidence unless the executable code agrees. Read-only extraction: no source, manifest, or config file was modified.

## 1. Purpose, Architecture & Entry Points

### 1.1 What the runtime actually does

omamic is a Rust workspace implementing a bidirectional audio bridge between an Android phone and a desktop computer. The wire protocol defines exactly two media directions, Mic (mono, phone to desktop virtual microphone) and Playback (stereo, desktop captured output to phone speaker), at crates/core/src/protocol.rs:40-58. The desktop service owns a QUIC listener and audio backends at crates/desktop/src/server.rs:155-225 and crates/desktop/src/audio/mod.rs:33-55. The phone side is a UniFFI library, not a binary, with crate-type staticlib and rlib at crates/phone/Cargo.toml:9-10.

### 1.2 Deliverables and platform targets

| Deliverable | Evidence |
|---|---|
| omamic desktop binary (core + desktop default members) | Cargo.toml:1-4; crates/desktop/Cargo.toml:1-7 |
| omamicw.exe hidden Windows launcher | crates/desktop/src/bin/omamicw.rs:1-15 |
| omamic-drvinst.exe Windows SetupAPI helper | crates/desktop/src/bin/omamic-drvinst.rs:14-23,233-246 |
| omamic-phone staticlib/rlib UniFFI library | crates/phone/Cargo.toml:9-10 |
| uniffi-bindgen Kotlin binding generator | crates/uniffi-bindgen/src/main.rs:1-3; android/app/build.gradle.kts:240-275 |
| Android app with foss and play flavors | android/app/src/main/AndroidManifest.xml:1-25; android/app/build.gradle.kts:57-67 |

Linux support is selected by cfg(target_os = "linux") for PipeWire, PulseAudio, D-Bus notifications, and libc signals at crates/desktop/src/audio/mod.rs:1-13 and crates/desktop/src/audio/pipewire/mod.rs:29-50 and crates/desktop/src/audio/pulse/mod.rs:365-375. Windows support is selected by cfg(windows) for WASAPI, COM, DPAPI, and named pipes at crates/desktop/src/audio/mod.rs:16-19 and crates/desktop/src/audio/wasapi/mod.rs:386-389 and crates/desktop/src/devices.rs:284-493. Android support is selected by cfg(target_os = "android") in crates/phone/src/lib.rs:6-8 and crates/phone/src/android/mod.rs:1-185.

### 1.3 High-level control and media flow

The phone shell creates one UiCore, sends Event::Start, and pulls batches with nextBatch; the Rust core emits effects that the shell executes, with engine operations kept in-core at android/app/src/main/java/audio/omamic/Core.kt:36-70 and crates/phone/src/ui/core.rs:153-205 and crates/phone/src/ui/core.rs:305-358. The phone Engine opens a QUIC connection with a pinned desktop certificate at crates/phone/src/engine.rs:1075-1134. The desktop accepts, authenticates by exact certificate bytes, and serves control records at crates/desktop/src/server.rs:253-295 and crates/desktop/src/server.rs:323-379. Media datagrams carry a 20-byte header, Opus frames, and optional redundant previous-frame tail at crates/core/src/protocol.rs:87-140 and crates/core/src/media/codec.rs:20-32,118-141. Desktop stream loop fans media into the virtual microphone or captures playback output at crates/desktop/src/stream.rs:197-240,778-806.

### 1.4 CLI flags: implemented vs documentation-only

| Form | Implementation | Notes |
|---|---|---|
| --help, -h | crates/desktop/src/cli.rs:30 | -h accepted but not shown in HELP at crates/desktop/src/cli.rs:3-12 |
| --version, -V | crates/desktop/src/cli.rs:31; crates/desktop/src/main.rs:48-50 | -V accepted but not shown in HELP |
| devices | crates/desktop/src/cli.rs:33; crates/desktop/src/main.rs:45 | Works |
| doctor | crates/desktop/src/cli.rs:32; crates/desktop/src/main.rs:51-52 | Linux-only implementation; non-Linux prints warning and returns success at crates/desktop/src/doctor.rs:334-339 |
| forget NAME | crates/desktop/src/cli.rs:35-37; crates/desktop/src/main.rs:46 | Works |
| forget --all | crates/desktop/src/cli.rs:34; crates/desktop/src/main.rs:47 | Works |
| --mirror NAME or default | crates/desktop/src/cli.rs:49-56 | Rejects missing, empty, dash-prefixed, duplicate |
| --trusted / --untrusted | crates/desktop/src/cli.rs:58-59 | Mutually exclusive; overrides saved trusted for one run |
| --test-tone | crates/desktop/src/cli.rs:43-46,60-61 | Real but hidden from HELP; compiled only with test-tone feature at crates/desktop/Cargo.toml:9-10 |
| -ToastActivated | crates/desktop/src/main.rs:35-40 | Windows COM activation no-op, consumed before parse |

No README-only omamic flag was found; README command forms map to real parser branches at README.md:89 and crates/desktop/src/cli.rs:28-69. The doctor prose is broader than the code because Windows doctor is a stub at README.md:33 and crates/desktop/src/doctor.rs:334-339.

## 2. Glossary of Domain Terms & Core Types

| Term / type | Meaning and source |
|---|---|
| VERSION, ALPN, PORT, HEADER, MAX_DATAGRAM, MAX_CONTROL, FRAME, APPROVAL_WINDOW | Protocol constants 1, omamic/1, 47165, 20, 1100, 65536, 480, 60s at crates/core/src/protocol.rs:7-14 |
| Stream | Mic or Playback; channels 1 or 2; bitrate ceilings 80k/192k at crates/core/src/protocol.rs:40-68 |
| Config | Stream plus NonZeroU32 epoch at crates/core/src/protocol.rs:70-84 |
| Header | 20-byte big-endian version, flags, stream, epoch, sequence, timestamp at crates/core/src/protocol.rs:97-140 |
| Record / Message | JSON control envelope with request_id and tagged message enum at crates/core/src/protocol.rs:144-215,360-387 |
| Code / PairOutcome | Wire refusal codes and pairing outcomes at crates/core/src/protocol.rs:38-39,217-231 |
| Route / Endpoint / DesktopRoutes | Stable output route, bounded endpoint names/labels, advertised capability snapshot at crates/core/src/protocol.rs:233-250 |
| VoiceSettings / Suppression / InputSensitivity / VoiceRuntime | Bounded EQ, suppression selection, sensitivity bounds, runtime state at crates/core/src/protocol.rs:301-329 |
| Trust / SavedPeer | Desktop registry of pinned phone cert bytes, names, last_seen; max 16 at crates/core/src/session.rs:34-92 |
| Session | Per-connection running configs, revision, monotonic epochs at crates/core/src/session.rs:113-149 |
| DeviceId / Fingerprint | 16-byte and 32-byte fixed arrays with hex Display at crates/core/src/protocol/types.rs:5-25 |
| Identity | Desktop identity JSON with version, cert, key, trust, bind at crates/desktop/src/identity.rs:14-22; phone identity record at crates/phone/src/identity.rs:13-20 |
| Settings (desktop) | revision, route, label, voice, trusted at crates/desktop/src/settings.rs:11-22 |
| Settings (phone) | mic, playback, muted, playback_gain, input, source, output, reconnect, takeover, raw_supported, headset_ids at crates/phone/src/engine.rs:18-40 |
| Registry (phone) | Frozen version-1 JSON stored as opaque bytes; known_desktops max 16 at crates/phone/src/identity.rs:44-85 |
| Claim / Network | Single-instance lock and joinable engine-thread handle at crates/desktop/src/server.rs:82-124 |
| Ports / CaptureRoute / Demand | Shared audio state with rings, watchers, atomics, commands at crates/desktop/src/server.rs:40-79 |
| Hub / Lease | Trust persistence, connection registry, ownership generation at crates/desktop/src/pairing.rs:20-55 |
| Control | Length-prefixed JSON stream with 65,540-byte buffer and 32 records/s rate limit at crates/core/src/transport.rs:322-384 |
| MediaSender | Two-slot datagram send queue with Bytes uniqueness reuse at crates/core/src/transport.rs:388-425 |
| PcmProducer / PcmConsumer | 4096-sample f32 SPSC ring, native-endian render at crates/core/src/pcm.rs:3-50 |
| Wake / WakeListener | eventfd on Linux/Android, Notify elsewhere; coalescing wakeups at crates/core/src/wake.rs:22-96 |
| Encoder / Decoder / Receiver | Opus low-delay codec and 16-slot adaptive jitter buffer with rubato ASRC at crates/core/src/media/codec.rs:34-188 and crates/core/src/media/receiver.rs:15-121 |
| Worker / Pipeline / Voice | Dedicated voice DSP thread and pipeline at crates/desktop/src/audio/voice/worker.rs:436-737 |
| Engine / Supervisor / Connected / Media | Phone engine thread and state machine at crates/phone/src/engine.rs:120-266,1199-1706 |
| SessionState / Status / StatusUpdate / Failure | Derived phone session state and typed error surface at crates/phone/src/engine.rs:127-215 and crates/phone/src/failure.rs:7-87 |
| UiCore / Model / UiView / Event / Effect / EngineOp / Batch | Elm-shaped phone UI core at crates/phone/src/ui/core.rs:15-145 and crates/phone/src/ui/effect.rs:8-110 and crates/phone/src/ui/view.rs:8-110 |
| PairingState | Connecting, Reviewing, Confirming, Accepted, Cancelled, Failed at crates/phone/src/pairing.rs:16-31 |

## 3. Runtime, Concurrency & Lifecycle

### 3.1 Desktop boot order

1. main() calls run() and maps errors to ExitCode::FAILURE at crates/desktop/src/main.rs:17-24.
2. run() collects args_os().skip(1), requires Unicode, and short-circuits Windows -ToastActivated at crates/desktop/src/main.rs:27-40.
3. cli::parse dispatches command or Run with tone, route, trusted at crates/desktop/src/cli.rs:28-69 and crates/desktop/src/main.rs:41-59.
4. audio::run takes the single-instance claim by creating the state directory and locking agent.lock at crates/desktop/src/audio/mod.rs:33-49 and crates/desktop/src/server.rs:109-124.
5. Linux selects Pulse only if pulse::serves_audio succeeds within a 2s deadline and server name lacks "pipewire", else PipeWire at crates/desktop/src/audio/mod.rs:38-47 and crates/desktop/src/audio/pulse/mod.rs:60-80,198-204.
6. Pulse installs SIGTERM/SIGINT handlers, loads settings, removes stale modules, builds rings/channels/virtual mic, builds Ports, starts network, runs pump, then stops network and audio at crates/desktop/src/audio/pulse/mod.rs:360-491.
7. PipeWire initializes main loop, installs TERM/INT sources, runs two 1s registry roundtrips, builds output graph/capture/commands/Ports/network/virtual mic, then runs main loop at crates/desktop/src/audio/pipewire/mod.rs:22-146 and crates/desktop/src/audio/pipewire/capture.rs:164-167,240-264.
8. Windows WASAPI rejects tone mode, initializes MTA, registers "Pro Audio", installs console handler, opens VB-CABLE render and capture, builds rings/channels, starts network and device thread, then blocks in WaitForMultipleObjects at crates/desktop/src/audio/wasapi/mod.rs:374-587.
9. server::start loads or creates identity.json, builds a current-thread Tokio runtime, creates a oneshot stop, and spawns OS thread omamic-engine at crates/desktop/src/server.rs:129-153.
10. listen raises thread priority, configures QUIC, binds UDP, builds Hub, devices IPC task, mDNS publisher, welcome task, Arc Mutex Ports, JoinSet, then accept loop at crates/desktop/src/server.rs:155-225.
11. Accept loop selects stop, storage failure, worker completion, and endpoint.accept; it refuses >8 accepts per 1s window or >=16 workers, retries unvalidated addresses at crates/desktop/src/server.rs:194-218.
12. Shutdown aborts devices task, closes endpoint with ENDED/"shutdown", awaits workers.shutdown at crates/desktop/src/server.rs:221-225.

### 3.2 Phone boot order

1. Phone crate exports staticlib/rlib; lifecycle begins at constructors at crates/phone/Cargo.toml:9-10 and crates/phone/src/lib.rs:42-143.
2. Engine::new calls Engine::start; start installs panic logger, creates current-thread Tokio runtime, mpsc capacity 2, Notify cancellation, AtomicBool, Published, and spawns omamic-engine with 4 MiB stack at crates/phone/src/engine.rs:267-274,365-391.
3. run creates Supervisor, 1s observe interval with MissedTickBehavior::Delay, publishes initial status, enters biased select at crates/phone/src/engine.rs:1318-1354,1694-1706.
4. UiCore::new opens no engine; it creates unbounded engine-op and event mpsc channels and spawns omamic-control, omamic-pump, and omamic-tick at crates/phone/src/ui/core.rs:153-205.
5. Event::Start queues LoadIdentity, LoadPrefs, discovery, USB check at crates/phone/src/ui/update.rs:11-19.
6. IdentityLoaded creates and saves a fresh registry or installs the stored one and emits SetIdentity at crates/phone/src/ui/update.rs:52-100.
7. Engine is opened lazily by Connect, ConnectAt, Apply, RefreshRoutes, Route, or Voice at crates/phone/src/ui/core.rs:411-414,475-523,558-585.
8. Android Core.ensure creates the single UiCore and starts one pull thread named omamic-pull that blocks on nextBatch and runs effects serially at android/app/src/main/java/audio/omamic/Core.kt:36-70.

### 3.3 Channel, queue, and shared-state topology

Desktop channels and locks:

| Primitive | Capacity / bound | Writers to readers | Source |
|---|---|---|---|
| Network stop | oneshot capacity 1 | finish/Drop to listen stop branch | crates/desktop/src/server.rs:82-107,139-159,198-200 |
| Audio ownership | Arc tokio Mutex Ports, held for whole session | connection tasks lock and hold | crates/desktop/src/server.rs:193,382-406 |
| Identity | Arc std Mutex Identity | persistence replaces; trust/status read | crates/desktop/src/server.rs:170-172; crates/desktop/src/pairing.rs:44-55,205-235 |
| Lease | std Mutex, generation u64 | acquire/release/revoke/status | crates/desktop/src/pairing.rs:20-37,252-325 |
| Pairing attempts | Mutex (Instant,u32) | begin_pairing only | crates/desktop/src/pairing.rs:50,77-91 |
| Connection registry | Mutex Vec, max 16 | register/unregister/revoke | crates/desktop/src/pairing.rs:54,99-113,220-225 |
| Persistence semaphore | 1 permit | all identity mutations | crates/desktop/src/pairing.rs:51,64,193-235 |
| Approval semaphore | 1 permit | one pairing prompt | crates/desktop/src/pairing.rs:52,65,77-91; crates/desktop/src/server.rs:436-465 |
| Storage failure | watch bool | persistence sets; listen waits; trust reads | crates/desktop/src/pairing.rs:53,66,92-98,219-225 |
| Connection workers | JoinSet, max 16 | accept spawns; listen shuts down | crates/desktop/src/server.rs:194,201-217,223 |
| PCM mic ring | rtrb 4096 f32 | fill_mic to backend render | crates/core/src/pcm.rs:3-11; crates/desktop/src/audio/pipewire/mod.rs:98 |
| Capture ring | rtrb 2048 stereo frames | backend callback to stream | crates/desktop/src/audio/mod.rs:57-58 |
| Demand ring | rtrb 8 entries | audio callback to stream | crates/desktop/src/audio/pulse/mod.rs:440 |
| Output watch | watch unit, latest only | backend to stream | crates/desktop/src/audio/pulse/mod.rs:494-515; crates/desktop/src/stream.rs:208-212 |
| Resolved watch | watch Option String | capture to stream | crates/desktop/src/server.rs:48-53,75-80 |
| PipeWire commands | pipewire channel; semaphore 1 permit | network to main loop | crates/desktop/src/audio/pipewire/mod.rs:93-97,113-114; crates/desktop/src/server.rs:557-570 |
| Pulse commands | unbounded std mpsc; semaphore 1 permit | network to pump | crates/desktop/src/audio/pulse/mod.rs:447-471,539-541 |
| WASAPI device work | unbounded std mpsc | network and notifications to device thread | crates/desktop/src/audio/wasapi/mod.rs:224-258,319-371 |
| WASAPI handoff | sync_channel 4 | device thread to audio loop | crates/desktop/src/audio/wasapi/mod.rs:448-468 |
| Voice jobs | sync_channel 1 plus per-job oneshot | stream to omamic-voice | crates/desktop/src/audio/voice/worker.rs:436-442,499-503,569-588 |
| Voice history | VecDeque max 20 frames | worker warm/recovery | crates/desktop/src/audio/voice/worker.rs:557-559,701-706 |
| Wake | eventfd or Notify, coalescing | audio thread to async listener | crates/core/src/wake.rs:22-96 |

Phone channels and locks:

| Primitive | Capacity / bound | Source |
|---|---|---|
| Engine commands | Tokio mpsc capacity 2 | crates/phone/src/engine.rs:259-266,365-409 |
| Reply channel | std sync_channel 1 | crates/phone/src/engine.rs:400-412 |
| Published status | Mutex Latest + Condvar | crates/phone/src/engine.rs:217-257,282-305 |
| Microphone level | AtomicU32 bits of f32 | crates/phone/src/engine.rs:225-230,307-310 |
| Capture sample ring | 9600 f32 samples, 200 ms | crates/phone/src/audio.rs:13-18,125-131 |
| Capture block ring | 200 entries | crates/phone/src/audio.rs:128 |
| Playback packet ring | 32 packets, 1100 bytes each | crates/phone/src/audio.rs:14,40-44,129 |
| Receiver rings | 4 install, 4 retired | crates/phone/src/audio.rs:130-131 |
| Pairing state | Mutex PairingState + Condvar + Notify | crates/phone/src/pairing.rs:74-99,124-193 |
| UI engine-op/event mpsc | unbounded std mpsc | crates/phone/src/ui/core.rs:110-134,158-176 |
| View/effects slot | Mutex ViewSlot + Condvar; effects unbounded Vec | crates/phone/src/ui/core.rs:136-145,230-248,339-358 |
| Model | one Mutex, pump-only mutation | crates/phone/src/ui/core.rs:110-114,305-324 |

### 3.4 Thread and task inventory

Desktop:

| Thread/task | Join behavior | Source |
|---|---|---|
| omamic-engine | Joined by finish/Drop; panic only surfaced if finish observes failed join | crates/desktop/src/server.rs:82-107,136-152 |
| Connection tasks | JoinSet max 16; shutdown awaits; results ignored | crates/desktop/src/server.rs:194-223 |
| devices::serve | Aborted on exit, abort not awaited | crates/desktop/src/server.rs:173-180,221 |
| Devices IPC handlers | Untracked spawn, 5s timeout, not joined | crates/desktop/src/devices.rs:224-229,269-280 |
| Linux welcome | Detached task | crates/desktop/src/server.rs:189-192 |
| omamic-stdin | Process-lifetime thread, handle discarded | crates/desktop/src/approval.rs:78-93 |
| omamic-voice | Joined in Worker::drop; retire detaches blocking task | crates/desktop/src/audio/voice/worker.rs:569-599,731-737; crates/desktop/src/stream.rs:117-122 |
| omamic-devices Windows | Handle never joined | crates/desktop/src/audio/wasapi/mod.rs:453-469,588-593 |
| omamic.exe child from wrapper | Handle discarded, not supervised | crates/desktop/src/bin/omamicw.rs:9-15 |
| Doctor subprocesses | Command::output waits, no timeout | crates/desktop/src/doctor.rs:112-115 |

Phone:

| Thread/task | Join behavior | Source |
|---|---|---|
| omamic-engine | Joined in Engine::drop; shutdown does not join | crates/phone/src/engine.rs:365-423 |
| omamic-control | Handle discarded, exits on Dispose | crates/phone/src/ui/core.rs:173-177,397-440 |
| omamic-pump | Handle discarded, no stop message | crates/phone/src/ui/core.rs:178-193 |
| omamic-tick | Infinite 1s loop, no stop flag, no join | crates/phone/src/ui/core.rs:194-204 |
| omamic-watch | Joined by EngineHandle::close | crates/phone/src/ui/core.rs:442-455,573-583 |
| omamic-pair | Handle discarded, not joined on Dispose | crates/phone/src/ui/core.rs:590-682 |
| omamic-pairing | Joined on last Arc drop; endpoint close waits 1s | crates/phone/src/pairing.rs:124-193,215-223 |
| Oboe callbacks | Native destructor stops/closes output before input | crates/phone/src/android/oboe_adapter.cpp:174-185 |

Android shell adds omamic-pull, an NSD HandlerThread, and two coroutine loops whose scopes are never cancelled at android/app/src/main/java/audio/omamic/Core.kt:23,53-70 and android/app/src/main/java/audio/omamic/EffectSink.kt:44-47,75-117.

### 3.5 Shutdown and drop semantics

Desktop normal shutdown: Pulse signal handler sets STOPPED and writes 8 bytes to eventfd at crates/desktop/src/audio/pulse/mod.rs:342-353,365-375; PipeWire callbacks set stopped and quit main loop at crates/desktop/src/audio/pipewire/mod.rs:29-50; Windows console handler sets STOP and signals event at crates/desktop/src/audio/wasapi/mod.rs:31-44,386-389. Network finish sends oneshot, closes endpoint, aborts devices task, joins engine thread at crates/desktop/src/server.rs:82-107,221-225. Claim releases agent.lock on drop at crates/desktop/src/server.rs:109-124; Publisher::drop shuts down mDNS daemon at crates/desktop/src/discovery.rs:25-38.

Desktop crash: process kill bypasses destructors; OS releases lock; Pulse removes stale modules on next start at crates/desktop/src/audio/pulse/mod.rs:161-180. Atomic writes use temp file, sync, rename, parent sync; a crash between create and rename can leave a .new file at crates/desktop/src/platform.rs:126-139. Engine panic skips failed callback because it is after block_on at crates/desktop/src/server.rs:140-147. Connection cleanup statements are not unwind-guarded at crates/desktop/src/server.rs:228-250.

Phone normal shutdown: Engine::drop cancels, drops sender, joins worker at crates/phone/src/engine.rs:415-422; Connected::drop clears media and closes QUIC with ENDED/"phone stopped" at crates/phone/src/engine.rs:629-633. Engine::shutdown only cancels and closes Published, retaining sender, so worker exits on sender drop at crates/phone/src/engine.rs:312-316,1705-1709. UiCore::shutdown sends Dispose, marks view closed, wakes pullers, but does not join control/pump/tick at crates/phone/src/ui/core.rs:262-269.

Phone crash: Android panic hook logs to logcat at crates/phone/src/android/mod.rs:159-178; engine worker panic skips worker_published.close at crates/phone/src/engine.rs:378-390; UI dispatch catches panics per event at crates/phone/src/ui/core.rs:183-190.

## 4. State Machines & Control Flow

### 4.1 Desktop approval

Answer is Allowed, Declined, or Unanswered; None means no prompt could be shown at crates/desktop/src/approval.rs:46-65.

| Input / state | Guard | Action and result | Source |
|---|---|---|---|
| Linux notification setup | Capabilities lack actions | Error triggers terminal fallback | crates/desktop/src/approval.rs:130-145,57-65 |
| Linux ActionInvoked | ID matches | allow -> Allowed, other -> Declined | crates/desktop/src/approval.rs:186-198 |
| Linux NotificationClosed | ID matches | reason 2 -> Declined, others -> Unanswered | crates/desktop/src/approval.rs:125-126,200-209 |
| Linux wait | 60s timeout, abandoned, stream ends | Close notification, Unanswered | crates/desktop/src/approval.rs:171-177; crates/core/src/protocol.rs:14 |
| Terminal line | y or yes | Allowed; other line -> Declined | crates/desktop/src/approval.rs:100-110 |
| Terminal wait | 60s or abandoned | Unanswered | crates/desktop/src/approval.rs:103-113 |
| Terminal EOF | recv None | None -> PairOutcome Unavailable | crates/desktop/src/approval.rs:103-110; crates/desktop/src/server.rs:502-506 |
| Windows activation | ID matches pending slot | Allowed or Declined | crates/desktop/src/approval.rs:264-285,438-447 |
| Windows user cancel | UserCanceled | Declined | crates/desktop/src/approval.rs:448-455 |
| Windows timeout/abandon | Any branch | Unanswered; slot cleared, toast hidden | crates/desktop/src/approval.rs:460-470 |

Only one prompt is active because begin_pairing holds the sole approval permit across the prompt at crates/desktop/src/pairing.rs:75-91 and crates/desktop/src/server.rs:436-465.

### 4.2 Desktop connection, pairing, persistence, ownership

| Input/state | Guard | Action | Source |
|---|---|---|---|
| incoming | 1s window count <=8 and workers <16 | spawn serve_incoming | crates/desktop/src/server.rs:195-217 |
| incoming over limit | count >8 or workers >=16 | refuse | crates/desktop/src/server.rs:204-211 |
| unvalidated address | false remote_address_validated | retry | crates/desktop/src/server.rs:213-215 |
| handshake | within 5s | register cert/connection max 16 | crates/desktop/src/server.rs:228-239; crates/desktop/src/pairing.rs:99-106 |
| first record | accept_bi and read within 5s | dispatch pairing or service | crates/desktop/src/server.rs:253-265 |
| non-pair or untrusted | not GetState or not trusted | Unauthorized, finish send, 2s drain | crates/desktop/src/server.rs:265-281 |
| PairRequest | id nonzero | nonce exchange, 10s reveal, code | crates/desktop/src/server.rs:424-547; crates/core/src/session.rs:18-32 |
| pairing attempt | 5 per 30s, approval free | acquire permit; else rate-limit | crates/desktop/src/pairing.rs:77-91 |
| approval trusted mode | trusted | auto Allowed, log identity but not code | crates/desktop/src/server.rs:442-451 |
| settle | None/Unanswered/Declined | Unavailable/Full/Declined | crates/desktop/src/server.rs:489-514 |
| Acquire empty | no owner | install owner, generation +1 | crates/desktop/src/pairing.rs:281-305 |
| Acquire other owner | expected current generation | handoff, generation +1, close old with MOVED | crates/desktop/src/pairing.rs:299-315 |
| Release | held by connection | clear owner, generation +1 | crates/desktop/src/pairing.rs:318-325 |
| Revoke | saved peer or owner matches | close with FORGOTTEN; owner cleared | crates/desktop/src/pairing.rs:237-251 |
| DurabilityUncertain | save sync fails | failed watch true, clear trust, close all with STORAGE | crates/desktop/src/pairing.rs:219-227 |

### 4.3 Desktop stream

State is Session.running[2], epochs, mic_start, voice_change, route_work, encoder, receiver, voice, lost at crates/desktop/src/stream.rs:124-145 and crates/core/src/session.rs:113-149. Biased select order is mic-start, output watch, voice completion, route completion, resolved watch, control read, datagram, wake; control read disabled while route_work active at crates/desktop/src/stream.rs:197-240.

| Input | Guard | Action | Source |
|---|---|---|---|
| Unpair/Release/GetOwnership/GetState | any | forget, exit, ownership, status | crates/desktop/src/stream.rs:530-540 |
| Capabilities | any | inventory, reply later | crates/desktop/src/stream.rs:541-544 |
| Start Mic pending | mic_start present | Busy | crates/desktop/src/stream.rs:573-577 |
| Start Mic bad epoch | validate_start fails | Invalid | crates/desktop/src/stream.rs:578-580; crates/core/src/session.rs:130-143 |
| Start Mic no virtual mic | mic_available false | RouteConflict | crates/desktop/src/stream.rs:581-584 |
| Start Mic valid | available | spawn Worker::try_new, enter mic_start | crates/desktop/src/stream.rs:585-595 |
| Start Playback no capture | absent/fault/activation fail | RouteWork::Reopen with pending start | crates/desktop/src/stream.rs:597-607 |
| Stop Mic pending | mic_start present | Busy | crates/desktop/src/stream.rs:666-669 |
| ApplyVoice stale revision | mismatch | RevisionConflict | crates/desktop/src/stream.rs:696-705 |
| ApplyVoice busy | voice_change active | Busy | crates/desktop/src/stream.rs:706-708 |
| ApplyVoice unsupported | suppression unavailable | Unsupported | crates/desktop/src/stream.rs:709-711 |
| ApplySettings stale revision | mismatch | RevisionConflict | crates/desktop/src/stream.rs:733-742 |
| ApplySettings voice commit | committing | Busy | crates/desktop/src/stream.rs:743-745 |
| ApplySettings playback running | running[1] | RouteConflict | crates/desktop/src/stream.rs:746-748 |
| ApplySettings valid | open succeeds | install, revision +1, reply status | crates/desktop/src/stream.rs:749-775 |
| Inventory complete | failed | retain previous endpoints | crates/desktop/src/stream.rs:439-460 |
| Voice prepared | revision changed | retire candidate, RevisionConflict | crates/desktop/src/stream.rs:362-370 |
| Voice persisted | save fail | retire candidate, Invalid | crates/desktop/src/stream.rs:345-348 |
| Datagram | receiver exists | push; generation change resets voice | crates/desktop/src/stream.rs:778-791 |
| Wake | mic available false | stop mic only | crates/desktop/src/stream.rs:794-803 |
| Capture fault | encoder active | drop capture, schedule reopen | crates/desktop/src/stream.rs:842-849,877-895 |

### 4.4 Phone engine

SessionState is derived: retry present -> Reconnecting; else audio -> Streaming; else connection -> Authenticated; else Idle at crates/phone/src/engine.rs:1277-1288. reconnect_allowed is Recovery::Automatic; revoked is Recovery::PairAgain at crates/phone/src/engine.rs:1293-1297.

| Supervisor event | Guard | Action | Source |
|---|---|---|---|
| Cancelled | any | stop wanting audio, drop connection, clear error, continue | crates/phone/src/engine.rs:1357-1361,1705-1707 |
| Request None | channel closed | break | crates/phone/src/engine.rs:1708 |
| Address | unreachable or duplicate | ignore | crates/phone/src/engine.rs:1437-1448 |
| Address | connected elsewhere | start handoff | crates/phone/src/engine.rs:1449-1459 |
| Connect | disconnected | connect, classify failure | crates/phone/src/engine.rs:1381-1393 |
| Forget | any | Unpair, drop connection, clear error | crates/phone/src/engine.rs:1394-1401 |
| Route/Voice | connected | RPC and settle | crates/phone/src/engine.rs:1402-1421,1466-1475 |
| Stop | connected | stop/release; release error drops connection | crates/phone/src/engine.rs:1422-1432 |
| Set | any | cancellation vs apply_settings | crates/phone/src/engine.rs:1433,1477-1482 |
| HandedOff | valid replacement | replace connection, apply desired audio | crates/phone/src/engine.rs:1543-1566 |
| Connection Err | discontinuity, <3 recoveries/10s | retry apply in place | crates/phone/src/engine.rs:1569-1583 |
| Connection Err | FORGOTTEN or MOVED | stop wanting audio; FORGOTTEN forces PairAgain | crates/phone/src/engine.rs:1585-1604 |
| Retry | Automatic | connect/apply; schedule backoff on failure | crates/phone/src/engine.rs:1660-1690 |
| Observe | connected, not owned, no handoff | GetOwnership with 1s limit | crates/phone/src/engine.rs:1613-1620 |

RPC rules: request IDs increment wrapping_add(1).max(1); push records have request_id 0; late replies dropped while unanswered >0; unexpected replies fail at crates/phone/src/engine.rs:701-739. No capture for 3s while encoder/audio exist yields AudioDiscontinuity at crates/phone/src/engine.rs:638-646.

### 4.5 Phone pairing

| State/input | Guard | Action | Source |
|---|---|---|---|
| Connecting | connect 5s, optional fingerprint matches | send commitment, await nonce 10s | crates/phone/src/pairing.rs:226-267 |
| Nonce exchanged | commitment verified | compute code, Reviewing | crates/phone/src/pairing.rs:268-270 |
| Reviewing | result within 70s | map outcome | crates/phone/src/pairing.rs:270-302 |
| Accepted untrusted | trusted false | Confirming, wait confirm Notify | crates/phone/src/pairing.rs:284-291 |
| Accepted trusted | trusted true | Accepted immediately | crates/phone/src/pairing.rs:284-296 |
| Confirming | confirm | Accepted | crates/phone/src/pairing.rs:87-91,177-180 |
| Any active | cancel | Cancelled, close endpoint, 1s idle wait | crates/phone/src/pairing.rs:182-184,215-223 |
| Any error | runtime/exchange failure | Failed | crates/phone/src/pairing.rs:151-153 |

Confirming has no deadline; only cancel or teardown interrupts it at crates/phone/src/pairing.rs:215-218,284-291.

### 4.6 Phone UI update

The UI has no monolithic state enum; state is the Model field set at crates/phone/src/ui/model.rs:8-54. Major transitions:

| Event | Guard | Mutation/effects | Source |
|---|---|---|---|
| Start | any | LoadIdentity, LoadPrefs, Discover, CheckUsb | crates/phone/src/ui/update.rs:11-19 |
| Visible true | reconnect_if_idle | non-reconnect discovery | crates/phone/src/ui/update.rs:23-30,683-695 |
| IdentityLoaded None | fresh | create/save registry, SetIdentity, ready | crates/phone/src/ui/update.rs:52-74 |
| IdentityLoaded Some | stored | SetIdentity, parse paired/saved/selected, ready | crates/phone/src/ui/update.rs:75-100 |
| Mic/Listen | unpaired | MessagePairFirst | crates/phone/src/ui/update.rs:112-142 |
| Mic/Listen | paired | permission gate then service then apply | crates/phone/src/ui/update.rs:112-142,620-641 |
| ApplySettings | any | always emit engine apply | crates/phone/src/ui/update.rs:155-165 |
| PairAccepted | registry remember succeeds | save identity, SetIdentity, Connect | crates/phone/src/ui/update.rs:235-264 |
| PairAccepted | remember fails | mark paired anyway and Connect | crates/phone/src/ui/update.rs:265-282 |
| Select | stored | Disconnect before registry_select | crates/phone/src/ui/update.rs:293-315 |
| Forget | selected/stored present | Forget and Disconnect, clear model | crates/phone/src/ui/update.rs:327-361 |
| EngineStatus | version < shown_version | drop | crates/phone/src/ui/update.rs:511-525 |
| Tick | disconnected and due | maybe_reconnect, increment failures | crates/phone/src/ui/update.rs:886-910 |
| ServiceStop | any | both directions off, Apply, pending true | crates/phone/src/ui/update.rs:529-539 |
| EngineFailed | any | clear pending, error, release locks, remove foreground | crates/phone/src/ui/update.rs:606-613 |

publish adopts desired settings and errors, rebases voice draft, holds locks only while audio/reconnecting, and emits ServiceStop plus engine Stop only on the transition from desired audio to none at crates/phone/src/ui/update.rs:699-766.

### 4.7 Timers, watchdogs, dedup windows

| Mechanism | Exact value | Source |
|---|---|---|
| Approval window | 60s | crates/core/src/protocol.rs:14; crates/desktop/src/approval.rs:171-177 |
| Phone pairing result wait | 70s | crates/phone/src/pairing.rs:270-271 |
| Pair nonce reveal | 10s | crates/desktop/src/server.rs:530-540 |
| Trust touch interval | 24h | crates/core/src/session.rs:34-36,101-110 |
| Desktop accept burst | 8 per fixed 1s window | crates/desktop/src/server.rs:195-211 |
| Pairing spam | 5 per 30s, one prompt | crates/desktop/src/pairing.rs:75-91 |
| Desktop handshake | 5s incoming, 5s accept_bi, 5s first record | crates/desktop/src/server.rs:228-260 |
| Unauthorized drain | 2s | crates/desktop/src/server.rs:279-280 |
| Audio commands | 2s semaphore, 2s activation, 3s inventory/route | crates/desktop/src/server.rs:550-655 |
| Pulse connect/settle | 2s deadline, 20ms steps | crates/desktop/src/audio/pulse/mod.rs:69-103 |
| Desktop backend backoff | base 250ms << attempt up to 8000ms; jitter 0..base/4; reset after 30s | crates/desktop/src/audio/mic.rs:59-74 |
| PipeWire registry roundtrip | 1s deadline, 20ms iterate, two roundtrips | crates/desktop/src/audio/pipewire/capture.rs:164-167,240-264 |
| WASAPI buffer | 200000 hns = 20ms shared mode | crates/desktop/src/audio/wasapi/capture.rs:58-65 |
| Stream demand/capture staleness | 40ms; fill_mic timeout 40ms | crates/desktop/src/stream.rs:808-838 |
| Voice response | 20ms; retry 2,4,8,16,32s | crates/desktop/src/audio/voice/worker.rs:474-492,688-700 |
| QUIC | 10s idle, 3s keepalive | crates/core/src/transport.rs:81-86 |
| Control | 5s write; 5s frame after first byte; 32 records/s | crates/core/src/transport.rs:344-383 |
| Receiver | 20ms start delay, 3ms margin, 2s window, 0.5% stretch, 40ms skip, 80ms stall, 10s clock sample | crates/core/src/media/receiver.rs:15-29,203-215,327-351 |
| Engine reply | 30s recv_timeout, blocking_send no timeout | crates/phone/src/engine.rs:400-412 |
| Phone connect/RPC | 5s connect, 5s RPC, 1s observe | crates/phone/src/engine.rs:604-605,701-744,1087-1100 |
| Phone capture watchdog | 3s | crates/phone/src/engine.rs:638-646 |
| Phone reconnect | (500 << attempt).min(15000)ms + random %250ms, attempt max 5 | crates/phone/src/engine.rs:1660-1690 |
| UI reconnect | 2,4,8,16s seen; 60s unseen; 1s tick | crates/phone/src/ui/update.rs:875-910; crates/phone/src/ui/core.rs:194-204 |
| Devices IPC | 5s handler, 10s Linux client read, 100ms accept retry | crates/desktop/src/devices.rs:224-229,242-276 |
| NSD | 5s resolve timeout; 100ms burst flush; 250ms stage flush | android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:18-19,237-285; android/app/src/main/java/audio/omamic/EffectSink.kt:99-117 |
| USB mDNS | 600ms socket timeout, 600ms window, two sends | android/app/src/main/java/audio/omamic/UsbMdns.kt:21-42 |
| Log rotation | 1 MiB | crates/desktop/src/bin/omamicw.rs:28-30 |

## 5. Core Engine & Hot-Path Pipelines

### 5.1 Wire format and framing

The media header is 20 bytes: version byte 0, flags byte 1, big-endian u16 stream at 2..4, big-endian nonzero epoch at 4..8, big-endian sequence at 8..12, big-endian timestamp at 12..20 at crates/core/src/protocol.rs:104-114. Payload layout is primary Opus frame, previous Opus frame, and previous length as big-endian u16 at crates/core/src/media/codec.rs:20-32; write order is header, primary, previous, then u16 length at crates/core/src/media/codec.rs:118-141. MAX_TAIL is 1080 bytes at crates/core/src/media/codec.rs:8-11. Header parse rejects wrong version, unknown flags, wrong stream, wrong epoch, oversize, or nonpositive payload at crates/core/src/protocol.rs:116-140.

Control records are length-prefixed JSON: 4-byte big-endian length then up to 65536 bytes at crates/core/src/protocol.rs:360-387 and crates/core/src/transport.rs:349-367. Unknown fields are skipped by serde; bounded text, endpoint count 32, EQ gains -12..12, sensitivity -60..-20 are validated during decode at crates/core/src/protocol.rs:399-441.

### 5.2 Desktop playback capture to phone speaker

1. Backends request 48kHz interleaved f32 stereo: PipeWire F32LE and ring capacity 2048 stereo frames at crates/desktop/src/audio/pipewire/capture.rs:278-316,345-395; Pulse F32le with fragsize 4096 bytes and ring 2048 at crates/desktop/src/audio/pulse/capture.rs:65-96,119-186; WASAPI float 48kHz stereo, 20ms buffer, max 8 packets per wake and 2048 frames per packet at crates/desktop/src/audio/wasapi/capture.rs:43-81,95-145.
2. Common stereo() reads little-endian pairs and drops partial frames; Captured::new replaces non-finite samples with zero at crates/desktop/src/audio/mod.rs:57-85.
3. Stream loop pops up to 2048 frames, drops a stale first frame older than 40ms, accumulates 480-frame frames, encodes with Opus, and calls encoder.adapt(sent) at crates/desktop/src/stream.rs:842-873.
4. Phone packet ring stores 32 packets of 1100 bytes at crates/phone/src/audio.rs:13-18,40-44,125-131; push_packet silently ignores oversize or full at crates/phone/src/audio.rs:250-261.
5. Receiver has 16 slots of 1080-byte payload, PCM staging 2880 frames (60ms), ASRC with 128-tap Blackman-Harris-2, oversampling 256, linear interpolation, startup 20ms, 2s window, 0.5% stretch, and 80ms stall reset at crates/core/src/media/receiver.rs:15-29,78-121,135-143,203-217,327-381.
6. Oboe render callback asks Receiver::render for 120-frame chunks, applies gain limiter 1/480 per frame, sanitizes non-finite to zero, caps peak 0.95, and zeroes the chunk on render error at crates/phone/src/audio.rs:341-401.

### 5.3 Phone microphone to desktop virtual microphone

1. Oboe input is Float mono and output Float stereo; full duplex adds one nonblocking extra input read of up to 2048 frames at crates/phone/src/android/oboe_adapter.cpp:35-43,59-104.
2. Rust sample ring is 9600 f32 samples (200ms), block ring 200 entries, block size 2048; full rings drop the block and set gap at crates/phone/src/audio.rs:13-18,125-155,316-338.
3. Engine processes at most 32 capture blocks per event; blocks older than 40ms are dropped; gap resets partial frame; samples are sanitized and encoded at 480-frame boundaries at crates/phone/src/engine.rs:494-560.
4. MediaSender caps at min(path MTU, 1100), yields once if both pending Bytes are shared, and drops frame if neither slot is unique at crates/core/src/transport.rs:388-425. Outbox increments dropped counter at crates/phone/src/engine.rs:564-594.
5. Desktop ignores datagrams without receiver; demand ring has 8 entries; stale demand >40ms clears receiver/pending PCM/voice; fill_mic is wrapped in 40ms timeout and decodes 480 frames ahead with voice worker or 120 without at crates/desktop/src/stream.rs:778-839,924-961.
6. Desktop PCM ring capacity 4096 mono f32 at crates/core/src/pcm.rs:3-11; PipeWire virtual source node.latency 512/48000 at crates/desktop/src/audio/pipewire/mod.rs:245-287; Pulse creates null sink and remap source at crates/desktop/src/audio/pulse/mod.rs:214-255; WASAPI render is 32-bit float 48kHz stereo shared 20ms and duplicates mono to both channels at crates/desktop/src/audio/wasapi/mod.rs:172-207,532-571.

### 5.4 Opus and voice DSP

Encoder uses libopus through opusic_c at 48kHz, LowDelay application, complexity 7, VBR on, VBR constraint on, DTX off, with bitrate 80k mic and 192k playback; congestion reduces by 4/5 after >1s and recovers by 5/4 after >10s at crates/core/src/media/codec.rs:34-97 and crates/core/src/protocol.rs:59-68. Decoder uses complexity 5, enforces 480-sample duration, passes empty packet for concealment, and uses FEC false at crates/core/src/media/codec.rs:149-188.

Desktop voice pipeline order is validate, optional bypass, toggleable 80Hz high-pass, attenuation-limited denoiser, three-band EQ, VAD downward expander (-18dB floor, 120ms hold), auto level/compressor/limiter (-1dBFS ceiling), clamp to -1..1 in crates/desktop/src/audio/voice/worker.rs. RNNoise scales by 32768 and returns its voice-activity probability (reused by the expander; sidechain RNNoise when another denoiser is active); DeepFilterNet uses DeepFilterNet3_onnx.tar.gz with native attenuation limit from SuppressionLevel (Light 9dB / Balanced 18dB / Max 100dB), thresholds -15,35,35, hop 480, model and pristine copies in crates/desktop/src/audio/voice/suppression.rs. DPDFNet is parked (not in ALGORITHMS or shipped): Tract's bidirectional-GRU lowering diverges from ONNX Runtime inside the full 48kHz graph although isolated nodes match. EQ bands are low shelf 200Hz, peak 1200Hz, high shelf 5000Hz with 2400-sample ramp at crates/desktop/src/audio/voice/worker.rs:338-350. Auto level target -16dBFS, 0..18dB, 0.03/0.12 dB per frame; compressor threshold -10dB, ratio 2.5, knee 6, 10ms RMS, 15ms attack, 150ms release; expander hold 120ms, 5ms attack, 200ms release to -18dB at crates/desktop/src/audio/voice/worker.rs:16-31,104-246.

### 5.5 External subprocesses and drivers

| Invocation | Behavior | Source |
|---|---|---|
| systemctl --user is-enabled omamic and is-active omamic | doctor service probe, blocking output, no timeout | crates/desktop/src/doctor.rs:126-153 |
| systemctl is-active for ufw, firewalld, nftables, avahi-daemon | doctor unit probes | crates/desktop/src/doctor.rs:122-124,201-211,304-307 |
| pactl info, pactl list sources | doctor audio probe; virtual mic detected by description prefix | crates/desktop/src/doctor.rs:156-199 |
| firewall-cmd --query-port 47165/udp | doctor firewalld probe | crates/desktop/src/doctor.rs:253-273 |
| nft list ruleset | doctor nftables probe | crates/desktop/src/doctor.rs:276-301 |
| omamic.exe sibling | wrapper forwards args, CREATE_NO_WINDOW, stderr redirected, child discarded | crates/desktop/src/bin/omamicw.rs:6-15 |
| omamic-drvinst install/bind/remove | SetupAPI node creation, INF bind, removal; exit 2 on reboot required | crates/desktop/src/bin/omamic-drvinst.rs:72-246 |

Doctor uses Command::new(program).args(args).output() with no timeout, kill, env override, or stderr handling at crates/desktop/src/doctor.rs:112-115. The audio engine itself does not spawn pactl or a sound server; Pulse uses NOAUTOSPAWN at crates/desktop/src/audio/pulse/mod.rs:59-87.

### 5.6 Unsafe, raw FFI, and manual layout inventory

Workspace lints deny undocumented unsafe blocks and multiple unsafe operations per block at Cargo.toml:12-14 and per-crate lints at crates/core/Cargo.toml:30-31, crates/desktop/Cargo.toml:46-47, crates/phone/Cargo.toml:26-27.

| Area | Mechanics | Source |
|---|---|---|
| Socket QoS | raw libc setsockopt IPPROTO_IP IP_TOS value 46<<2; return ignored; no IPv6 path | crates/core/src/transport.rs:39-62 |
| Wake | eventfd, File::from_raw_fd, 8-byte write/read, AsyncFd::register | crates/core/src/wake.rs:22-49,75-81 |
| Linux priority | gettid, setpriority -11, RealtimeKit D-Bus fallback | crates/desktop/src/platform.rs:19-45 |
| Windows priority | AvSetMmThreadCharacteristicsW with "Pro Audio" | crates/desktop/src/platform.rs:46-65 |
| Windows storage | CryptProtectData/UnprotectData with raw blobs and LocalFree; MoveFileExW | crates/desktop/src/platform.rs:142-243 |
| Pulse signals | atomic store plus raw 8-byte eventfd write in handler; signal install; poll | crates/desktop/src/audio/pulse/mod.rs:342-353,365-400 |
| WASAPI | raw event HANDLE, unsafe impl Send/Sync, COM GetBuffer/from_raw_parts, console handler, WaitForMultipleObjects INFINITE | crates/desktop/src/audio/wasapi/mod.rs:31-69,105-169,215-220,386-389,584-586; crates/desktop/src/audio/wasapi/capture.rs:69-137 |
| Devices IPC | getuid, TOKEN_USER alignment buffer, SID conversion, security descriptor SDDL, unsafe Send/Sync for descriptor | crates/desktop/src/devices.rs:267-268,287-319,344-353,409-465 |
| Approval COM | PCWSTR, c_void, IID out pointers, RegSetKeyValueW, CoIncrementMTAUsage, CoRegisterClassObject | crates/desktop/src/approval.rs:303-403 |
| Driver helper | SetupAPI node/device/instance FFI and manual UTF-16 buffers | crates/desktop/src/bin/omamic-drvinst.rs:26-236 |
| Android ABI | repr(C) Info and Fns, dlsym, transmute_copy, raw open/start/info/close | crates/phone/src/android/mod.rs:8-82,92-156 |
| Android bridge | stable Box Bridge pointer passed as c_void; raw capture/render callbacks build slices/mutable refs | crates/phone/src/audio.rs:88-99,192-211,288-401 |
| Android log | raw __android_log_write in Rust UI and Android module | crates/phone/src/ui/core.rs:88-103; crates/phone/src/android/mod.rs:165-175 |
| Host stub | unsafe Device::open stub returns None on non-Android | crates/phone/src/host.rs:9-35 |

### 5.7 Blocking and latency audit

Blocking work in async or shared paths includes: synchronous UDP bind and endpoint construction in async listen at crates/desktop/src/server.rs:161-164; computer_name may read /proc/sys/kernel/hostname at crates/desktop/src/server.rs:28-35; mDNS ServiceDaemon creation and registration at crates/desktop/src/discovery.rs:13-30; getrandom in pairing at crates/desktop/src/server.rs:530-540; Encoder/Receiver construction on runtime at crates/desktop/src/stream.rs:275-295,597-608; Windows COM and registry operations in async approval at crates/desktop/src/approval.rs:369-470; marker file write in async welcome at crates/desktop/src/notification.rs:23-24; native Audio::open and Oboe close inside async engine at crates/phone/src/engine.rs:882-933,458-469,629-633; Device::info in status/fault paths at crates/phone/src/engine.rs:1277-1315,1623-1657; blocking_send and 30s recv_timeout in Engine::request at crates/phone/src/engine.rs:400-412; condvar waits in next_batch, changes, and pairing next_state at crates/phone/src/ui/core.rs:230-248, crates/phone/src/engine.rs:286-304, crates/phone/src/pairing.rs:167-175; doctor Command::output at crates/desktop/src/doctor.rs:112-115. Control::fill_to applies the 5s deadline only after the first byte, so first-byte stall has no application timeout at crates/core/src/transport.rs:372-384.

### 5.8 Failure and degradation

| Failure | Result | Source |
|---|---|---|
| Pulse unavailable or named pipewire | fall back to PipeWire | crates/desktop/src/audio/mod.rs:38-47; crates/desktop/src/audio/pulse/mod.rs:198-204 |
| Capture route open fail | start without capture; playback waits | crates/desktop/src/stream.rs:637-658 |
| Virtual mic unavailable | mic start RouteConflict; Windows render failure clears mic_available only | crates/desktop/src/stream.rs:581-584; crates/desktop/src/audio/wasapi/mod.rs:395-405 |
| Bad Opus packet | receiver concealment; desktop and phone ignore push errors | crates/core/src/media/codec.rs:149-188; crates/core/src/media/receiver.rs:294-298; crates/desktop/src/stream.rs:778-789 |
| Sequence jump >=16 | clear receiver, increment generation, reprocess | crates/core/src/media/receiver.rs:169-176 |
| Network stall >80ms | clear and silence | crates/core/src/media/receiver.rs:336-340 |
| Desktop capture overflow | backend stops pushing; no gap marker | crates/desktop/src/audio/mod.rs:60-65 |
| Phone packet ring overflow | silent drop, no counter | crates/phone/src/audio.rs:250-261 |
| Phone capture overrun | drop block, set gap, engine resets partial frame | crates/phone/src/audio.rs:327-336; crates/phone/src/engine.rs:512-517 |
| Missing DFN model | ApplyVoice Unsupported; saved unavailable suppression downgraded to None at mic start | crates/desktop/src/server.rs:409-415; crates/desktop/src/stream.rs:585-594 |
| Voice worker error | dry PCM, disable, backoff 2..32s, runtime Bypassed or Recovering | crates/desktop/src/audio/voice/worker.rs:518-528,631-700 |
| Duplex open fail | try mic-only then output-only; record per-direction error | crates/phone/src/engine.rs:985-1017 |

## 6. External Integrations & Background Workers

### 6.1 QUIC, TLS, and identity verification

All endpoints bind a UDP socket, enable only QUIC version 1, and use quinn::TokioRuntime at crates/core/src/transport.rs:13-37. TLS is 1.3 only with ALPN omamic/1 and no early data at crates/core/src/transport.rs:162-175,301-308. The server PhoneVerifier requires an empty chain, uses the leaf as its own root, and only waives certificate validity-time errors for clock drift at crates/core/src/transport.rs:90-140. ProvisionalDesktopVerifier requires empty chain and cert length <=4096 and also waives only validity-time errors at crates/core/src/transport.rs:179-242. PinnedDesktopVerifier requires exact bytes equal to the pinned certificate and ignores name, OCSP, and time at crates/core/src/transport.rs:244-299. Peer certificate extraction requires exactly one certificate at crates/core/src/transport.rs:311-320. There is no blanket accept-any-certificate verifier; application trust is checked separately at crates/desktop/src/server.rs:261-281 and crates/phone/src/engine.rs:1101-1104.

### 6.2 mDNS and NSD discovery

Desktop only publishes _omamic._udp.local. with instance name, host omamic-<first16 fingerprint>.local., TXT v=1 and id=full fingerprint, enable_addr_auto at crates/desktop/src/discovery.rs:5-30. The presence of OMAMIC_DISABLE_DISCOVERY disables publication regardless of value at crates/desktop/src/discovery.rs:6-8. Registration failure aborts engine startup and Drop shuts down the daemon at crates/desktop/src/discovery.rs:25-38 and crates/desktop/src/server.rs:181-188.

Android uses two NsdManager browsers on omamic-nsd HandlerThread: screen discovery and quiet reconnect discovery at android/app/src/main/java/audio/omamic/EffectSink.kt:44-72 and android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:46-54. Discovery is continuous while wanted; start is idempotent, refresh is stop/start, stale listeners and services beyond 64 are ignored, unexpected stops restart when wanted at android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:75-124,315-334. API 34+ uses ServiceInfoCallback with 100ms staged burst flush at android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:195-235; older versions resolve serially with 5s timeout at android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:237-285. Parsing requires version 1-3 digits, 64 lowercase hex fingerprint, port 1024..65535, excludes any-local and multicast addresses, sorts IPv4 before IPv6, keeps scope IDs, caps endpoints at 16 and name at 64 at android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:21-24,287-312. Screen discovery results are staged in AtomicReference and flushed every 250ms; reconnect discovery keeps only the selected compatible computer at android/app/src/main/java/audio/omamic/EffectSink.kt:62-72,79-117.

### 6.3 USB tether discovery

USB checks run on SupervisorJob plus Dispatchers.Default with a CONFLATED trigger; the loop follows USB, receives a trigger, then delays 1000ms at android/app/src/main/java/audio/omamic/EffectSink.kt:74-98. TETHER_STATE_CHANGED and USB_STATE broadcasts trigger checks; API 33+ receiver is exported at android/app/src/main/java/audio/omamic/EffectSink.kt:118-128,309-312. Interface enumeration filters up, non-loopback rndis/usb/ncm IPv4 interfaces with prefix 1..32 at android/app/src/main/java/audio/omamic/UsbRoutes.kt:28-57. Raw mDNS uses 224.0.0.251:5353, reuseAddress, TTL 1, SO_TIMEOUT 600ms, two sends per interface with 600ms receive window each at android/app/src/main/java/audio/omamic/UsbMdns.kt:13-42. Response parser allows at most 128 records and 32 pointer jumps and accepts only matching A/IN/4-byte answers at android/app/src/main/java/audio/omamic/UsbMdns.kt:64-118. USB endpoint preference and link classification are in Rust at crates/phone/src/ui/usb.rs:13-79.

### 6.4 Local IPC

Desktop devices IPC is newline-delimited JSON with Devices, Forget, ForgetAll requests at crates/desktop/src/devices.rs:13-33. Server reads at most 4096 bytes and each handler has 5s timeout at crates/desktop/src/devices.rs:184-189,224-228. Linux socket path is XDG_RUNTIME_DIR/omamic/omamic.sock with fallback to state directory; peer UID must equal getuid at crates/desktop/src/devices.rs:231-239,260-280. Windows pipe is named omamic-<SID>, client checks owner SID, server SDDL is O:SID D:P(A;;GA;;;SID) with reject_remote_clients true at crates/desktop/src/devices.rs:284-465. Linux accept errors retry after 100ms; Windows pipe connect errors retry immediately at crates/desktop/src/devices.rs:269-276,480-493. ForgetAll stops at first error so partial forget is possible at crates/desktop/src/devices.rs:204-214.

### 6.5 Notifications and approval integration

Linux welcome notification uses org.freedesktop.Notifications with empty actions and expiry -1; success marker is a file named welcomed and failure is retried next start at crates/desktop/src/notification.rs:10-60. Linux approval requests actions and body-markup, uses urgency 2, allow/deny actions, expiry 0, subscribes to all signals and filters ActionInvoked and NotificationClosed for the matching ID at crates/desktop/src/approval.rs:130-215. Terminal fallback uses one process-lifetime stdin thread and channel capacity 1 at crates/desktop/src/approval.rs:76-114. Windows toast uses AppUserModelId omamic, CLSID BFD99F34-90AE-4D6D-A33A-6EB4D6FCC2A4, HKCU registration, one pending slot, 60s expiry, and activation arguments allow/deny id at crates/desktop/src/approval.rs:258-470.

### 6.6 Retry, rate limiting, and caching policies

| Policy | Exact behavior | Source |
|---|---|---|
| QUIC liveness | 10s idle, 3s keepalive | crates/core/src/transport.rs:81-86 |
| Incoming connections | 8 per 1s, max 16 workers, retry unvalidated | crates/desktop/src/server.rs:194-217 |
| Pairing attempts | 5 per 30s, one prompt | crates/desktop/src/pairing.rs:75-91 |
| Control records | 32 per 1s | crates/core/src/transport.rs:349-370 |
| Phone initial retry | 500ms when desired and active | crates/phone/src/engine.rs:1254-1257 |
| Phone reconnect | 1s,2s,4s,8s,15s plus 0..249ms jitter | crates/phone/src/engine.rs:1660-1690 |
| UI reconnect | 2,4,8,16s seen; 60s unseen | crates/phone/src/ui/update.rs:875-910 |
| Ownership poll | 1s interval and 1s RPC limit | crates/phone/src/engine.rs:604-605,1613-1620 |
| Audio discontinuity recovery | at most 3 in 10s | crates/phone/src/engine.rs:1569-1583 |
| Backend reconnect | 250ms << attempt to 8s, 25% jitter, reset after 30s | crates/desktop/src/audio/mic.rs:59-74 |
| last_seen write | once per 24h | crates/core/src/session.rs:34-36,101-110 |
| Discovery cache | in-memory only, no TTL | android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:55-68 |
| Status cache | latest settled version; telemetry-only changes suppressed | crates/phone/src/engine.rs:204-213,237-251 |
| Retry-After | none; no HTTP client in these paths | crates/desktop/src/doctor.rs:148-152; android/app/src/main/java/audio/omamic/EffectSink.kt:301-305 |

### 6.7 Background workers

Desktop workers: omamic-engine joined; connection workers in JoinSet; devices task aborted but not awaited; welcome detached; stdin thread process-lifetime; voice worker joined in drop but retire detaches; Windows omamic-devices unjoined at crates/desktop/src/server.rs:82-107,173-223 and crates/desktop/src/approval.rs:78-93 and crates/desktop/src/audio/voice/worker.rs:569-737 and crates/desktop/src/audio/wasapi/mod.rs:453-469.

Phone workers: engine joined only in Drop; control, pump, tick, pairing observer all unjoined; engine watcher joined by EngineHandle::close; Pairing worker joined on last Arc drop at crates/phone/src/engine.rs:365-423 and crates/phone/src/ui/core.rs:173-269,404-455,590-682 and crates/phone/src/pairing.rs:124-193. Android pull executor, NSD thread, and coroutine scopes are never shut down at android/app/src/main/java/audio/omamic/Core.kt:23,92-96 and android/app/src/main/java/audio/omamic/EffectSink.kt:44-47,75-129.

## 7. Persistence & Configuration

### 7.1 Desktop storage

State directory is LOCALAPPDATA/omamic on Windows, otherwise XDG_STATE_HOME/omamic or HOME/.local/state/omamic at crates/desktop/src/platform.rs:7-15. Identity file is identity.json with version 1, cert bytes, private key bytes, trust registry, bind address; deny_unknown_fields at crates/desktop/src/identity.rs:14-22. Encoded identity limit is 32768 bytes and stored limit 65536 to allow DPAPI overhead at crates/desktop/src/identity.rs:10-12. Loading verifies symlink metadata, private regular file, size limit, unprotect, decode, and version at crates/desktop/src/identity.rs:75-107. Missing identity generates a self-signed omamic.local certificate and binds 0.0.0.0:47165 at crates/desktop/src/identity.rs:92-104. Saving uses atomic same-directory temp file, file sync, rename, and parent sync; Windows uses MoveFileExW with replace and write-through at crates/desktop/src/platform.rs:126-169. Windows identity bytes are DPAPI-protected user-scoped with CRYPTPROTECT_UI_FORBIDDEN at crates/desktop/src/platform.rs:179-243. Unix directories are 0700 and files 0600 at crates/desktop/src/platform.rs:81-112. agent.lock is created with private options and try_lock at crates/desktop/src/identity.rs:59-73. settings.json is read with limit 4096 and any deserialization error silently falls back to defaults at crates/desktop/src/settings.rs:44-55. Welcome marker is a zero-byte file at crates/desktop/src/notification.rs:12-24.

### 7.2 Phone storage

Phone registry is opaque JSON bytes with version 1, max 32000 bytes, max 16 known desktops, exact certificate dedup, and 64-char name truncation at crates/phone/src/identity.rs:8-9,44-85,144-167. Registry fields are registry_version, certificate, private_key, desktop, endpoint, known_desktops at crates/phone/src/identity.rs:51-61. Registry::open only checks version, does not deny unknown fields, and rewrite serializes only declared fields at crates/phone/src/identity.rs:69-85. Address updates return None without rewrite when unchanged at crates/phone/src/identity.rs:194-215. Android stores bytes in noBackupFilesDir/identity.gcm using AtomicFile, AES/GCM/NoPadding, 12-byte IV, 128-bit tag, 32768-byte plaintext limit, key alias omamic.identity in AndroidKeyStore at android/app/src/main/java/audio/omamic/IdentityStore.kt:37-79,114-136. All registry operations are synchronized on one process monitor at android/app/src/main/java/audio/omamic/IdentityStore.kt:27-106. Android DataStore preferences file is named "preferences" at android/app/src/main/java/audio/omamic/Preferences.kt:16.

### 7.3 Config discovery and persistence

Desktop settings load from state directory settings.json, CLI --mirror overrides route and --trusted/--untrusted override trusted for one run at crates/desktop/src/settings.rs:44-45 and crates/desktop/src/audio/pipewire/mod.rs:78-83 and crates/desktop/src/audio/pulse/mod.rs:413-426 and crates/desktop/src/audio/wasapi/mod.rs:390-443. Saves happen after successful route or voice apply and use atomic write plus parent sync at crates/desktop/src/stream.rs:355-388,470-480 and crates/desktop/src/settings.rs:63-66. Phone preferences load via Effect::LoadPrefs and write via Effect::WritePrefs at crates/phone/src/ui/effect.rs:44-60 and android/app/src/main/java/audio/omamic/EffectSink.kt:161-172. There is no SQL database; all persistence is JSON or encrypted JSON bytes.

### 7.4 Complete config audit table

Desktop settings.json:

| Field | Type | Default | Actually read/enforced | Source |
|---|---|---|---|---|
| revision | u64 | 0 | Yes; optimistic concurrency for ApplySettings and ApplyVoice | crates/desktop/src/settings.rs:12,23-31; crates/desktop/src/stream.rs:696-742 |
| route | Option Route | None, effective Mirror default | Yes; startup route, CLI override, apply validation | crates/desktop/src/settings.rs:13,25-31; crates/desktop/src/audio/pipewire/mod.rs:79-82 |
| label | Option String | None | Yes; remember chosen output label | crates/desktop/src/settings.rs:15,30; crates/desktop/src/server.rs:625-634 |
| voice | VoiceSettings | Default | Yes; loaded into Ports and voice worker | crates/desktop/src/settings.rs:17,29; crates/desktop/src/audio/pipewire/mod.rs:112 |
| trusted | bool | true | Yes but contradicts documented prompt flow | crates/desktop/src/settings.rs:6-7,21,31; crates/desktop/src/server.rs:447-451 |

Desktop identity.json:

| Field | Type | Default | Read/enforced | Source |
|---|---|---|---|---|
| registry_version | u8 | 1 | Yes; rejects other versions | crates/desktop/src/identity.rs:16,99-103 |
| certificate | Vec u8 | generated DER cert | Yes; TLS server cert | crates/desktop/src/identity.rs:17,92-104; crates/desktop/src/server.rs:162-164 |
| private_key | Vec u8 | generated DER key | Yes | crates/desktop/src/identity.rs:18,96-99 |
| trust | Trust | empty | Yes; authorization | crates/desktop/src/identity.rs:19,97-99; crates/desktop/src/pairing.rs:109-111 |
| bind | SocketAddr | 0.0.0.0:47165 | Yes for QUIC bind; doctor ignores it | crates/desktop/src/identity.rs:20,101; crates/desktop/src/server.rs:162-168; crates/desktop/src/doctor.rs:225-280 |

Phone engine Settings:

| Field | Type | Default | Read/enforced | Source |
|---|---|---|---|---|
| mic | bool | false | Yes; desired direction | crates/phone/src/engine.rs:20,42-61 |
| playback | bool | false | Yes | crates/phone/src/engine.rs:22 |
| muted | bool | false | Yes; mic stream restart | crates/phone/src/engine.rs:24,887-908 |
| playback_gain | f32 | 1.0 | Yes; validated finite 0..2 | crates/phone/src/engine.rs:26,78-83; crates/phone/src/engine.rs:540 |
| input | i32 | 0 | Yes; validated >=0, used as device id | crates/phone/src/engine.rs:28,83,993-994 |
| source | i32 | 0 | Yes; must be 0,1,5,6,7,9,10 | crates/phone/src/engine.rs:30,62-63,81 |
| output | i32 | 0 | Yes; validated >=0 | crates/phone/src/engine.rs:32,84,993-994 |
| reconnect | bool | true | Yes; supervisor auto retry | crates/phone/src/engine.rs:34,1269 |
| takeover | Option u64 | None | Yes; ownership handoff generation | crates/phone/src/engine.rs:36,860-881 |
| raw_supported | bool | false | Yes in capture source choice but never set by UI | crates/phone/src/engine.rs:38,91-109; crates/phone/src/ui/update.rs:101-111 |
| headset_ids | Vec i32 | empty | Length validated only; never used to open devices | crates/phone/src/engine.rs:40,82,988-1001 |

Android DataStore preferences:

| Key | Type | Default | Read/enforced | Source |
|---|---|---|---|---|
| source | int | 0 | Yes; validated by isCaptureSource in read | android/app/src/main/java/audio/omamic/Preferences.kt:16,82-90 |
| playback_gain | float | 1.0 | Yes; finite and coerced 0..2 | android/app/src/main/java/audio/omamic/Preferences.kt:17,83-90 |
| reconnect | bool | true | Yes | android/app/src/main/java/audio/omamic/Preferences.kt:18,86 |
| trusted | bool | true | Yes | android/app/src/main/java/audio/omamic/Preferences.kt:19,99-103 |

VoiceSettings fields:

| Field | Type | Default | Read/enforced | Source |
|---|---|---|---|---|
| suppression | Suppression | None | Yes | crates/core/src/protocol.rs:301-329; crates/desktop/src/audio/voice/suppression.rs:35-59 |
| auto_level | bool | false | Yes | crates/core/src/protocol.rs:306; crates/desktop/src/audio/voice/worker.rs:104-125 |
| eq_db | i8[3] | 0,0,0 | Yes; bounded -12..12 on decode | crates/core/src/protocol.rs:309,432-437 |
| input_sensitivity | InputSensitivity | Off | Yes; Manual bounded -60..-20 | crates/core/src/protocol.rs:312-329,440-445 |

Environment variables:

| Variable | Effect | Source |
|---|---|---|
| OMAMIC_DISABLE_DISCOVERY | Presence disables mDNS publish | crates/desktop/src/discovery.rs:6-8 |
| OMAMIC_DATA_DIR | First model search path for DFN | crates/desktop/src/audio/voice/suppression.rs:8-25 |
| XDG_DATA_HOME / HOME | DFN model fallback under omamic | crates/desktop/src/audio/voice/suppression.rs:9-24 |
| XDG_STATE_HOME / HOME | Desktop state dir fallback | crates/desktop/src/platform.rs:7-15 |
| LOCALAPPDATA | Windows state dir | crates/desktop/src/platform.rs:8-9 |
| HOSTNAME / COMPUTERNAME | mDNS instance name source | crates/desktop/src/server.rs:28-35 |
| JOURNAL_STREAM | Logging journal detection | crates/desktop/src/log.rs:36-64 |
| OMAMIC_LOG | Exactly debug enables debug lines | crates/desktop/src/log.rs:29-33 |
| OMAMIC_ANDROID_MIN_API / TARGETS / NDK_VERSION / CMAKE_MAKE_PROGRAM | Android build overrides | android/app/build.gradle.kts:11-14 |
| OMAMIC_ADMOB_APP_ID / BANNER_ID | Play release IDs | android/app/build.gradle.kts:15-17,348-375 |
| OMAMIC_AUDIT_DIR / SCENARIO | Ignored offline voice audit control | crates/desktop/src/audio/voice/audit.rs:82-100 |

### 7.5 Frozen-type and JSON workarounds

Control messages are length-prefixed JSON rather than a binary struct at crates/core/src/protocol.rs:360-387. Desktop identity and trust are JSON with deny_unknown_fields at crates/desktop/src/identity.rs:14-22 and crates/core/src/session.rs:38-51. Phone registry is JSON bytes crossing UniFFI as opaque Vec u8 and is explicitly documented as unchanged since 0.1.0, but it does not deny unknown fields at crates/phone/src/identity.rs:44-85. PipeWire default-sink metadata is JSON parsed into a minimal private struct with silent failure on malformed input at crates/desktop/src/audio/pipewire/capture.rs:209-237. Discovery endpoints cross Kotlin/Rust as strings rather than typed addresses at crates/phone/src/ui/model.rs:87-96 and crates/phone/src/ui/update.rs:808-816.

## 8. UI / Tray / External Interface

### 8.1 Phone UI architecture

The phone UI is Elm-shaped: Event in, pure update mutating Model and returning Effects, UiView out, all in Rust at crates/phone/src/ui/mod.rs:1-14 and crates/phone/src/ui/update.rs:6-8. The Kotlin shell renders UiView and executes effects; it never computes state at android/app/src/main/java/audio/omamic/SessionUi.kt:8-95. The shell pulls batches on one thread; a second next_batch caller panics by design at crates/phone/src/ui/core.rs:214-248. Effects are queued losslessly in an unbounded Vec with warning at 128 and error telemetry at 1024 at crates/phone/src/ui/core.rs:136-145,349-358. View version advances only when settled content changes; per-packet readings do not bump version at crates/phone/src/ui/core.rs:336-359 and crates/phone/src/ui/model.rs:56-73.

### 8.2 State binding and render triggers

MainActivity collects vm.view with collectAsStateWithLifecycle and passes UiView into DevicesApp at android/app/src/main/java/audio/omamic/MainActivity.kt:60-70. DevicesApp derives UiState and Snapshot from the view and renders Home, Computers, and Settings screens at android/app/src/main/java/audio/omamic/DevicesApp.kt:53-70,176-330. SessionViewModel forwards every user action as Core.process(Event) at android/app/src/main/java/audio/omamic/SessionViewModel.kt:18-56. SettingsScreen polls refreshReadings every 500ms in a LaunchedEffect at android/app/src/main/java/audio/omamic/SettingsScreen.kt:69-73. The microphone level callback is used by VoiceControls when a manual sensitivity threshold is shown at android/app/src/main/java/audio/omamic/VoiceControls.kt:42-44,105-107.

### 8.3 Foreground service and notification

SessionService is a foreground service with microphone and mediaPlayback types and stopWithTask false at android/app/src/main/AndroidManifest.xml:17-20. START requires settings with mic or playback, requires RECORD_AUDIO for mic, promotes foreground, and sends Event.ServiceStarted at android/app/src/main/java/audio/omamic/SessionService.kt:94-121. MUTE sends Event.ServiceMute at android/app/src/main/java/audio/omamic/SessionService.kt:115. STOP only calls removeForeground and stopSelf at android/app/src/main/java/audio/omamic/SessionService.kt:116-119. Notification title follows ServiceState and actions include Stop and optionally Mute at android/app/src/main/java/audio/omamic/SessionService.kt:140-176. Wake lock and two Wi-Fi locks are held exactly while audio flows, setReferenceCounted false, and released in onDestroy at android/app/src/main/java/audio/omamic/SessionService.kt:30-74,126-130. Audio device removal is reported as Event.DevicesRemoved at android/app/src/main/java/audio/omamic/SessionService.kt:25-29.

### 8.4 Desktop interface surface

Desktop has no tray implementation; its external UI surface is D-Bus notifications, Windows toasts, terminal prompts, and the devices CLI at crates/desktop/src/notification.rs:28-60 and crates/desktop/src/approval.rs:130-470 and crates/desktop/src/devices.rs:71-125. The Play Android flavor adds AdMob banner and UMP consent UI at android/app/src/main/java/audio/omamic/Ads.kt:31-137; the FOSS flavor has no-op Ads, AdBanner, and StoreOptions at android/app/src/foss/java/audio/omamic/Ads.kt:5-14. The privacy policy explicitly describes Play ads at PRIVACY.md:9-25.

### 8.5 UniFFI surface

Phone lib.rs sets up scaffolding, exports protocol_version, default_port, mdns_host, and many remote types at crates/phone/src/lib.rs:42-143. UiCore, Engine, Pairing, and registry functions are exported objects/functions at crates/phone/src/ui/core.rs:148-269, crates/phone/src/engine.rs:262-323, crates/phone/src/pairing.rs:74-193, and crates/phone/src/identity.rs:99-215. Binding generation uses the same static archive that the app links at android/app/build.gradle.kts:240-275.

## 9. Build, Dependencies, CI & Test Inventory

### 9.1 Workspace and profiles

Workspace members are crates/* with default members core and desktop, resolver 3, version 0.5.0, edition 2024, Rust 1.99, GPL-3.0-or-later at Cargo.toml:1-10. dist inherits release with thin LTO and one codegen unit at Cargo.toml:32-35. Development wildcard package profile sets opt-level 2 and line-tables-only for all dependencies at Cargo.toml:37-40; tract-core additionally sets debug-assertions false at Cargo.toml:42-47. Windows MSVC x86_64 uses +crt-static and a CMake toolchain that sets OPUS_STATIC_RUNTIME ON at .cargo/config.toml:1-8 and .cargo/static-crt.cmake:1. Toolchain is pinned to 1.99.0 minimal with rustfmt, clippy, llvm-tools at rust-toolchain.toml:1-4; mise pins Rust 1.99.0 but Mr. Boxington is latest at mise.toml:1-3.

Android defaults are compile/target SDK 37, build tools 36.0.0, NDK 28.2.13676358, CMake 3.22.1, min SDK 23, version code 5, version name 0.5.0 at android/app/build.gradle.kts:11-46; play flavor raises min SDK to at least 24 at android/app/build.gradle.kts:60-66. ABIs default arm64-v8a and x86_64 at android/app/build.gradle.kts:12-14. Native CMake uses C++17, links Rust static archive plus Oboe and log, enables section GC and 16KiB pages at crates/phone/src/android/CMakeLists.txt:1-38. Gradle invokes cargo ndk build --locked -p omamic-phone with reproducible path remapping at android/app/build.gradle.kts:142-196. Nix supports only x86_64-linux and uses locked nixpkgs rather than the toolchain pin at flake.nix:8-18,51-69 and rust-toolchain.toml:1-4.

### 9.2 Dependency audit

| Dependency | Declaration | Real use | Audit |
|---|---|---|---|
| omamic-core | desktop and phone path dep | crates/desktop/src/cli.rs:1; crates/phone/src/engine.rs:4-10 | Used |
| rtrb | 0.4.1 in all three | crates/core/src/pcm.rs:1-11; crates/phone/src/audio.rs:5 | Used |
| quinn | 0.11.12 with runtime-tokio, rustls-ring | crates/core/src/transport.rs:13-35 | Used |
| rustls | 0.23.46 std+ring | core transport | Used in core; desktop direct dep source-unused |
| tokio | 1.54.1 with many features | runtime and I/O | signal feature unused |
| serde / serde_json | derive and plain | protocol, settings, identity | Used |
| bytes | 1.12.2 | crates/core/src/transport.rs:390-423 | Used |
| opusic-c | 1.6.1 with dred | codec | Used; DRED API never called |
| rubato | 5.1.0 | receiver | Used; duplicate 0.14.1 arrives through DeepFilterNet |
| audioadapter-buffers | 5.2.0 | receiver | Used |
| sha2 | 0.11.1 | session | Used |
| rcgen | 0.14.10 | identity and tests | Used |
| getrandom | 0.4.3 | nonces/retry | Used |
| nnnoiseless | 0.5.2 | suppression | Used |
| tract-core, tract-onnx, tract-pulse, tract-hir | exact 0.21.4 pins | df::tract used; tract-onnx also direct for DPDFNet | tract-onnx used |
| rustfft | 6.4.1 | suppression | Used; DPDFNet STFT at 16 kHz |
| ndarray | 0.15.6 | suppression | Used |
| deep_filter | git rev d375b2d... | suppression | Used |
| mdns-sd | 0.22.0 | discovery | Used |
| pipewire / libpulse-binding / libc / zbus / futures-lite | Linux target deps | backends and approval | Used on Linux |
| wasapi / windows-sys / windows | Windows target deps | WASAPI, COM, DPAPI, IPC | Used on Windows |
| windows-core | 0.62.2 | code uses windows::core | source-unused direct dep |
| time / proptest | core dev deps | tests | Used |
| uniffi | 0.32.2 | phone exports and bindgen | Used |

Duplicate lockfile versions include bit-set, bit-vec, getrandom, hashbrown, itertools, nom, rand, rand_core, rubato, shlex, syn, thiserror, and windows-sys at Cargo.lock:258-300,857-926,970-996,1297-1315,1816-1862,1978-2001,2237-2248,2367-2399,2464-2503,3275-3291. Only one TLS stack, Rustls through Quinn, is declared at Cargo.toml:19-24. Hand-written hex encoding duplicates transitive hex at crates/core/src/protocol/types.rs:12-25 and Cargo.lock:933-935.

### 9.3 CI, packaging, and policy

The only workflow triggers on tags v* and has no PR or branch test pipeline at .github/workflows/release.yml:6-9. Lint runs brand grep, cargo fmt --check, and cargo clippy --workspace --all-targets --locked without --all-features or -D warnings at .github/workflows/release.yml:15-37. Linux builds x86_64 dist, fetches model, packages tarball/DEB/RPM at .github/workflows/release.yml:39-69. Windows builds and packages installer but does not sign it despite header comment at .github/workflows/release.yml:1-5,71-91. Android uses stable toolchain, builds only assembleFossRelease, and signs with provided or ephemeral key at .github/workflows/release.yml:93-137. Publish verifies tag against workspace version and artifacts named in docs, generates SHA256SUMS, creates release at .github/workflows/release.yml:143-180.

Packaging drift: CMake installs systemd unit to lib/systemd/user at packaging/linux/CMakeLists.txt:9-14 while both PKGBUILDs read share/systemd/user at packaging/arch/PKGBUILD:19-25 and packaging/aur/PKGBUILD:19-25. The two PKGBUILDs have different x86_64 checksums for the same URL at packaging/arch/PKGBUILD:14-17 and packaging/aur/PKGBUILD:14-17. Both declare aarch64 but CI builds only x86_64 at packaging/arch/PKGBUILD:8 and .github/workflows/release.yml:39-48. Agent install guide claims Windows system tray at docs/agents-install.md:99-105 but the launcher is a hidden windowless process at crates/desktop/src/bin/omamicw.rs:1-15. Inno Setup fallback version is 0.1.0 while workspace is 0.5.0 at packaging/windows/omamic.iss:1-8 and Cargo.toml:6-10.

cargo-deny ignores five advisories and is not run by CI at deny.toml:4-11 and .github/workflows/release.yml:15-180. Contrast audit script exists but is not wired into CI at scripts/contrast-audit.mjs:44-53. device-gate.ps1 prints max thread count but has no threshold or non-zero exit at scripts/device-gate.ps1:4-54.

### 9.4 Test inventory

Counts from current source: 178 Rust test attributes with 12 ignored, and 31 Android @Test methods with no @Ignore. No tests were executed during this read-only extraction.

| Suite | Coverage | Source |
|---|---|---|
| Core codec | bitrate recovery, packet bounds, redundancy, tight path, proptest | crates/core/src/media/codec.rs:192-317 |
| Core receiver | 50% loss, clean quanta, stalls, drift, pauses, starvation | crates/core/src/media/receiver.rs:385-538 |
| Core pcm/protocol/session | ring behavior, golden JSON, bounds, trust, epochs, proptest | crates/core/src/pcm.rs:62-112; crates/core/src/protocol.rs:449-737; crates/core/src/session.rs:151-241 |
| Core secure_peers | clock drift, expired pin, burst, duplex pairing/busy | crates/core/tests/secure_peers.rs:16-327 |
| Desktop unit | CLI, settings, identity, logging, pairing hub, server, stream, audio helpers, voice worker | crates/desktop/src/cli.rs:72-156; crates/desktop/src/settings.rs:69-117; crates/desktop/src/identity.rs:110-157; crates/desktop/src/pairing.rs:328-568; crates/desktop/src/stream.rs:964-1542; crates/desktop/src/audio/voice/worker.rs:740-1477 |
| Desktop integration | devices CLI subprocess tests | crates/desktop/tests/devices.rs:1-75 |
| Desktop ignored routes | 10 PipeWire/Pulse live tests requiring private sound servers | crates/desktop/tests/routes.rs:513-1076 |
| Phone unit | audio, engine, identity, pairing, failure, UI core, soak, usb, voice draft | crates/phone/src/audio.rs:404-534; crates/phone/src/engine.rs:1744-2356; crates/phone/src/ui/core.rs:723-1445; crates/phone/src/ui/soak.rs:75-120 |
| Android JVM | real bridge through JNA, Robolectric NSD/USB/identity, text/snapshot | android/app/src/test/java/audio/omamic/*.kt |

Ignored offline voice audits require release and --ignored --nocapture at crates/desktop/src/audio/voice/audit.rs:82-84,185-187. DeepFilterNet tests return early when model unavailable at crates/desktop/src/audio/voice/suppression.rs:113-126,155-187 and crates/desktop/src/audio/voice/audit.rs:161-182. Windows CI does not run Windows-only tests at .github/workflows/release.yml:71-77. Android CI assembles only FOSS release and does not run 31 JVM tests or format check at .github/workflows/release.yml:93-110. No live phone/hardware test exists at LAUNCH_v0.1.md:219-225. doctor, discovery, notification, approval, platform, three capture backends, Oboe adapter, and uniffi-bindgen have no direct test modules at crates/desktop/src/doctor.rs:1-339, crates/desktop/src/discovery.rs:1-39, crates/desktop/src/notification.rs:1-61, crates/desktop/src/approval.rs:1-472, crates/desktop/src/platform.rs:1-244, crates/phone/src/android/oboe_adapter.cpp:1-222, crates/uniffi-bindgen/src/main.rs:1-3.

## 10. Source-Verified Anomalies & Doc Drift

1. Default trusted pairing contradicts help and README. Settings default_trusted returns true and missing settings.json yields default; server auto-approves; README and HELP describe clicking Allow. Citations: crates/desktop/src/settings.rs:6-7,23-31,44-54; crates/desktop/src/server.rs:442-465; README.md:77-81; crates/desktop/src/cli.rs:3-12. Android also defaults trusted true at android/app/src/main/java/audio/omamic/Preferences.kt:99-103.

2. Ignored live route tests cannot see a prompt because they start fresh daemon without --untrusted while trusted defaults true. Citations: crates/desktop/tests/routes.rs:81-95,270-310; crates/desktop/src/settings.rs:6-7.

3. Notification Stop button stops only Android service shell, not the native engine. STOP branch only removes foreground and stopSelf; Event.ServiceStop is defined and handled but never constructed anywhere. Citations: android/app/src/main/java/audio/omamic/SessionService.kt:116-119; crates/phone/src/ui/event.rs:86-88; crates/phone/src/ui/update.rs:529-539.

4. Android UI callbacks refreshReadings and microphoneLevel are declared in DevicesApp but not passed by MainActivity; SettingsScreen polls refreshReadings every 500ms as a no-op and microphone level stays null. Citations: android/app/src/main/java/audio/omamic/DevicesApp.kt:76-79,346-349; android/app/src/main/java/audio/omamic/MainActivity.kt:69-92; android/app/src/main/java/audio/omamic/SettingsScreen.kt:69-73; android/app/src/main/java/audio/omamic/VoiceControls.kt:105-107.

5. Engine::shutdown doc says it ends work, but it only cancels and closes Published while retaining tx; worker exits on sender drop. Citations: crates/phone/src/engine.rs:312-316,1705-1709,415-422.

6. Engine::cancel doc says stops at once even mid-command, but only set and reconnect select on cancellation. Citations: crates/phone/src/engine.rs:276-280,1368-1434,1477-1482,1666-1670.

7. UiCore::shutdown doc says stops core but pump and ticker have no stop mechanism; ticker is infinite 1s loop. Citations: crates/phone/src/ui/core.rs:183-204,262-269.

8. Android Core.shutdown never shuts down pull executor, NSD HandlerThread, or coroutine scopes; Core.shutdown has no caller. Citations: android/app/src/main/java/audio/omamic/Core.kt:23,53-70,92-96; android/app/src/main/java/audio/omamic/EffectSink.kt:44-47,75-129.

9. Storage-failure shutdown gap: DurabilityUncertain clears trust and closes connections with STORAGE, listener sees storage_failed, breaks, returns Ok; server::start calls failed only on Err, so process can remain alive, non-discoverable, and hold agent.lock. Citations: crates/desktop/src/pairing.rs:219-227; crates/desktop/src/server.rs:140-147,197-225,117-124.

10. Protocol redundancy comment drift: comment says one-byte length and flag on every packet; code uses two-byte u16 and sets flag only when tail fits. Citations: crates/core/src/protocol.rs:89-92; crates/core/src/media/codec.rs:20-32,118-134.

11. Codec layout comment says previous length before previous; write order is previous then u16 length. Citations: crates/core/src/media/codec.rs:99-101,129-134.

12. Receiver Slot.arrival comment says set to needed time when concealed; only newer-packet branch writes it. Citations: crates/core/src/media/receiver.rs:34,305-321.

13. PCM render uses native-endian f32 while backends negotiate little-endian; correct on little-endian targets only. Citations: crates/core/src/pcm.rs:37-50; crates/desktop/src/audio/mod.rs:77-85.

14. Control first-frame read has no application timeout before first byte. Citations: crates/core/src/transport.rs:372-384.

15. Desktop capture overflow has no gap marker and can splice across missing samples. Citations: crates/desktop/src/audio/mod.rs:60-65; crates/desktop/src/audio/pipewire/capture.rs:387-392.

16. Phone packet ring overflow silently drops without counter. Citations: crates/phone/src/audio.rs:250-261.

17. headset_ids is defaulted and length-validated but never used to select or classify devices. Citations: crates/phone/src/engine.rs:38-41,77-88,988-1001.

18. raw_supported affects capture source choice but UI/preferences never assign it. Citations: crates/phone/src/engine.rs:38,54,91-109; crates/phone/src/ui/update.rs:101-111.

19. Android Preferences dead helpers: read, writeChanged, mergePreferences, PreferenceDraft, trustedMode, writeTrusted are defined but not used in the live effect path. Citations: android/app/src/main/java/audio/omamic/Preferences.kt:48-103; android/app/src/main/java/audio/omamic/EffectSink.kt:161-172.

20. watchUsbWhenIdle is assigned but never read; USB loop is unconditional. Citations: android/app/src/main/java/audio/omamic/EffectSink.kt:77,90-98,219.

21. Effect::ServicePromote, OpenTetherSettings, CopyText, OpenUri, and EngineOp::RefreshReadings have definitions but no construction sites in update. Citations: crates/phone/src/ui/effect.rs:16-110; crates/phone/src/ui/update.rs:8-616; crates/phone/src/ui/core.rs:506-510.

22. UI PairAccepted marks paired even if registry remember fails; Forget reports success even if registry forget fails; Select disconnects before validating selection. Citations: crates/phone/src/ui/update.rs:235-282,327-361,293-315.

23. DiscoveryResults never sets discovering=false and RefreshDiscovery does not acquire multicast lock; no update path emits MulticastLock acquire false. Citations: crates/phone/src/ui/update.rs:36-51,362-429; crates/phone/src/ui/effect.rs:39-42.

24. Registry persistence failures during discovery are silently discarded. Citations: crates/phone/src/ui/update.rs:808-834.

25. Phone registry comment claims frozen since 0.1.0 but struct lacks deny_unknown_fields and rewrites drop unknown fields. Citations: crates/phone/src/identity.rs:44-85; crates/desktop/src/identity.rs:14-22.

26. Doctor ignores configured bind and always checks port 47165. Citations: crates/desktop/src/identity.rs:21,101; crates/desktop/src/server.rs:162-168; crates/desktop/src/doctor.rs:225-280.

27. Doctor discovery check binds UDP 5353 and treats port free as proof mDNS works; no query or publisher check. Citations: crates/desktop/src/doctor.rs:304-330.

28. Windows doctor is a stub returning success. Citations: crates/desktop/src/doctor.rs:334-339; README.md:33.

29. Release workflow header claims Windows installer signing with secrets but no signing step exists; Android signing does exist. Citations: .github/workflows/release.yml:1-5,71-91,111-137.

30. Only tag-triggered release workflow; no CI runs tests, cargo deny, Android tests, contrast audit, or device gate. Citations: .github/workflows/release.yml:6-9,15-180; CONTRIBUTING.md:35-46.

31. PKGBUILD systemd path mismatch and conflicting x86_64 checksums; aarch64 declared but not built by CI/Nix. Citations: packaging/linux/CMakeLists.txt:9-14; packaging/arch/PKGBUILD:8,14-25; packaging/aur/PKGBUILD:8,14-25; .github/workflows/release.yml:39-48; flake.nix:8-9.

32. DeepFilterNet tests pass without model; CI never fetches model before test phase because it never tests. Citations: crates/desktop/src/audio/voice/suppression.rs:113-126,155-187; crates/desktop/src/audio/voice/audit.rs:161-182; .github/workflows/release.yml:39-50.

33. Direct source-unused dependencies/features: desktop rustls, four tract-* pins, windows-core, tokio signal, opus dred. Citations: crates/desktop/Cargo.toml:14-15,23-30,43-44; Cargo.toml:21,28; crates/desktop/src/audio/voice/suppression.rs:27-59; crates/core/src/media/codec.rs:35-71.

34. Windows wrapper discards child process handle; driver installer has no rollback after node creation; Windows pipe accept errors spin without delay. Citations: crates/desktop/src/bin/omamicw.rs:9-15; crates/desktop/src/bin/omamic-drvinst.rs:118-167; crates/desktop/src/devices.rs:480-493.

35. Pulse signal handler stores fd in global never cleared; stale fd possible if run returns while process continues. Citations: crates/desktop/src/audio/pulse/mod.rs:342-375.

36. WASAPI device thread is detached; voice retirement detaches blocking joins; engine panic skips failed callback; connection cleanup not unwind-safe. Citations: crates/desktop/src/audio/wasapi/mod.rs:453-469,588-593; crates/desktop/src/stream.rs:117-122; crates/desktop/src/server.rs:140-147,228-250.

37. Trusted-mode code comment claims code is logged but trusted branch logs only identity and auto-pair message. Citations: crates/desktop/src/server.rs:440-451.

38. UI ViewSlot effects comment says never dropped but next_batch returns empty effects once closed and process drops events when send fails. Citations: crates/phone/src/ui/core.rs:140-143,211-214,234-238.

39. Telemetry comment drift: UiCore says per-packet readings ride the view and wake pull on any change, but engine suppresses telemetry-only changes before they reach UiCore. Citations: crates/phone/src/ui/core.rs:336-359; crates/phone/src/engine.rs:204-213,237-251.

40. Inno Setup force-kills omamic.exe on install/uninstall rather than graceful shutdown; fallback version is stale. Citations: packaging/windows/omamic.iss:1-8,44-45,74-81.
