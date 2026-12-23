<div align="center">

# omamic

**Turn your Android phone into a wireless microphone for your computer — and listen to your computer through your phone.**

No extra hardware, no accounts, and no cloud. Just your phone, your computer, and your home Wi-Fi (or a USB cable).

**[Try Interactive Demo](https://omamic.m4marvin.com/)** · **[Watch 30s Video](https://files.m4marvin.com/omamic/omamic-v0.1-launch-1080p60.mp4)** · **[Download](https://github.com/M4Marvin/omamic/releases)** · **[Full Install Guide](https://omamic.m4marvin.com/install.html)**

<br>

<img src="docs/media/hero-desk-portrait.png" alt="omamic running on an Android phone resting on a desk, with Microphone Live and PC Audio Listening active" width="760">

</div>

---

## Watch the 30-second video

<div align="center">

[![Watch the 30-second launch film](docs/media/launch-video-poster.png)](https://files.m4marvin.com/omamic/omamic-v0.1-launch-1080p60.mp4)

**[▶ Watch the 30-second launch film](https://files.m4marvin.com/omamic/omamic-v0.1-launch-1080p60.mp4)** (HD, 30 seconds)

</div>

---

## Why people use omamic

- **Talk to AI & voice typing** — Use your phone's crisp microphone to dictate notes, messages, or talk to AI assistants on your computer without buying a desk mic.
- **Gaming & calls with clear mute and noise removal** — Sound clear on voice chats and video calls. Built-in background noise removal cuts down fans and keyboard clicks, and the big mute button makes it obvious when you're muted.
- **Listen to your computer through your phone & earbuds** — Stream games, videos, or music from your computer straight to your phone so you can listen with your favorite earbuds from the couch or anywhere nearby.
- **Private, with zero accounts or cloud** — Audio goes straight between your phone and your computer. There is nothing to sign up for, no ads, and no tracking.

---

## Get Started in 3 Easy Steps

### Step 1: Install on your computer

Pick your computer below. If you prefer, you can also check the [full install & troubleshooting guide](https://omamic.m4marvin.com/install.html).

- **Windows** — In PowerShell:

  ```powershell
  irm https://github.com/M4Marvin/omamic/releases/latest/download/install.ps1 | iex
  ```

  Or download and run `omamic-setup-x64.exe` from [GitHub Releases](https://github.com/M4Marvin/omamic/releases). The installer can set up the free [VB-CABLE](https://vb-audio.com/Cable/) helper so apps like Discord, Zoom, or voice typing can pick it up in your computer audio settings. (Listening to computer audio on your phone works right away.)

<details>
<summary><strong>Arch / Omarchy Linux</strong> (click to show commands)</summary>

Open a terminal and paste these three lines:

```sh
echo -e '\n[omamic]\nServer = https://files.m4marvin.com/repo/x86_64\nSigLevel = Optional TrustAll' | sudo tee -a /etc/pacman.conf
sudo pacman -Sy omamic-bin
systemctl --user enable --now omamic
```

</details>

<details>
<summary><strong>Other Linux</strong> (click to show command)</summary>

Open a terminal and paste this line to install for your user account and start it automatically when you log in:

```sh
curl -fsSL https://github.com/M4Marvin/omamic/releases/latest/download/install.sh | sh
```

Prefer a package? `.deb`, `.rpm`, `.tar.gz`, and AppImage downloads for x86_64 and aarch64 are on [GitHub Releases](https://github.com/M4Marvin/omamic/releases).

</details>

<details>
<summary><strong>Let an AI assistant install it for you</strong> (click to show prompt)</summary>

If you use Claude Code, Codex, Cursor, or another assistant that can run commands on your computer, copy and paste this prompt:

```text
Open https://omamic.m4marvin.com/install.html, follow the Linux install instructions for omamic, start the systemd user service, and run `omamic doctor` to verify the setup.
```

</details>

### Step 2: Install on your Android phone

1. Download the latest Android app file (`.apk`) from [GitHub Releases](https://github.com/M4Marvin/omamic/releases) (requires Android 6 or newer).
2. Tap the downloaded file on your phone to install it. If Android asks, allow your browser or file app to install it.
3. Need extra help? Follow the [step-by-step Android install guide](https://omamic.m4marvin.com/install.html#android).

### Step 3: Pair in 10 seconds

1. Connect your phone and computer to the **same home Wi-Fi** (or plug in a USB cable with USB tethering turned on).
2. Open **omamic** on your phone and tap your computer's name when it appears.
3. Confirm the **6-digit code** matches on both screens once — after that, your phone remembers your computer and reconnects automatically.

---

## Everyday Controls

The screen is built to read at a glance from across your desk — no tiny menus or clutter.

- **Start Mic** — Sends your phone's voice to your computer. The button lights up solid when your mic is live. Pick **omamic Microphone** (Linux) or **CABLE Output** (Windows) in your computer audio settings or calling app.
- **Mute** — Tap anytime to silence your mic. A bold outline ring makes it unmistakable when you're muted, even out of the corner of your eye.
- **Start PC Audio + volume slider** — Streams your computer's sound straight to your phone and earbuds. Slide to adjust volume, or double-tap to reset to 100%.
- **Landscape desk-stand & 25 color themes** — Turn your phone sideways to turn it into a balanced desk stand, and switch anytime between 25 light, dark, and high-contrast color themes.

| Landscape Desk-Stand | 25 Dark & Light Color Themes |
| :---: | :---: |
| ![omamic in landscape desk-stand mode with Microphone and PC Audio side by side](docs/media/hero-desk-landscape.png) | ![omamic shown in dark and light color themes side by side](docs/media/showcase-dual-mode.png) |

---

## Quick Answers

**Do I need an account, subscription, or internet connection?**
No. There is no account, no cloud server, and no sign-in. Your phone and computer talk directly over your home Wi-Fi or a USB cable.

**Is there a noticeable audio delay?**
No — it's designed to feel immediate for everyday voice calls, voice typing, gaming chat, videos, and music on a normal home Wi-Fi network. If your Wi-Fi is crowded or weak, plugging in a USB cable makes it even steadier.

**How do I reduce fan or keyboard noise?**
Open the microphone settings inside the app to turn on background noise removal. You can pick Light, Balanced, or Max depending on how noisy your room is, and gently shape how your voice sounds with simple sliders.

**Should I use Wi-Fi or a USB cable?**
Wi-Fi is easiest for moving around the room or listening from the couch. A USB cable (with USB tethering enabled in your phone's settings) is great when you're at your desk, when public Wi-Fi blocks devices from seeing each other, or when you want a rock-solid connection while keeping your phone charged.

**Where do I get help if something isn't working?**
Start with the [install & troubleshooting guide](https://omamic.m4marvin.com/install.html). On Linux or Windows, you can also run `omamic doctor` to spot common setup issues and print plain fixes. Still stuck? Open a note on [GitHub Issues](https://github.com/M4Marvin/omamic/issues) and describe what happened.

---

## For Developers & Documentation

Interested in how omamic is built, contributing a fix, or reading the full technical docs?

- [`DESIGN_PHILOSOPHY.md`](DESIGN_PHILOSOPHY.md) — Visual design language, color polarity, and UI rules.
- [`WEB_DESIGN_PHILOSOPHY.md`](WEB_DESIGN_PHILOSOPHY.md) — Design rules for the companion website.
- [`docs/architecture.md`](docs/architecture.md) — System architecture, wire protocol, pairing, and storage layout.
- [`docs/ENGINE-REFERENCE.md`](docs/ENGINE-REFERENCE.md) — Detailed reference for the Rust crates, audio engine, backends, and DSP.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — Building from source, dev environment, and contribution checks.
- [`PRIVACY.md`](PRIVACY.md) — Local storage, network paths, and Android permissions.
- [`SECURITY.md`](SECURITY.md) — Reporting security issues and supported versions.
- [`LICENSE`](LICENSE) — Free and open-source under **GPL-3.0-or-later** (with [`LICENSE-EXCEPTION`](LICENSE-EXCEPTION) and [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES)).
