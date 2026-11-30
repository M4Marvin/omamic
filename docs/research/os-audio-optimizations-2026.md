# OS-level audio tricks for low-latency phone↔PC LAN streaming

Research report for **omamic** (Rust; Oboe on Android, WASAPI/PipeWire/PulseAudio on desktop, 10 ms Opus frames @ 48 kHz f32, ~10–20 ms end-to-end buffer, trusted home LAN). Compiled Nov 2026. Each item is flagged **[measured]** (documented or reproduced with numbers), **[doc]** (official documentation, behavior documented but not benchmarked), or **[folklore]** (community consensus, no solid measurement).

---

## Ranked action list (impact ÷ effort)

### Windows

| # | Action | Impact | Effort | Flag |
|---|--------|--------|--------|------|
| W1 | Run loopback capture **event-driven** (Win10 1703+) and drain all packets per event; inject silence when the engine stalls | ★★★ | Low | [doc] |
| W2 | Handle `AUDCLNT_E_DEVICE_INVALIDATED` / default-device changes with auto-reinit + `IMMNotificationClient` | ★★★ | Med | [doc] |
| W3 | Opt the process **out of EcoQoS/power throttling** (`SetProcessInformation(ProcessPowerThrottling, StateMask=0)`) and register threads with MMCSS "Pro Audio" | ★★ | Low | [doc] |
| W4 | Use **process loopback** (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`) instead of a virtual cable for the PC→phone direction | ★★★ | Med | [doc] |
| W5 | On the phone-mic→PC-mic render side, try `IAudioClient3::InitializeSharedAudioStream` for sub-10 ms engine periods | ★★ | Med | [doc, device-dependent] |
| W6 | Wi-Fi/Ethernet power-save hygiene: disable EEE/"Green Ethernet"/adapter power-down | ★★ | Low (user-side) | [measured, wired; folklore at audio bitrates] |
| W7 | Explicit firewall allow-rules for the app's UDP ports (private profile) | ★ | Low | [doc] |
| W8 | If a virtual cable is unavoidable: VB-CABLE, keep default 7168-sample max-latency, pin sample rate | ★ | Low | [measured/community] |

### Linux (PipeWire)

| # | Action | Impact | Effort | Flag |
|---|--------|--------|--------|------|
| L1 | Force the quantum: `node.force-quantum` on omamic's stream (or `pw-metadata -n settings 0 clock.force-quantum 512`); remember `node.latency` is only a *suggestion* | ★★★ | Low | [doc] |
| L2 | Capture PC audio via **monitor ports** (`stream.capture.sink`) or a passive loopback; guard against WirePlumber re-linking with `node.dont-move`/`node.dont-fallback`/`target.object` | ★★★ | Med | [doc] |
| L3 | Verify RT scheduling: `module-rt` + RTKit, check `pw-top` for "SCHED_RR"/quantum; fix `rtprio` limits if downgraded | ★★★ | Low | [doc] |
| L4 | Pin graph rate to 48 kHz (`default.clock.rate = 48000`, `audio.allowed-rates = [48000]`) to keep the PipeWire resampler out of the path | ★★ | Low | [doc] |
| L5 | Keep nodes alive: `session.suspend-timeout-seconds = 0` (or `node.always-process`) on the null-sink/loopback so silence doesn't suspend the graph | ★★ | Low | [doc] |
| L6 | `performance` governor / disable deep C-states **only if** xruns observed at quantum 512 | ★ | Low | [folklore→measured in JACK community] |

### Android

| # | Action | Impact | Effort | Flag |
|---|--------|--------|--------|------|
| A1 | Oboe checklist: `PerformanceMode::LowLatency` + `SharingMode::Exclusive` (MMAP), 48 kHz native rate, data callback, buffer = 2 × `framesPerBurst` | ★★★ | Low | [measured: 20 ms vs 205 ms RT] |
| A2 | Foreground service (`microphone` type, started **while app visible**), battery-optimization exemption — mandatory on API 34+, hardened again in Android 17 | ★★★ | Med | [doc] |
| A3 | Use `LatencyTuner` (or a fixed 2-burst `setBufferSizeInFrames`) — never both | ★★ | Low | [doc] |
| A4 | ADPF `PerformanceHintManager` on the callback thread (Oboe ships `AdpfWrapper`, API 33+) | ★★ | Low–Med | [doc; audio-specific numbers unpublished] |
| A5 | `WifiManager.WifiLock` with `WIFI_MODE_FULL_HIGH_PERF` for screen-off streaming; `LOW_LATENCY` mode is screen-on-only | ★★ | Low | [doc; jitter numbers unverified] |
| A6 | Multicast lock **or** `NsdManager` for mDNS discovery (pre-T extensions 7 needs the lock for raw sockets) | ★★ | Low | [doc] |
| A7 | Pin to big cores via affinity is possible but discouraged; prefer thread priority `THREAD_PRIORITY_URGENT_AUDIO` + ADPF | ★ | Low | [doc/folklore] |

---

## Windows

### 1. WASAPI loopback capture

**Event-driven loopback works natively since Windows 10 1703.** Initialize the capture client with `AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK` on the *render* endpoint (loopback is shared-mode-only) and supply an event handle with `SetEventHandle`. Pre-1703 required a paired render stream to piggy-back events; that workaround is obsolete. [doc] — [Loopback Recording, MS Learn](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)

**Packet pattern.** Per event: loop `GetNextPacketSize()` → `GetBuffer()` → `ReleaseBuffer()` until it returns 0. Capture is packet-based; don't use `GetCurrentPadding` math (that's for render). The shared engine delivers the mix format as IEEE float (`WAVE_FORMAT_EXTENSIBLE`, 32-bit float) at the endpoint's mix rate — matching it avoids any conversion. [doc] — [IAudioCaptureClient::GetNextPacketSize](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getnextpacketsize), [Capturing a Stream](https://learn.microsoft.com/en-us/windows/win32/coreaudio/capturing-a-stream)

**Silence stall (the big one).** When *nothing* renders to the endpoint, the loopback capture produces no packets and stops firing events — the stream looks dead. Documented and reproduced across NAudio and PortAudio. For a streaming app this is fatal (the phone expects continuous frames). Fixes:
- Have omamic itself render a silent stream to the same endpoint (keeps the mix engine active) — the standard NAudio trick. [measured, widely reproduced] — [NAudio WasapiLoopbackCapture docs](https://github.com/naudio/NAudio/blob/main/Docs/WasapiLoopbackCapture.md), [PortAudio issue #935](https://github.com/PortAudio/portaudio/issues/935)
- Or detect the stall (event timeout > frame period) and push Opus frames of silence to the network. Equivalent, less invasive. [doc-adjacent]

**Per-process capture instead of "the system mix".** `ActivateAudioInterfaceAsync` with `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` (Windows 10 build 20438+) captures only the audio of a chosen process (include/exclude mode) — no virtual device, no session-switch ambiguity, and it's what OBS's win-capture-audio uses. If omamic's goal is "PC audio → phone", system-wide loopback is the default; per-process is the cleaner option for "stream just this app". [doc] — [AUDIOCLIENT_ACTIVATION_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ne-audioclientactivationparams-audioclient_activation_type), [MS ApplicationLoopbackAudio sample](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)

**Robustness pitfalls (all documented):**
- Any WASAPI call can return `AUDCLNT_E_DEVICE_INVALIDATED` after device removal/default-device change; the documented pattern is to catch it, tear down, and re-initialize — optionally triggered by `IMMNotificationClient` callbacks. [doc] — [Recovering from an Invalid-Device Error](https://learn.microsoft.com/en-us/windows/win32/coreaudio/recovering-from-an-invalid-device-error); real-world handling in [SDL](https://github.com/libsdl-org/SDL/commit/c85c57a05d356189e642a85f0bf2e19201b8c03e), [NAudio fix](https://github.com/naudio/NAudio/commit/5f1d6b38572e01a2732fa9235f41ec566633e378), [wasapi-rs issue #34](https://github.com/HEnquist/wasapi-rs/issues/34)
- Loopback is shared-mode only; DRM-protected content is stripped by trusted drivers; a hardware "loopback device" (Stereo Mix etc.) is a different, less reliable thing — don't depend on it. [doc] — [Loopback Recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)
- Loopback delivers the *endpoint mix* across all sessions; there is no per-session isolation without process loopback. [doc]

**Rust note:** [`wasapi-rs`](https://github.com/HEnquist/wasapi-rs) (CamillaDSP's crate) supports event-driven and polled capture, loopback, and ships a `loopback` example with separate capture/render threads — a good reference implementation for the omamic Windows side.

### 2. Threads, MMCSS, and power throttling in 2026

**MMCSS "Pro Audio" is still alive.** `AvSetMmThreadCharacteristics(L"Pro Audio", &index)` on the audio worker threads raises priority for a guaranteed CPU reservation window; it's still the documented approach in Microsoft's own low-latency samples, and the `Pro Audio` task still exists in `HKLM\...\Multimedia\SystemProfile\Tasks`. Cheap (one call per thread), no downside. [doc] — [Exclusive-Mode Streams (MS Learn)](https://learn.microsoft.com/en-us/windows/win32/coreaudio/exclusive-mode-streams), [User-Mode Audio Components](https://learn.microsoft.com/en-us/windows/win32/coreaudio/user-mode-audio-components)

**Windows 11 QoS / EcoQoS:** processes *detected as playing audio* are automatically classified **High QoS** (never EcoQoS); background processes without windows/audio can be pushed to Eco cores on battery. A headless streaming process that only *captures* may not qualify as "audible", so explicitly opt out of throttling:

```rust
// PROCESS_POWER_THROTTLING_STATE: ControlMask = EXECUTION_SPEED, StateMask = 0  → opt OUT
SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &state, size);
```

[doc] — [Quality of Service (MS Learn)](https://learn.microsoft.com/en-us/windows/win32/procthread/quality-of-service) ("Audible: Processes which are determined to be playing audio are HighQoS"), [SetProcessInformation](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setprocessinformation)

**Timer coalescing:** irrelevant for an event-driven WASAPI loop — it applies to `SetWaitableTimerEx` with a non-zero `TolerableDelay`. Just don't opt in (use `TolerableDelay = 0`), and note Windows keeps normal timer resolution while any audio stream is active via the audio "activator". [doc] — [SetWaitableTimerEx](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimerex), [Activators (audio keeps timer resolution)](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/activators)

### 3. Virtual devices (VB-CABLE & friends)

- **VB-CABLE** is the de-facto virtual microphone path (render into `CABLE Input`, capture from `CABLE Output`). Community-measured added latency is ~7–15 ms round trip; its control panel exposes "Max latency" (default 7168 samples — a *buffer ceiling*, not added latency) and internal sample rate. Setting max latency below default or mixing sample rates causes stutter from push/pull losses. [measured/community] — [VB-Audio forum: latency fix](https://forum.vb-audio.com/viewtopic.php?t=1343), [VB-Audio forum: pull/push loss](https://forum.vb-audio.com/viewtopic.php?t=1288), [VB-Audio product page](https://www.vb-audio.shop/Cable/index-1.htm)
- **24-bit vs float:** the Windows shared engine mixes in float32 and converts at the pin; VB-CABLE's "24-bit" is the pin format, not a separate lossy path. Don't bother forcing 16/24-bit — request the float mix format. [doc] (shared-engine float mix) / [folklore] (audible differences)
- **Drift:** in and out of a virtual cable share the same (software) clock; "drift" reports are actually sample-rate mismatches resampled by the engine. Not an issue if omamic opens the cable at the engine's mix format/rate. [doc-adjacent]
- **Alternatives:** VoiceMeeter is a full mixer with big VAIO buffers (2048–7168 samples recommended by its own docs) — wrong tool for a minimal mic path. [doc] — [Voicemeeter latency optimization](https://voicemeeter.com/how-to-optimize-your-latency-in-voicemeeter/). **Scream** is a kernel-level *network sound card* (multicast to LAN receivers) — it competes with omamic's PC→phone direction rather than helping it; useful as a reference that kernel-level virtual devices can be near-zero-latency ("all processing done on kernel level. There is no userspace portion"). [doc] — [duncanthrax/scream](https://github.com/duncanthrax/scream). **virtual-audio-capture-grabber** is a stale DirectShow filter; skip.
- **Best option:** avoid a cable driver entirely for PC→phone (WASAPI process/system loopback, item 1) and accept VB-CABLE only for phone-mic→PC-consumers (there's no supported way to expose an app as a capture device without a kernel driver).

### 4. Defender / firewall / NIC tuning

- **Firewall:** ship explicit rules (`New-NetFirewallRule -Direction Inbound/Outbound -Protocol UDP -Program <omamic.exe> -Profile Private,Domain` or a WiX-installed rule) so the app never hits the silent-drop/public-profile path on first use. [doc] — [New-NetFirewallRule](https://learn.microsoft.com/en-us/powershell/module/netsecurity/new-netfirewallrule)
- **Defender exclusions for audio latency: folklore.** No Microsoft or reproducible source shows real-time scanning degrading a 1–2 Mbit/s UDP audio path; don't ask users to punch holes in their AV.
- **Wired NIC:** disabling **Energy-Efficient Ethernet / "Green Ethernet" / Power Saving Mode** and unchecking *Allow the computer to turn off this device* in Device Manager measurably removes idle→active latency spikes on several Realtek/Intel adapters (gaming/RTT tests). [measured for latency spikes] — [SpeedGuide: Network Adapter Optimization](https://speedguide.net/articles/network-adapter-optimization-3449), [WindowsForum: EEE & interrupt moderation testing](https://windowsforum.com/news/windows-11-ethernet-latency-spikes-test-eee-power-management-and-interrupt-moderation.453034/)
- **Interrupt moderation / RSS / receive buffers:** designed for throughput; at Opus bitrates (~64–510 kbps, ≤ a few packets per 10 ms) they're noise. **Folklore at this scale** — same sources admit the benefit only shows under load.
- **Wi-Fi adapter (PC side):** vendor "Power Saving Mode", roaming aggressiveness, and "MIMO Power Save" can add tens of ms spikes; user-side hygiene worth a troubleshooting doc entry. [folklore, consistent reports]

---

## Linux (PipeWire focus, PulseAudio fallback)

### 5. Quantum & rate tuning

- `node.latency = 512/48000` is **only a suggestion**: "the graph will try to configure this latency or less… it is however possible that the graph is forced to a higher latency." If another active node (Bluetooth, a 1024-quantum app) wants more, the graph runs bigger and omamic's 512 request silently degrades. To *guarantee* it: `node.force-quantum = 512` (last activated node wins; 0 unforces) and/or `node.lock-quantum = true`. [doc] — [pipewire-props(7)](https://docs.pipewire.org/page_man_pipewire-props_7.html)
- Server-wide, immediate, no restart: `pw-metadata -n settings 0 clock.force-quantum 512` (and `clock.force-rate 48000`). Drop-in config keys: `default.clock.min-quantum` / `default.clock.quantum` / `default.clock.max-quantum`, `default.clock.rate`, `default.clock.allowed-rates = [ 48000 ]`. [doc] — [pipewire.conf(5)](https://docs.pipewire.org/page_man_pipewire_conf_5.html), [pipewire-jack.conf(5) force-quantum recipe](https://docs.pipewire.org/1.2/page_man_pipewire-jack_conf_5.html)
- `clock.power-of-two-quantum = true` (default) rounds quanta down to powers of two — 512 is safe; 480 (=10 ms @ 48 k) is **not** a power of two and will be rounded. Set `node.force-quantum` to 512 and size Opus frames from the actual quantum, or disable the rounding. [doc] — [pipewire.conf(5)](https://docs.pipewire.org/page_man_pipewire_conf_5.html)
- **RT scheduling:** PipeWire's `module-rt` raises the data loop to `rt.prio` (default 88) via `RLIMIT_RTPRIO` or RTKit; if limits are wrong you get silent SCHED_OTHER downgrades — verify with `pw-top` / `chrt -p $(pidof pipewire)`. [doc] — [module-rt](https://docs.pipewire.org/page_module_rt.html)
- **pipewire-pulse quirks:** Pulse clients get their quantum from `tlength`/`frag` (min via `pulse.min.quantum`), not from the graph default — if omamic ever falls back to PulseAudio APIs, set `PULSE_PROP` stream props or accept negotiated buffering. [doc] — [module-protocol-pulse](https://docs.pipewire.org/page_module_protocol_pulse.html), [pipewire-pulse(1)](https://docs.pipewire.org/page_man_pipewire-pulse_1.html)
- Resampler: keeping graph rate = 48 kHz keeps PipeWire's sinc resampler (default `resample.quality = 4`, ≈48 taps, ~0.5 ms added latency + CPU) out of the path. [doc] — [pipewire-props(7), resampler section](https://docs.pipewire.org/page_man_pipewire-props_7.html)

### 6. Monitor capture vs null-sink loops

- **Monitor capture** (`stream.capture.sink = true`, `target.object = <default sink>`): omamic's source grabs the sink's monitor ports — lowest overhead, no extra node; captures *everything* on that sink. **Null-sink + loopback** adds a hop (apps explicitly target the null-sink; loopback or monitor connects it) but isolates "what gets streamed". Both are one quantum of graph latency; the difference is policy, not latency. [doc] — [module-loopback](https://docs.pipewire.org/page_module_loopback.html), [PW_KEY_STREAM_CAPTURE_SINK](https://docs.pipewire.org/group__pw__keys.html), [Arch Wiki PipeWire/Examples](https://wiki.archlinux.org/title/PipeWire/Examples)
- **WirePlumber interference (documented behaviors):** streams get re-linked/redirected when devices appear or defaults change. Guard rails on omamic's nodes: `node.dont-move = true` (no metadata-driven retarget), `node.dont-fallback = true` (don't silently link to the default), `node.dont-reconnect = true`, explicit `target.object`, and `node.passive = true` on loopback so it doesn't keep devices awake. [doc] — [pipewire-props(7)](https://docs.pipewire.org/page_man_pipewire-props_7.html), [WirePlumber settings](https://pipewire.pages.freedesktop.org/wireplumber/daemon/configuration/settings.html)
- **Suspend-on-idle:** the session manager suspends idle nodes after `session.suspend-timeout-seconds` (default 3 s); a monitor feeding nothing can sleep and re-wake with a click. Set `session.suspend-timeout-seconds = 0` on omamic's virtual nodes or `node.always-process = true`. [doc] — [pipewire-props(7)](https://docs.pipewire.org/page_man_pipewire-props_7.html)

### 7. Governor / C-states

Community-measured (cyclictest + JACK/PipeWire xrun logs, e.g. Linux Audio Wiki, linuxdj 2026 checklist, r/linuxaudio threads) shows deep C-state *exit latency* (µs–tens of µs) and `schedutil`/`powersave` ramp-up eating into very small quanta (≤128); at omamic's ~10.6 ms quantum (512 @ 48 k) plus network jitter buffers this is rarely the bottleneck. Setting `performance` governor (`cpupower frequency-set -g performance`) is a cheap last resort; BIOS C-state disabling is disproportionate. **[folklore with community measurement, no rigorous study]** — [Linux Audio Wiki: system configuration](https://wiki.linuxaudio.org/wiki/system_configuration), [linuxdj low-latency checklist 2026](https://linuxdj.com/notes/low-latency-audio-checklist-for-2026)

---

## Android

### 8. Oboe / AAudio low latency

- **The measured checklist** (OboeTester round-trip, official page): following all recommendations **20 ms**; without `PerformanceMode::LowLatency` **205 ms**; shared instead of exclusive **26 ms**; 44.1 kHz (native path) **160 ms** (23 ms with Oboe SRC); no callback on non-MMAP **62 ms**; max buffer **53 ms**. Requesting `LowLatency` + `Exclusive` gets you the MMAP path when the device grants it (QuirksManager auto-falls-back to legacy otherwise). **[measured]** — [Low latency audio (developer.android.com)](https://developer.android.com/games/sdk/oboe/low-latency-audio)
- Don't set a sample rate (native is 48 k; specifying one can route through a higher-latency path) — or use Oboe's `setSampleRateConversionQuality`. Set `Usage::Game` (or the matching voice usage) — usage affects latency optimizations on some paths. **[doc]**
- **Buffer sizing:** set usable buffer to `2 × getFramesPerBurst()`; `LatencyTuner` starts at minimum and grows on underruns (cap it with the constructor's max). Calling `setBufferSizeInFrames` yourself *while* a `LatencyTuner` is active is a known conflict. **[doc/measured]** — [LatencyTuner reference](https://google.github.io/oboe/classoboe_1_1_latency_tuner.html), [Oboe issue #400](https://github.com/google/oboe/issues/400)
- **FullDuplexStream caveats:** one callback (the output stream's) drives blocking input reads; input buffer capacity should be 2× output's; `numInputFrames != numOutputFrames` must be handled; on error the *output* stream is closed by Oboe but you must stop/close the input yourself; `setNumInputBurstsCushion(1)` trades ~1 burst of latency for stability. Input/output are independent device clocks — it synchronizes by buffering, not clocking. For omamic, the two directions are naturally independent (mic→network, network→speaker), so two plain streams are simpler and safer than FullDuplexStream. **[doc]** — [FullDuplexStream wiki](https://github.com/google/oboe/wiki/Using-FullDuplexStream-for-Synchronized-IO)

### 9. Audio-thread scheduling

- Apps **cannot** get `SCHED_FIFO`; the RT audio path inside the framework (AAudio MMAP service threads) already runs at RT priorities 2–3. From the app, use `Process.setThreadPriority(THREAD_PRIORITY_URGENT_AUDIO)` / `setThreadPriority()` per thread — the documented mechanism. **[doc]** — [AOSP: contributors to audio latency](https://source.android.com/docs/core/audio/latency/contrib), [Better performance through threading](https://developer.android.com/topic/performance/threads)
- **ADPF / `PerformanceHintManager`** (API 33+): create a session for the callback `tid`, set target duration = callback period, report actual durations. Oboe ships `AdpfWrapper` with begin/end reporting and Android 16 `notifyWorkload*` hints. Designed and documented for frame pacing; glitch reduction on audio is plausible and endorsed by the Oboe wiki, but no published numbers — **[doc; audio benefit unverified]**. — [Performance Hint API](https://source.android.com/docs/core/perf/performance-hint-api), [Oboe ADPF wiki](https://github.com/google/oboe/wiki/Using-ADPF-for-High%E2%80%90Quality-Audio-Performance)
- `sched_setaffinity` to big cores works without permission but fights EAS/thermal policy; prefer ADPF hints. Thermal: monitor `PowerManager.addThermalStatusListener` and widen the jitter buffer at `SEVERE+`. **[folklore/doc-adjacent]**

### 10. Streaming in background (screen off)

- **API 34+:** a foreground service is required to keep using the mic in background, with `android:foregroundServiceType="microphone"`, permissions `FOREGROUND_SERVICE` + `FOREGROUND_SERVICE_MICROPHONE`, and `RECORD_AUDIO` granted *before* start; **cannot** be started from `BOOT_COMPLETED`. **[doc]** — [FGS types required (Android 14)](https://developer.android.com/about/versions/14/changes/fgs-types-required), [Android 15 FGS changes](https://developer.android.com/about/versions/15/changes/foreground-service-types), [Restrictions on bg-start](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)
- **Android 17 "background audio hardening" (big one):** audio APIs (including AAudio writes and anything Oboe-based) are **silently silenced** unless the app has a visible activity or a **while-in-use-capable FGS** (i.e., started while the user could see the app). Start the FGS from the "Start streaming" button while the activity is visible and keep it alive through transient network hiccups (<10 min per the doc's guidance). Test with `adb shell cmd audio set-enable-hardening enable`. **[doc]** — [Background audio hardening (Android 17)](https://developer.android.com/about/versions/17/changes/bg-audio)
- **Doze:** network + CPU restrictions apply in deep doze, but **a foreground service is exempt**; still request battery-optimization exemption (`ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`) because OEM battery managers (Samsung/Xiaomi/etc.) kill FGS streams anyway — community-verified. **[doc for stock Android / folklore for OEMs]** — [Optimize for Doze](https://developer.android.com/training/monitoring-device-state/doze-standby), [XDA thread on OEM killing + unrestricted battery](https://xdaforums.com/t/android-app-stops-receiving-or-processing-udp-data-over-wi-fi-when-screen-is-locked.4805870/post-90802903)
- **Screen off & audio:** Oboe fixed "audio silence when display is turned off" on affected devices (release notes); treat screen-off transitions as a test case, not a given. **[doc]** — [Oboe releases](https://github.com/google/oboe/releases)

### 11. Wi-Fi on Android

- `WIFI_MODE_FULL_LOW_LATENCY` **only operates when the screen is on and the acquiring app is foreground** — documented. Useless for screen-off streaming; use `WIFI_MODE_FULL_HIGH_PERF` for that case (it disables Wi-Fi power-save polling). Whether it measurably reduces jitter: no published numbers — **[doc for behavior; jitter benefit unverified]**. — [WifiManager reference](https://developer.android.com/reference/android/net/wifi/WifiManager)
- **Multicast lock:** Android filters 802.11 multicast frames; raw-socket mDNS (e.g., `mdns-sd` crate) needs `MulticastLock` even in foreground on pre-"T extensions 7" devices; apps using **`NsdManager`** don't need it on current Android (the system process receives mDNS). **[doc]** — [NsdManager reference](https://developer.android.com/reference/android/net/nsd/NsdManager.html)

---

## Myths / dead ends (researched and disproved — skip these)

1. **"Event-driven WASAPI loopback doesn't work."** Stale advice from pre-1703 Windows; natively supported since 2017. [MS Learn](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)
2. **"MMCSS is gone/ignored on Windows 11."** Still present and documented; registry task `Pro Audio` remains. [MS Learn](https://learn.microsoft.com/en-us/windows/win32/coreaudio/exclusive-mode-streams)
3. **"VB-CABLE adds ~150 ms."** Conflates the 7168-sample *max buffer* setting with actual latency (~7–15 ms community-measured). [VB forum](https://forum.vb-audio.com/viewtopic.php?t=1343)
4. **"Disable Windows Defender for glitch-free audio."** No evidence; don't ship this advice.
5. **"Tune RSS / interrupt moderation / huge socket buffers for LAN audio."** Irrelevant at ≤510 kbps, 2 packets/10 ms; measured benefits are throughput-bound workloads.
6. **"Use SCHED_FIFO in your Android app."** Not permitted to apps; the framework's RT path handles it — use thread priority + ADPF. [AOSP](https://source.android.com/docs/core/audio/latency/contrib)
7. **"Always call setBufferSizeInFrames for lowest latency."** Can fight `LatencyTuner` and main-thread sizing bugs; the documented target is 2× burst size. [Oboe #400](https://github.com/google/oboe/issues/400)
8. **"node.latency guarantees the PipeWire quantum."** Explicitly "just a suggestion" in PipeWire's own docs — use `node.force-quantum`/`clock.force-quantum`. [pipewire-props(7)](https://docs.pipewire.org/page_man_pipewire-props_7.html)
9. **"Doze kills foreground-service sockets."** FGS are exempt from Doze network restrictions. [developer.android.com](https://developer.android.com/training/monitoring-device-state/doze-standby)
10. **"WIFI_MODE_FULL_LOW_LATENCY will fix screen-off jitter."** Documented active only while screen on + app foreground. [WifiManager](https://developer.android.com/reference/android/net/wifi/WifiManager)
11. **"Disabling C-states is required for xrun-free PipeWire."** Only matters at very small quanta; community-measured anecdotes only, no rigorous study at ~10 ms buffers. [Linux Audio Wiki](https://wiki.linuxaudio.org/wiki/system_configuration)
12. **"You need a MulticastLock for NsdManager mDNS on modern Android."** Not on current Android (T extensions 7+); needed only for raw-socket mDNS on older devices. [NsdManager](https://developer.android.com/reference/android/net/nsd/NsdManager.html)

---

*Anything marked **unverified** above had no public benchmark as of Nov 2026 — verify on target hardware before optimizing further.*
