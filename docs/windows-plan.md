Achieving Micstream’s **zero-reboot, 10-second install** on Windows comes down to one technical detail that most developers miss: **virtual audio drivers have no physical hardware to trigger Plug-and-Play.** Running `pnputil /add-driver ... /install` alone only stages the driver in the Driver Store—it never creates the virtual microphone.

Here is the complete, end-to-end engineering plan to ship zero-reboot Windows parity alongside every fix from your triage doc.

---

## Phase 1: Zero-Reboot Virtual Microphone Driver (`omamic-vad`)

### 1. Why Zero-Reboot Works (The Exact Win32 Sequence)

To make `omamic Microphone` appear in Windows Sound, Discord, and OBS in under 1 second **without rebooting**, ship a tiny ~100-line Rust helper (`omamic-drvinst.exe`) bundled inside your installer that calls Win32 SetupAPI directly (no deprecated `devcon.exe` or external WDK binaries needed):

1. **Create the root-enumerated devnode:** `SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_MEDIA)` → `SetupDiCreateDeviceInfoW(..., "ROOT\\MEDIA\\omamic_vad", ...)`
2. **Assign Hardware ID:** `SetupDiSetDeviceRegistryPropertyW(..., SPDRP_HARDWAREID, "ROOT\\omamic_vad\0\0")`
3. **Register the device:** `SetupDiCallClassInstaller(DIF_REGISTERDEVICE, ...)`
4. **Bind & start the driver live:** `UpdateDriverForPlugAndPlayDevicesW(NULL, "ROOT\\omamic_vad", "path\\to\\omamic-vad.inf", INSTALLFLAG_FORCE, &reboot_required)`

Because it is a brand-new root-enumerated WaveRT audio device with no locked legacy handles, `reboot_required` returns `FALSE` and Windows Audio (`Audiosrv`) enumerates **`omamic Microphone` (48 kHz, 32-bit float)** immediately.

* **Clean uninstall (also zero-reboot):** Call `SetupDiCallClassInstaller(DIF_REMOVE, ...)` on `ROOT\omamic_vad` followed by `pnputil /delete-driver <oemXX.inf> /force`. This also prevents the **Code 10 ghost device** bug you hit with VB-CABLE.

**Validated on the machine (December 2026).** The helper exists as
`omamic-drvinst` (`crates/desktop/src/bin/omamic-drvinst.rs`), driving
windows-sys directly, with `install`, `bind` and `remove` commands. Two
corrections to the sequence above came out of driving it for real:

1. **`DICD_GENERATE_ID` is rejected here** (`0xE0000205`): this system wants
an explicit full instance id, so the helper probes `CM_Locate_DevNodeW`
for the lowest free number under `ROOT\MEDIA\` and creates exactly that
with creation flags 0. The bind still completes live:
`UpdateDriverForPlugAndPlayDevicesW` returned with *no reboot required*
and Windows Sound gained the endpoints within seconds.
2. **Bind from the driver store, not a loose INF.** A bare
`vbMmeCable64_win10.inf` (no `.cat` beside it) fails staging ("the system
cannot find the file specified" from `pnputil`); the signed package
already in the Driver Store (`C:\Windows\INF\oem44.inf`) binds fine.
`install` should therefore prefer a store INF, and the device-id reminder:
VB-CABLE's hardware id is `VBAudioVACWDM` while its driver **service** is
`VBAudioVACMME` — both names are right, they are just different keys.

A full removal → install → live round trip was verified on this machine:
remove the cable (the phone showed "the computer has no virtual
microphone" instead of hanging), recreate it with the helper, and the
phone's microphone came back `LIVE · 48 kHz · 13 ms` with no reboot.

### 2. Driver Architecture & Signing Reality

* **The Driver:** Base `omamic-vad.sys` on Microsoft's `SysVAD` WaveRT sample (stripped down to a single capture endpoint: `omamic Microphone`, 48 kHz, 32-bit float). `omamic.exe` feeds processed PCM frames into it via a lock-free shared-memory ring buffer or `DeviceIoControl`.
* **Code Signing (Two Distinct Tiers):**
* **Installer & App (`.exe`):** Apply to **SignPath Foundation** (free for GPL-3.0 projects). This gives you OV-level signing in GitHub Actions to eliminate SmartScreen warnings.
* **Kernel Driver (`.sys`):** Windows 10/11 requires **Microsoft WHQL attestation signing** for kernel-mode drivers, which requires an EV code-signing certificate to register for the Windows Hardware Developer Program (free OSS certs like SignPath/Certum do not cover kernel drivers).
* **Practical rollout:** Once WHQL-signed by Microsoft, the `.sys`/`.cat` signature does not expire for loading on Windows 10/11—so you only need to sign the driver when the driver itself changes, not on every `omamic` app release. Until you complete WHQL attestation, keep VB-CABLE as a fallback detected by PnP hardware ID (`VBAudioVACMME`), never by display name (`is_cable()`).



---

## Phase 2: The Atomic First-Install Pipeline (`omamic-setup.exe`)

Trade the *"no admin rights during install"* rule for **one single UAC prompt at install time**, while keeping the background daemon (`omamic.exe`) completely unprivileged.

### Inno Setup (`packaging/windows/omamic.iss`) Execution Order

1. **Install binaries & models:** Drop `omamic.exe`, `omamic-drvinst.exe`, DeepFilterNet3 ONNX weights, and `driver/` into `%ProgramFiles%\omamic\`.
2. **Install virtual mic (zero reboot):** Run `omamic-drvinst.exe install` (idempotent: if `ROOT\omamic_vad` already exists, update in-place without duplicating).
3. **Add scoped Firewall rule:**
```powershell
netsh advfirewall firewall add rule name="omamic (UDP 47165)" dir=in action=allow program="%ProgramFiles%\omamic\omamic.exe" protocol=UDP localport=47165 profile=private,domain

```


*(Scoping to `program=` and `profile=private,domain` is clean and secure.)*
4. **Register autostart & PATH:** Add `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\omamic` and add `%ProgramFiles%\omamic` to PATH (and prune any stale `litz` PATH entries on upgrade).
5. **Launch unprivileged:** Execute `omamic.exe --first-run` as the normal logged-in user (using Inno Setup's `Flags: postinstall runasoriginaluser`).

---

## Phase 3: Zero-Friction First-Run Pairing (Kills mDNS & Firewall Pain)

When `omamic.exe` starts with **zero paired phones**, open a single compact Catppuccin Mocha window (`480×360`) that closes permanently once paired:

1. **Live Readiness Strip:** Runs the Windows doctor checks automatically on open and displays:
`✓ omamic Microphone ready` · `✓ Firewall ready`
*(If Wi-Fi is set to `Public`, it shows a 1-click link to Windows Network Settings right here.)*
2. **QR Code Pairing:** Displays a QR code encoding `[https://omamic.m4marvin.com/pair#](https://omamic.m4marvin.com/pair#)<lan-ip>:<port>:<cert-fp>`.
* **No app yet:** Phone camera opens the APK download page.
* **App installed:** App intercepts the link (or scans in-app) and pairs directly over IP—completely bypassing mDNS/UDP 5353 discovery issues and the 60-second desktop approval dialog.


3. **Instant Proof-of-Life:** The moment the phone connects, the QR swaps to a live green mic level bar (`Speak into your phone — omamic Microphone is live`) + one optional button: **`Set as default Windows mic`** (user-triggered, never silent). Clicking **`Done`** minimizes `omamic` to the system tray permanently.

---

## Phase 4: Systematic Protocol & Engine Fixes (Cross-Platform)

Fix the root causes surfaced in `windows-triage.md`:

1. **Decouple Control Plane from Media Plane:** Complete the QUIC handshake and enter `Connected` even if the virtual mic is missing or disabled. Send a `MicStatus::Unavailable { reason }` frame over the control stream so **Monitor ("Listen") still works** and the phone immediately shows `"Virtual mic missing on beast"` instead of hanging on `Connecting...`.
2. **Ignore Wall-Clock Expiry on Pinned Certs:** In your custom `rustls` `ServerCertVerifier` / `ClientCertVerifier`, validate the exact pinned SPKI/cert fingerprint and ignore `CertificateExpired` / `CertificateNotValidYet` so a 1.5-hour drifted phone clock never breaks QUIC/TLS.
3. **Native Windows mDNS:** Use Win32 `DnsServiceRegister` (`windns.h`) on Windows so `dnscache` handles UDP 5353 natively without fighting Windows Firewall.
4. **Eliminate Wi-Fi Drops:** Hold `WIFI_MODE_FULL_LOW_LATENCY` inside the Android `ForegroundService`, set `quinn` `keep_alive_interval = 2s` and `max_idle_timeout = 12s`, and rely on QUIC connection migration for brief stalls.

---

## Phase 5: Cross-Platform `omamic doctor` & Atomic Release CI

### 1. `omamic doctor` Architecture

Refactor into a `Check` trait (`Pass | Warn(msg) | Fail { cause, fix }`) split into `common.rs`, `linux.rs`, and `windows.rs`.

**`doctor/windows.rs` checks (all read-only, no admin required):**

* **Tray / Service running:** Named mutex / IPC ping.
* **Autostart:** `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\omamic`.
* **Virtual Mic Health:** Query `CM_Get_Device_ID_List` + `DEVPKEY_Device_ProblemCode` for `ROOT\omamic_vad` (and `VBAudioVACMME` fallback) + WASAPI `DEVICE_STATE_ACTIVE`. Explicitly catches **Code 10** and disabled endpoints.
* **Firewall Rule:** Read-only `HNetCfg.FwPolicy2` check for UDP `47165`.
* **Network Profile:** `INetworkListManager` check—warns if active Wi-Fi is `Public`.
* **Clock Skew:** Non-blocking warning if paired peer clock differs by `> 60s`.

### 2. Atomic Release CI (`.github/workflows/release.yml`)

1. **Parallel Build Jobs:** `linux` (pacman/deb/rpm), `android` (APK), and `windows` (`windows-latest` running `iscc.exe` on `omamic.iss` + SignPath Foundation signing).
2. **Single `publish` Job (`needs: [linux, android, windows]`):** Downloads all artifacts, generates **one unified `SHA256SUMS**`, verifies that every filename referenced in `README.md` and `docs/agents-install.md` exists in the bundle, and publishes the GitHub Release atomically.
3. **Brand Guardrail Lint:** Fail CI if `\blitz\b` appears outside `CHANGELOG.md` and `docs/*triage*`.

---

## Recommended Execution Order

1. **Milestone 1 (Ship this week):** Atomic Release CI + unified `SHA256SUMS` + `doctor/windows.rs` + Control/Media plane separation + Clock-skew cert fix.
2. **Milestone 2 (Zero-reboot upgrade):** `omamic-vad` + `omamic-drvinst.exe` (SetupAPI zero-reboot installer) + WHQL attestation signing + updated `omamic.iss`.
3. **Milestone 3 (30-second UX):** First-run QR pairing window + `omamic://pair` Android intent handler + SignPath Foundation `.exe` signing.
