<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://resume.m4marvin.com/banner-dark.svg?v=2">
  <img alt="omamic" src="https://resume.m4marvin.com/banner-light.svg?v=2" width="100%">
</picture>

[Website](https://omamic.m4marvin.com)

This repo is hosted at:

- [https://git.m4marvin.com/m4marvin/omamic](https://git.m4marvin.com/m4marvin/omamic) (canonical)
- https://github.com/M4Marvin/omamic (mirror)

omamic turns your phone into a wireless audio device for your computer — a
studio microphone and a monitor, over Wi-Fi or USB.

The best microphone you own is already in your pocket. omamic connects it to
your computer and cleans it up on the way, so you get studio-grade voice
without buying a studio mic. And it goes both ways: the computer's sound comes
back to the phone, so the phone is the interface for audio going out and coming
in. One device, one connection.

- **Studio sound:** real-time noise suppression (DeepFilterNet3 / RNNoise) and
  EQ/filters built into the device, the way a good physical mic has its own
  processing.
- **Both directions:** your voice goes to the computer; the computer's audio
  comes back to the phone (listen-back).
- **Local-only:** encrypted QUIC/TLS over Wi-Fi or USB. No cloud audio, no
  accounts, no telemetry. On Windows the tray checks GitHub Releases daily for
  updates; turn it off in Settings.
- **Native PipeWire mic:** shows up as **omamic Microphone** — works directly
  with dictation tools, browsers, and Discord.
- **Phone is the UI:** the computer runs a tiny background service called
  `omamic`. The phone app finds it and connects.

<table align="center">
  <tr>
    <th>Home</th>
    <th>Settings</th>
  </tr>
  <tr>
    <td><img src="https://resume.m4marvin.com/home.png" width="300" alt="Home screen with the microphone and Listen turned on"></td>
    <td><img src="https://resume.m4marvin.com/settings.png" width="300" alt="Settings with RNNoise noise suppression and voice processing"></td>
  </tr>
</table>

> **Early release:** core audio and Omarchy/Arch support work well, but expect
> rough edges—more so on Windows. If anything acts up, run `omamic doctor`, and
> please [open an issue](https://git.m4marvin.com/m4marvin/omamic/issues).

## Install

### Linux

You need PipeWire 1.0 or newer, or PulseAudio.

On Omarchy or Arch:

```sh
echo -e '\n[omamic]\nServer = https://files.m4marvin.com/repo/x86_64\nSigLevel = Optional TrustAll' | sudo tee -a /etc/pacman.conf
sudo pacman -Sy omamic-bin
systemctl --user enable --now omamic
```

Anywhere else:

```sh
curl -fsSL https://github.com/M4Marvin/omamic/releases/latest/download/install.sh | sh
```

The script installs omamic into `~/.local` and starts it when you log in. It
doesn't need root.

If you'd rather use a package, there are `.deb` and `.rpm` files on the
[releases page](https://github.com/M4Marvin/omamic/releases). After installing
one, start the service once:

```sh
systemctl --user enable --now omamic
```

On NixOS, the flake in this repo has a module: `services.omamic.enable = true`.

### Windows

Run the installer from the [releases page](https://github.com/M4Marvin/omamic/releases). To use the phone as a microphone you also need [VB-CABLE](https://vb-audio.com/Cable/). Listening to the PC on the phone works without it.

### Android

Install the APK from the [releases page](https://github.com/M4Marvin/omamic/releases).

## Usage

1. Put the phone and the computer on the same network.
2. Open omamic on the phone and tap your computer.
3. Click Allow on the computer.

Both screens show the same six-digit code while pairing. Only allow it if they
match. After the first time, the phone reconnects by itself.

In Discord, Zoom or whatever you call with, pick **omamic Microphone** (Linux)
or **CABLE Output** (Windows) as the microphone.

If the phone doesn't see the computer, try **Pair by IP address**, and check
that your firewall lets through UDP port 47165 and mDNS (UDP 5353). USB
tethering works too.

With the microphone on, the PC also hears whatever comes out of the phone's
speaker. Headphones fix that. Without them, the **Calls and meetings** recording
mode in Settings uses the phone's echo cancellation if it has one, which makes
Android treat your voice like a phone call.

To see or remove paired phones from the computer, run `omamic devices` or
`omamic forget NAME` (`omamic forget --all` removes every phone). If something
acts up, `omamic doctor` checks the service, sound server, firewall and
discovery in one command and prints fixes.

## Building

You need Rust (the version is pinned in `rust-toolchain.toml`). On Linux you
also need the PipeWire and PulseAudio headers, `pkg-config` and `libclang`.
With Nix, `nix develop` gives you all of it.

Or run `mise install`: it installs the pinned toolchain and
[Mr. Boxington](https://mr-boxington.jdx.dev), which caches Cargo builds. Use
`mise exec -- cargo ...`, or `mise activate` in your shell so plain `cargo`
goes through the cache too.

```sh
packaging/fetch-model.sh target/model    # DeepFilterNet model, for tests
export OMAMIC_DATA_DIR=$PWD/target/model   # nix develop sets this for you
cargo build --release -p omamic
cargo test -p omamic-core -p omamic
```

The Android app lives in `android/`. It needs JDK 17, the Android SDK and NDK,
and `cargo-ndk`. `nix develop .#android` sets them up.

```sh
android/gradlew -p android :app:assembleFossDebug   # no ads, no proprietary libraries
android/gradlew -p android :app:assemblePlayDebug   # Google Play version, shows Google test ads
```

## Support

I work on omamic in my spare time. Bug reports and results from your device
help just as much.

## License

GPL-3.0-or-later, with an extra permission to link the Google Mobile Ads SDK in
the Google Play version. See [LICENSE](LICENSE), [LICENSE-EXCEPTION](LICENSE-EXCEPTION)
and [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

Also: [privacy policy](PRIVACY.md), [reporting a vulnerability](SECURITY.md),
[contributing](CONTRIBUTING.md), and the [vision](docs/vision.md) behind the
project.
