# omamic

**A high-fidelity, local-only wireless audio bridge for Android and desktop.**

`omamic` turns your Android phone into a low-latency studio microphone and desktop audio monitor over encrypted **Wi-Fi QUIC** or **USB tethering**—designed with the industrial discipline of a hardware broadcast console, zero accounts, and zero telemetry.

The desktop service is written in Rust and runs on Linux (PipeWire or PulseAudio) and Windows (WASAPI, with VB-CABLE for the virtual microphone). The Android app is written in Kotlin with a Rust/UniFFI audio and protocol engine. The workspace version is defined in `Cargo.toml` (currently `0.7.0`).

---

## Highlights

- **2-Channel Hardware Console:** Independent, first-class **Microphone** (phone → PC) and **PC Audio** (PC → phone) channels that run standalone or simultaneously—in a zero-scroll **60/40 portrait** layout or a **50/50 landscape** desk-stand mixer.
- **Unmistakable Hardware Polarity:** Unlit when off, solid accent when **LIVE**, high-contrast danger ring when **MUTED**, and tinted-outline polarity when **LISTENING**—readable from two feet away on a desk.
- **Real-Time Voice Processing:** Built-in neural denoising (**RNNoise** / **DeepFilterNet**), high-pass filter, voice gate, auto gain, and a framed **3-band EQ** with `0.0 dB` haptic detents.
- **PC Audio Monitoring:** Stream desktop audio back to your phone with a pre-adjustable detented **Volume** fader (`100%` notch, double-tap reset) and live desktop PipeWire/WASAPI output selection.
- **25 Omarchy Themes:** Full semantic theme registry spanning dark (`osaka-jade`), light (`flexoki-light`), and pure monochrome (`vantablack`, `white`) with instant live switching and edge-to-edge system bar contrast.
- **Local-Only & Encrypted:** Direct LAN pairing via mDNS discovery, manual IP/Port, or `https://omamic.m4marvin.com/pair` deep links with **6-digit TOFU** verification. No cloud, no accounts, no analytics.

---

## Screenshots & Media

| Hero POV Desk (`osaka-jade`, Mic LIVE + PC Audio LISTENING) | Landscape Desk-Stand (50/50) | Dark & Light Polarity (`osaka-jade` & `flexoki-light`, 25 Omarchy Themes) |
| :---: | :---: | :---: |
| ![Hero POV Desk — osaka-jade Mic LIVE + PC Audio LISTENING](docs/media/hero-desk-portrait.png) | ![Landscape 50/50 Desk-Stand](docs/media/hero-desk-landscape.png) | ![Dark & Light Polarity — osaka-jade & flexoki-light, 25 Omarchy themes](docs/media/showcase-dual-mode.png) |

### Launch Film (30s, 1080p60)

[![omamic Launch Film Poster — Mic LIVE + PC Audio LISTENING](docs/media/launch-video-poster.png)](https://files.m4marvin.com/omamic/omamic-v0.1-launch-1080p60.mp4)

[Watch the 1080p60 launch film](https://files.m4marvin.com/omamic/omamic-v0.1-launch-1080p60.mp4) · [Try the live interactive site](https://omamic.m4marvin.com/)

---

## Quick Start

### 1. Install the Desktop Service

- **Arch Linux / Omarchy (AUR):**
  ```sh
  yay -S omamic-bin
  systemctl --user enable --now omamic.service
  ```
- **Linux / Windows Binaries:** Download the latest archive or installer from [GitHub Releases](../../releases), or run `omamic` directly from a source build (or enable the installed systemd user service on Linux).

### 2. Install the Android App

- Download the signed `app-foss-release.apk` from [GitHub Releases](../../releases) (or track releases via **Obtainium**).
- Both **FOSS** (`foss`) and **Play** (`play`) variants are built from the same codebase with zero advertising SDKs and zero telemetry.

### 3. Pair on Your Local Network

1. Start the desktop service and open `omamic` on your phone while connected to the same LAN (or USB tethering) as your computer.
2. Tap your computer under **Nearby** (auto-discovered via mDNS), scan the QR code / open a `https://omamic.m4marvin.com/pair` pairing URI, or enter the computer's IPv4 address and port manually.
3. Confirm the **6-digit verification code** matches on both devices and tap **Trust & Pair** (on Linux, the desktop approval prompt appears as a desktop notification and falls back to the terminal if notifications are unavailable). Once trusted, the phone reconnects automatically.
4. Tap **Start Mic** or **Start PC Audio**—both channels work independently or together.

---

## Capabilities

- **Duplex audio.** Two independent Opus streams at 48 kHz with 10 ms frames (480 samples): a mono microphone stream and a stereo desktop-playback stream. The microphone stream caps at 80 kbps and playback at 192 kbps. Encoders use constrained VBR, complexity 7, DTX off, previous-frame redundancy when the packet fits, and bitrate adaptation. Unreliable QUIC datagrams carry an authenticated media header; receivers use a 32-packet playout buffer, Opus PLC, an adaptive resampler, fades and a bounded output limiter.
- **Desktop backends.** Linux uses PipeWire, or PulseAudio when the reachable sound server is not PipeWire. Windows uses WASAPI. Linux backends expose a virtual microphone named `omamic Microphone`; Windows renders the microphone stream into VB-CABLE (`CABLE Input`, selected as `CABLE Output` by calling apps). Each backend can capture a chosen output device or follow the default output; without VB-CABLE the Windows virtual microphone is unavailable while phone playback remains available.
- **Desktop voice processing.** The active suppression algorithms are `None`, `RNNoise` (compiled in) and `DeepFilterNet` (requires the `DeepFilterNet3_onnx.tar.gz` model). Suppression levels are Light, Balanced, Max or Custom 3-100 dB. The voice chain contains an 80 Hz high-pass filter, a VAD-driven gate/expander, automatic leveling with compression and limiting, and a three-band EQ (low shelf 200 Hz, peak 1.2 kHz, high shelf 5 kHz, ±12 dB).
- **Pairing and security.** QUIC with TLS 1.3, mutually authenticated self-signed certificates, pinned desktop certificates for paired phones, and a two-phase commit-reveal SAS check that renders a six-digit code on both sides. Pairing URIs can carry a QR-session token (five-minute lifetime, bound to one connection) for automatic confirmation. The desktop trusts at most 16 phones; a single lease owner controls each active audio session.
- **Local operation.** Audio and pairing traffic travel directly between the phone and desktop over the LAN or USB tethering. There is no omamic account, cloud relay or telemetry. In the current `android/app/build.gradle.kts` configuration, both the `foss` and `play` Android flavors share the same zero-ad, zero-telemetry codebase (note: [PRIVACY.md](PRIVACY.md) still references an older Play flavor setup with Google Mobile Ads/UMP that has since been removed from the Android build). Windows release builds can perform an update check against GitHub; see [PRIVACY.md](PRIVACY.md) for every network path, storage location and Android permission.
- **Command-line control.** The `omamic` binary runs the background service and exposes device listing, unpairing, diagnostics and a version flag.

---

## Requirements and Installation

### Linux

Runtime requirements:

- PipeWire 1.0 or newer and a PipeWire session manager (WirePlumber) for the PipeWire backend, or a PulseAudio server for the PulseAudio backend.
- `libpipewire-0.3` and `libpulse` shared libraries (the Debian package depends on `libpipewire-0.3-0 >= 1.0` and `libpulse0`; the RPM package on `pipewire-libs >= 1.0` and `pulseaudio-libs`).
- A systemd user session for the packaged service unit.

Packaging paths in the repository:

- `packaging/install.sh` downloads the `omamic-<version>-linux-x86_64.tar.gz` release asset, verifies `SHA256SUMS`, installs under `~/.local`, enables `omamic.service` as a systemd user unit and requires `curl`, `tar`, `sha256sum` and `systemctl`. It supports x86_64 Linux only.
- `packaging/linux/CMakeLists.txt` builds `.deb` and `.rpm` packages from a release binary and the DeepFilterNet model. They install `/usr/bin/omamic`, `/usr/share/omamic/DeepFilterNet3_onnx.tar.gz`, `/usr/lib/systemd/user/omamic.service` and license files.
- `packaging/aur/PKGBUILD` defines the `omamic-bin` AUR package for x86_64.
- `flake.nix` provides the `omamic` package, a NixOS module (`services.omamic.enable`, which opens UDP 47165 and 5353) and development shells.

Release tarballs and native packages include the DeepFilterNet model. When running from a source build, place the model where the service can find it or point `OMAMIC_DATA_DIR` at the model directory (see [Configuration and Storage](#configuration-and-storage)).

### Windows

Windows support requires a 64-bit Windows installation. The virtual microphone integration requires VB-CABLE: omamic renders the phone microphone into `CABLE Input`, and calling applications select `CABLE Output`. If VB-CABLE is missing, omamic reports the virtual microphone unavailable and the phone playback (listen) direction remains available.

The Inno Setup definition in `packaging/windows/omamic.iss` installs `omamic.exe`, `omamicw.exe`, the DeepFilterNet model and license files, adds a scoped Windows Firewall rule for UDP 47165 on private/domain profiles, registers `omamicw.exe` for sign-in autostart under `HKCU\...\Run`, and adds the install directory to the user `PATH`. It requires administrator privileges for installation.

### Android

The Gradle project (`android/app/build.gradle.kts`) has two product flavors built from the same source tree: `foss` (default minimum API 23) and `play` (minimum API 24), targeting API 37. Neither flavor includes advertising or analytics SDKs. The release workflow builds and signs the FOSS APK. The app requires the permissions listed in [PRIVACY.md](PRIVACY.md).

---

## CLI Reference

`omamic --help` prints the following interface:

```text
omamic — omamic background agent
  omamic [--mirror NAME|default] [--trusted|--untrusted]
        run the agent; --mirror overrides the saved output and
        --trusted/--untrusted pairs phones without asking, for one run
  omamic devices                   list paired phones
  omamic doctor                    check the desktop setup and print fixes
  omamic forget NAME|ID            unpair a phone
  omamic forget --all              unpair every phone
  omamic --version
Phones pair by tapping this computer in the omamic app, then allowing the prompt on this computer. With trusted mode on, they pair without the prompt.
```

| Command | Behavior |
| --- | --- |
| `omamic` | Run the desktop service. |
| `omamic --mirror NAME` | Override the saved output route for this run and capture the named output device. |
| `omamic --mirror default` | Override the saved output route and follow the system default output. |
| `omamic --trusted` / `--untrusted` | Override the saved trusted-pairing setting for this run. |
| `omamic devices` | List paired phones with their short certificate ID, display name and last-used time. |
| `omamic forget NAME\|ID` | Unpair one phone by name or short ID; ambiguity is an error. |
| `omamic forget --all` | Unpair every phone. |
| `omamic doctor` | Run platform setup checks and print fixes; exits non-zero if a check fails. |
| `omamic --version`, `-V` | Print `omamic <version>`. |
| `omamic --help`, `-h` | Print the help text above. |

`devices` and `forget` talk to a running service over a local per-user socket (Linux) or named pipe (Windows) when the service is running, and otherwise edit the saved trust store directly. The service refuses a second instance through an agent lock file.

### Configuration and Storage

| Variable / location | Purpose |
| --- | --- |
| `XDG_STATE_HOME/omamic` or `~/.local/state/omamic` | Desktop state directory on Linux: `identity.json`, `trust.json`, `settings.json`, `agent.lock`. |
| `%LOCALAPPDATA%\omamic` | Desktop state directory on Windows (same files, plus `last_update_check` and `omamic.log`). |
| `XDG_RUNTIME_DIR/omamic/omamic.sock` | Linux CLI control socket; falls back to the state directory when `XDG_RUNTIME_DIR` is unset. |
| `OMAMIC_LOG=debug` | Enable debug-level logging on stderr (systemd journald when started by systemd). |
| `OMAMIC_DISABLE_DISCOVERY` | When set, do not publish the mDNS service record. |
| `OMAMIC_DATA_DIR` | Search directory for `DeepFilterNet3_onnx.tar.gz` before the built-in install-relative and user data locations. |

The desktop listens on UDP port **47165** for QUIC. Phones discover it through mDNS service `_omamic._udp.local.` on UDP **5353**; allow UDP 47165 and 5353 through the firewall for LAN access. The saved output route, route label, trusted-mode flag and voice settings are stored in `settings.json`; `--mirror` and `--trusted`/`--untrusted` override the saved route and trusted mode for one run. See [docs/architecture.md](docs/architecture.md) for the file schemas and atomic-write behavior.

---

## Architecture & Design System

- **Engine:** Rust/JNI audio core (`PhoneEngine` / `SessionController`) backed by a foreground `SessionService` (`microphone | mediaPlayback`) and Oboe/AAudio low-latency streams.
- **UI:** Jetpack Compose with 60 fps draw-phase `Canvas` metering (zero per-frame recomposition), **Satoshi** (UI hierarchy) + glyph-subsetted **OpenMono Kinky Nerd** (tabular telemetry), and **Phosphor** icons compiled to static `ImageVector` code (`OmamicIcons`).
- **Design Contract:** Read [`DESIGN_PHILOSOPHY.md`](DESIGN_PHILOSOPHY.md) for the full visual grammar, token architecture, and anti-pattern rules.

---

## Building and Testing

The pinned Rust toolchain is 1.99.0 (`rust-toolchain.toml`), with edition 2024. No workspace crate defines optional Cargo features. The Android build needs JDK 17, Android platform 37, build-tools 36.0.0, NDK 28.2.13676358, CMake 3.22.1, `cargo-ndk` and the Rust targets `aarch64-linux-android` and `x86_64-linux-android`. `flake.nix` provides `devShells.default`, `devShells.android` and `devShells.windows` with the corresponding toolchains.

From the repository root:

```sh
cargo build --locked --profile dist -p omamic
cargo test --workspace --all-features --locked
```

The CI verification gates and the live Linux audio route tests are documented in [CONTRIBUTING.md](CONTRIBUTING.md). The full Rust/repo CI sequence is also runnable locally:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo deny check
packaging/licenses.sh && git diff --exit-code -- licenses/
```

To fetch the checksum-verified DeepFilterNet model for a source build:

```sh
packaging/fetch-model.sh target/model
```

Android checks run from `android/`:

```sh
./gradlew checkKotlinFormat :app:testFossDebugUnitTest :app:testPlayDebugUnitTest :app:lintFossDebug :app:lintPlayDebug --no-daemon
./gradlew :app:assembleFossDebug
```

To build Android release variants:

```sh
./gradlew :app:assembleFossRelease :app:assemblePlayRelease --no-daemon
```

---

## Documentation

- [`DESIGN_PHILOSOPHY.md`](DESIGN_PHILOSOPHY.md) — visual grammar, hardware illumination polarity, token architecture, and anti-pattern rules.
- [docs/architecture.md](docs/architecture.md) — crate boundaries, wire protocol, pairing handshake, ownership invariants and persistence layout.
- [docs/ENGINE-REFERENCE.md](docs/ENGINE-REFERENCE.md) — exhaustive code-grounded reference for all four Rust crates, protocol, security, state machines, backends, voice DSP and phone native engine.
- [docs/PHONE-UI-FOUNDATION.md](docs/PHONE-UI-FOUNDATION.md) — engine-to-UI contract, failure taxonomy, Android platform contract and iterative Compose design/verification foundation.
- [CONTRIBUTING.md](CONTRIBUTING.md) — development environment, design rules, CI gates, crate invariants and license regeneration.
- [PRIVACY.md](PRIVACY.md) — local data, network surface, outbound update check and Android permissions.
- [SECURITY.md](SECURITY.md) — vulnerability reporting and supported versions.
- [LICENSE](LICENSE) — GPL-3.0-or-later; additional permission in [LICENSE-EXCEPTION](LICENSE-EXCEPTION); third-party notices in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

---

## Contributing

Contributions are welcome—especially bug fixes, audio hardware compatibility reports, and desktop/packaging improvements. Please read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`DESIGN_PHILOSOPHY.md`](DESIGN_PHILOSOPHY.md) before opening a pull request.

---

## License

See [`LICENSE`](LICENSE) for details (`GPL-3.0-or-later`, with the additional permission in [`LICENSE-EXCEPTION`](LICENSE-EXCEPTION) and third-party notices in [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES)).
