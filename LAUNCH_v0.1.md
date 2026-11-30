# omamic — v0.5.0 Launch Spec & Agent Handoff

> **PURPOSE OF THIS FILE:** This is the single source of truth for shipping
> `omamic` **v0.5.0** (Omarchy/Arch Linux first). Follow these instructions
> literally. Do not improvise scope, do not add features from the post-launch
> list, and do not rewrite the marketing tone.
>
> **AMENDED 2026-11-30 (maintainer decision):** the launch version is
> **v0.5.0**, matching the repo, not the v0.1.0 this file originally said.
> All version references below have been updated. "Never call it v1.0" still
> applies.

---

## 1. HARD GUARDRAILS FOR AGENTS (READ FIRST)

1. **Version is `v0.5.0` — NEVER call it `v1.0`.**
   It is an early release. Bugs and rough edges are expected and should be
   communicated honestly.
2. **Omarchy / Arch Linux ONLY for this launch.**
   Do NOT work on Windows installers, VB-CABLE automation, `winget`, or Windows
   tray flyouts right now. Those are deferred to post-launch.
3. **Do NOT touch the license.**
   The MIT vs. GPL-3.0 decision is being handled separately by the human
   maintainer. Do NOT edit `LICENSE`, `Cargo.toml` license fields, or make
   unverified license claims in new copy. Keep whatever is currently in the repo
   until explicitly told otherwise.
4. **Respect the "No" List (Architecture Principles):**
   - **No desktop GUI app** that duplicates the phone UI. The phone is the UI;
     the desktop is a quiet background service.
   - **No cloud, no accounts, no telemetry, no analytics.** Local LAN/USB only.
   - **No root/admin rights** required to install or run the service itself
     (installs to `~/.local`, runs as a `systemd --user` service).
   - **No new desktop UI surfaces** (Quickshell, Waybar, tray) until after
     v0.5.0 ships.
5. **Keep asset names and URLs in strict sync:**
   - Android APK: `omamic-0.5.0.apk`
   - Linux tarball: `omamic-0.5.0-linux-<arch>.tar.gz`
   - AUR package: `omamic-bin` (install command: `paru -S omamic-bin`)
   - Agent playbook: `docs/agents-install.md`
   - Agent discovery: `site/llms.txt`
   - Human install page: `site/install.html`

---

## 2. WHAT ALREADY EXISTS (DO NOT REBUILD)

- **Audio:** Phone mic -> computer (primary) and computer audio -> phone
  (listen-back mode). Works over Wi-Fi and USB tethering.
- **Audio processing:** Real-time noise suppression via DeepFilterNet3 (ONNX
  model shipped with desktop package), plus filters/EQ support.
- **Transport:** Encrypted QUIC/TLS over local network or USB. mDNS discovery
  (`_omamic._udp.local.`, UDP `47165`) + pair-by-IP fallback.
- **Linux audio sink:** Exposes a native virtual microphone named
  **`omamic Microphone`** on PipeWire 1.0+ / PulseAudio.
- **Desktop service:** `omamic` background daemon (`systemd --user`), pairing
  approval dialog, optional trusted mode, CLI (`omamic devices`,
  `omamic forget NAME`, `omamic forget --all`), log files.
- **Phone app (Android 6+):** One-tap connect, live level ring, mute, listen
  mode, quick device switch, diagnostics screen, Catppuccin Mocha dark theme,
  drawn icon set, `foss` and `play` flavors, Spanish localization.
- **Packaging:** `packaging/arch/` PKGBUILD already exists; `install.sh`,
  `.deb`, `.rpm`, and NixOS flake also exist.

---

## 3. MARKETING POSITIONING, TONE & COPY BANK

### The Core Hook (Why People Care)
Omarchy is built to run on any machine—not just MacBooks. Most desktop PCs
don't have a microphone at all, and most non-Mac laptops have terrible, muddy
mics. Buying a decent standalone mic is expensive.

Meanwhile, modern workflows—especially **AI dictation** (Superwhisper,
Voxtype, Hex)—depend on clean voice input. You shouldn't have to buy a $100
microphone just to use dictation when you already have a great microphone in
your pocket (calling is literally a phone's core job).

`omamic` turns your Android phone into a native Linux microphone over local
Wi-Fi or USB—complete with real-time noise filtering (DeepFilterNet3), EQ, and
listen-back mode—so AI dictation and calls just work on any desktop or laptop.

### Voice & Tone Rules
- **DO:** Write in a grounded, practical, lowercase-friendly, terminal-native
  voice (matches the Omarchy aesthetic). Be honest that this is `v0.5`.
- **DO:** Lead with the concrete problem (no mic / bad laptop mic -> AI
  dictation doesn't work -> use your phone instead of buying hardware).
- **DO:** Mention concrete tools Linux/Omarchy users actually use: PipeWire,
  Superwhisper, Voxtype, Hex, `paru -S omamic-bin`.
- **DON'T:** Use corporate hype ("revolutionary", "seamless synergy",
  "next-gen", "game-changer", "elevate your workflow").
- **DON'T:** Pitch it as a "general streaming studio" or overpromise v1.0
  stability.

### Approved Copy Examples (Use or Adapt Closely)

**One-liner (GitHub description / meta tag):**
> Turn your Android phone into a local-only Linux mic for AI dictation
> (Superwhisper, Voxtype, Hex) and calls — with DeepFilterNet3 noise filtering,
> EQ, and listen-back.

**README Hero Section:**
```markdown
# omamic (v0.5)

Use your phone as a clean, local-only microphone for Linux.

Omarchy runs everywhere, but not every desktop has a mic—and most non-Mac
laptop mics sound terrible. If you want to use AI dictation (Superwhisper,
Voxtype, Hex) or take calls without buying an external mic, just use the phone
already in your pocket.

- **Local-only:** Encrypted QUIC/TLS over Wi-Fi or USB. No cloud, no accounts,
  no telemetry.
- **Clean audio:** Real-time DeepFilterNet3 noise suppression, EQ/filters, and
  listen-back mode.
- **Native PipeWire mic:** Shows up as `omamic Microphone`—works directly with
  dictation tools, browsers, and Discord.
- **Phone is the UI:** The desktop runs a tiny background service. Control
  everything from your phone.

> **Early release (`v0.5`):** Core audio and Omarchy/Arch support work well,
> but expect rough edges. Bug reports are welcome.

### Quick install (Omarchy / Arch)
paru -S omamic-bin

```

**Show HN / Reddit Title Examples:**

* **Show HN:** `Show HN: omamic (v0.5) – Use your Android phone as a local Linux mic for AI dictation`
* **r/hyprland / r/archlinux / r/linux:** `I built omamic (v0.5) so you don't need to buy a mic for Linux AI dictation — turns your Android phone into a native PipeWire mic over Wi-Fi/USB`

**Short Launch Post Body (Reddit / Omarchy Discord):**

```text
Not every Linux desktop has a mic, and most non-Mac laptop mics are rough—which
makes AI dictation (Superwhisper, Voxtype, Hex) frustrating unless you buy a
dedicated mic.

Your phone already has a great mic, so I built omamic (v0.5):
- Turns your Android phone into a native PipeWire mic (`omamic Microphone`)
- 100% local over Wi-Fi or UDP (QUIC/TLS, no accounts, no cloud)
- Real-time DeepFilterNet3 noise filtering, EQ, and listen-back mode
- Tiny systemd user service on desktop; all controls live on the phone

Install on Omarchy / Arch:
  paru -S omamic-bin

Then install the Android APK from the release page, open the app, and tap your
computer.

It's v0.5, so there will be bugs—run `omamic doctor` if anything acts up, and
let me know what breaks!

```

---

## 4. v0.5.0 LAUNCH GATE (EXACT TASKS & ACCEPTANCE CRITERIA)

Complete these tasks in order. Do not start post-launch work until every item
here passes its acceptance criteria.

### Task 1: Implement `omamic doctor` CLI command

* **Goal:** One command that diagnoses the desktop setup and prints actionable
one-line fixes.
* **Must check:**
1. PipeWire / PulseAudio running and `omamic Microphone` virtual source
creatable/visible.
2. `systemd --user` service (`omamic`) installed and active.
3. Firewall / UDP port `47165` reachable (detect `ufw`, `firewalld`, or
`nftables` if active and print the exact allow command if blocked).
4. mDNS / Avahi availability (`_omamic._udp.local.`).


* **Output format:** Clean terminal output with `[OK]`, `[WARN]`, `[FAIL]`
prefixes and a copy-pasteable fix command on the line immediately below any
failure.
* **Example output:**
```text
omamic doctor (v0.5.0)
[OK]   systemd user service: active (running)
[OK]   audio backend: PipeWire 1.2.x (omamic Microphone ready)
[FAIL] firewall: UDP 47165 appears blocked by ufw
       Fix: sudo ufw allow 47165/udp
[OK]   mDNS discovery: active

```

### Task 2: Add first-run desktop notification

* **Goal:** The background service must not be silently invisible on first run.
* **Behavior:** On the first successful start of the `omamic` daemon (track via
a small marker file in `~/.local/state/omamic/` or `~/.config/omamic/`),
send a standard desktop notification (`notify-send` / freedesktop D-Bus
notification):
* **Title:** `omamic ready`
* **Body:** `Open the app on your phone and tap this computer.`


* **Constraint:** Must fail gracefully if no notification daemon is running
(log a warning, never crash the service).

### Task 3: Publish `omamic-bin` to the AUR

* **Location:** Existing PKGBUILD in `packaging/arch/`.
* **Steps:**
1. Update `pkgver` to `0.5.0` and update checksums to match the
`omamic-0.5.0-linux-<arch>.tar.gz` GitHub release asset.
2. Test a clean build and install via `makepkg -si` and `paru -S omamic-bin`
on Arch/Omarchy.
3. Confirm `omamic doctor` passes immediately after install.



### Task 4: End-to-end dictation verification (Manual/QA)

* Connect Android phone over Wi-Fi and over USB tethering.
* Select `omamic Microphone` as the input device in PipeWire.
* Verify clean transcription in at least one dictation tool (Superwhisper,
Voxtype, or Hex) with DeepFilterNet3 enabled.
* Verify listen-back mode (computer audio -> phone) works without feedback.

### Task 5: Tag & Upload `v0.5.0` Release Assets

* Create GitHub release `v0.5.0` (mark as pre-release if desired, or clearly
labeled `v0.5.0`).
* Upload:
* `omamic-0.5.0.apk`
* `omamic-0.5.0-linux-x86_64.tar.gz` (and `aarch64` if built)
* SHA256 checksums file.



### Task 6: Update Docs, Site & Agent Playbook

* Update `README.md` using the Hero copy above, embedding the `fframes` video
at the top.
* Update `site/install.html`: put `paru -S omamic-bin` + `omamic-0.5.0.apk`
above the fold.
* Update `docs/agents-install.md` and `site/llms.txt` so all URLs and
filenames point to `v0.5.0` and verify raw URLs return HTTP 200.

---

## 5. LAUNCH VIDEO SPEC (`fframes`)

Build a **35-second programmatic promo + real A/B audio demo** using **fframes**
by Dmitriy Kovalenko (`https://github.com/dmtrKovalenko/fframes`).

### Setup

* Install the fframes skill for agent-assisted authoring:
`npx skills add https://fframes.studio`
* **Visual style:** Strict **Catppuccin Mocha** palette to match the phone app:
* Base background: `#1e1e2e`
* Surface: `#313244`
* Text: `#cdd6f4`
* Subtext: `#a6adc8`
* Accent (active/connected): `#a6e3a1` (Green) or `#89b4fa` (Blue)
* Warning/noisy waveform: `#f38ba8` (Red)


* **Specs:** 1920x1080 (16:9), 30fps, H.264 MP4 with `-movflags +faststart`
(required for instant inline playback in GitHub READMEs and Reddit).

### Required Audio Assets (Recorded by Human)

Record the exact same 1-sentence dictation prompt twice:

1. `bad_mic.wav`: Recorded on a noisy laptop mic (with fan/room noise).
2. `omamic_clean.wav`: Recorded through `omamic` + DeepFilterNet3 over Wi-Fi.

### Scene-by-Scene Script (35 seconds total)

| Time | Scene | Visuals | Audio / Caption |
| --- | --- | --- | --- |
| **0:00–0:08** | **The Pain** | Jagged red (`#f38ba8`) waveform on `#1e1e2e` background. Dictation box showing garbled/misheard text. | Play `bad_mic.wav`. Caption: *"Your laptop mic sounds like this."* |
| **0:08–0:15** | **The Install** | Clean terminal window typing `paru -S omamic-bin` -> desktop notification toast: *"omamic ready"*. | Subtle keystroke/chime SFX. Caption: *"Don't buy a $100 mic. Use your phone."* |
| **0:15–0:20** | **The Tap** | Phone orb UI (Catppuccin Mocha) tapped once -> ring glows green (`#a6e3a1`), status: `Connected • 48 kHz`. | Soft connect chime. |
| **0:20–0:29** | **The Proof** | Smooth green waveform + live dictation text appearing cleanly word-for-word. Badges: `Local QUIC/TLS` • `DeepFilterNet3` • `EQ & Listen-back`. | Play `omamic_clean.wav`. Caption: *"Same sentence. Through omamic."* |
| **0:29–0:35** | **End Card** | `omamic` logo + `v0.5` badge + `paru -S omamic-bin` + GitHub URL. | Music fade out. Subtitle: *"Your phone is your best mic."* |

---

## 6. LAUNCH DISTRIBUTION WAVE

Once Tasks 1–6 and the `fframes` video are complete, post in this order:

1. **Omarchy community** (Discord / GitHub Discussions) — lead with the
`paru -S omamic-bin` one-liner and the 35s video.
2. **Reddit** (`r/hyprland`, `r/archlinux`, `r/linux`) — upload the MP4
directly as a native video post (do not post a bare GitHub link; native
videos get far higher engagement). Put the install command and repo link in
the top comment.
3. **Hacker News** (`Show HN`) — link to the GitHub repo or `site/install.html`
with the embedded video at the top.

---

## 7. POST-LAUNCH ROADMAP (DO NOT BUILD DURING v0.5.0)

Only revisit these after v0.5.0 is live and initial feedback is collected:

* **Localhost IPC** (D-Bus on Linux, local socket on Windows) for state/level/mute.
* **Quickshell widget** (Omarchy/Hyprland) and **Waybar module**.
* **Windows polish:** VB-CABLE auto-detect/install flow, `winget` manifest,
Windows tray flyout.
* **Play Store listing** (`play` flavor) once the site and video are proven.
* **License finalization** (MIT vs. GPL-3.0 decision by maintainer).
