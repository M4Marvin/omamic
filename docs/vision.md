# omamic — vision and roadmap

Where omamic is, where it's going, and why. This file is the reference for
deciding what to build next: if an idea doesn't serve the purpose or fit the
principles, it doesn't go in.

## Purpose

Every phone made in the last decade contains a better microphone than any
laptop — and almost every webcam mic is terrible. omamic turns the phone you
already own into a wireless microphone (and speaker) for a Linux or Windows
computer, over Wi-Fi or USB.

- **Local-only.** Audio travels between the phone and the computer, encrypted,
  over the LAN or a cable. No accounts, no cloud, no analytics, no accounts.
- **The phone is the UI.** The desktop part is a small background service.
  You operate omamic from the phone; the computer should feel like an
  accessory.
- **Free and open.** GPL-3.0-or-later, forever.
- **Rides the omarchy aesthetic:** small, lowercase, terminal-native,
  installable the way the Linux community expects things to be installable.

## Principles (the "no" list)

- No desktop app that duplicates the phone UI. Status and one-tap actions
  only — mute, switch, stop.
- No cloud relay, no accounts, no telemetry.
- No admin rights required to install the service itself (drivers are the
  only exception, on Windows).
- No new surface without a thin client over the same daemon: one state
  source, many skins.

## Current features

### Audio

- Phone microphone → computer (the main direction), and computer audio →
  phone (listen mode).
- Works over Wi-Fi and over USB tethering.
- Real-time noise suppression on the phone with DeepFilterNet3 (ONNX model
  shipped with the desktop package).
- Encrypted transport (QUIC/TLS) between phone and computer; audio never
  leaves the local network.
- Shows up as a native microphone: **omamic Microphone** on Linux
  (PipeWire 1.0+ / PulseAudio), **CABLE Output** on Windows (via free
  VB-CABLE driver).

### Desktop

- `omamic` background service: systemd user service on Linux (no root,
  installs to `~/.local`), per-user install + autostart on Windows.
- mDNS discovery (`_omamic._udp.local.`, UDP 47165) plus pair-by-IP fallback.
- Pairing with an approval dialog on the desktop; optional trusted mode so
  re-pairing is silent.
- CLI: `omamic devices`, `omamic forget NAME` / `omamic forget --all`.
- Packaging: checksum-verified `install.sh`, `.deb`, `.rpm`, NixOS flake with
  `services.omamic.enable` module, Inno Setup installer for Windows.
- Log files on both platforms; crash-safe no-console wrapper on Windows
  (`omamicw`).

### Phone (Android 6+)

- One-tap connect, live level ring, mute, listen mode, quick device switch.
- Connection state spoken in the notification (state first, address second).
- Diagnostics screen; user-facing failures that say what to do, not what
  broke.
- Catppuccin Mocha design system, dark-only v1, drawn icon set.
- Two flavors: `foss` (no ads) and `play`.
- Spanish localization (app, site, docs).

### Agent-friendly install

- `docs/agents-install.md`: machine-readable install/verify/uninstall
  playbook served from the repo, with safety rules for agents.
- `site/llms.txt` for agent discovery; `site/install.html` as the human page.
- Releases are built locally with the `packaging/` scripts (no CI).

## Roadmap

Ordered by value per effort. The organizing insight: the phone app is good,
the desktop's install and its invisibility are the problems. So: make the
install trivial everywhere, and give the invisible service a legible state.

### Done

- [x] Agent install playbook + install page + `llms.txt`
- [x] Rebrand to omamic (identifiers, packaging, site, store metadata)

### Next

- [x] **`omamic doctor`** — one command that checks PipeWire/VB-CABLE,
      firewall port, service enabled, and prints one-line fixes. Compresses
      most of the troubleshooting docs. Shipped for Linux in v0.5.0; the
      Windows half waits for the post-launch Windows pass.
- [x] **First-run notification** — desktop says "omamic ready — open the app
      on your phone and tap this computer" on first start. The service
      shouldn't be silent. Shipped for Linux in v0.5.0.
- [ ] **AUR package** (`omamic-bin`) — PKGBUILD exists in `packaging/arch/`;
      publishing it is the whole task. Omarchy *is* Arch, so this is the
      native install: `paru -S omamic-bin`.

### Then

- [ ] **winget manifest** — wraps the existing Inno installer
      (`winget install omamic`). Deliberately *not* an MSI rewrite: same
      bytes, new distribution.
- [ ] **VB-CABLE inside the install flow** — detect it; if missing, one-click
      download-and-run; final screen ends with "pick CABLE Output as your
      microphone" and a button that opens the Sound control panel. This is
      the real Windows install pain, not the installer format.
- [ ] **Tiny local status/control IPC** — the prerequisite for every widget
      below: a minimal local interface (D-Bus on Linux, a local socket on
      Windows) exposing state, level, mute, device list. Nothing here talks
      HTTP to the internet; it's localhost only.
- [ ] **Quickshell widget** (Omarchy/Hyprland) — connection state, live level
      ring, mute, trust/forget, styled like the phone's orb. Also marketing:
      widget screenshots are the launch content.
- [ ] **waybar module** — same IPC, plain-text output. Omarchy ships waybar;
      this is the fallback for people who don't run Quickshell.
- [ ] **Windows tray flyout** — same IPC: state line ("Streaming from Pixel —
      48 kHz"), mute, device list, quit.

### Parked (deliberately not now)

- **Bundled virtual-mic driver for Windows** — kills the VB-CABLE dependency
  entirely, but it's a driver-signing and licensing project. Revisit when
  the Windows user base justifies it.
- **Play Store listing** — the metadata and flavors already exist; publish
  when there's something to link from the site.
- **MSI** — only if enterprise/Intune deployment ever matters.
- **More locales** — the architecture takes them; wait for demand.

## Distribution notes

- Install paths, in preference order: AUR (Arch/Omarchy) → winget (Windows)
  → `install.sh` (Linux everywhere else) → distro packages → NixOS flake.
- Agents are a distribution channel: the playbook at
  `docs/agents-install.md` is the URL to hand any assistant; the repo must
  stay public for the raw URL and release downloads to work.
- Release assets are named `omamic-setup-<ver>.exe`, `omamic-<ver>.apk`,
  `omamic-<ver>-linux-<arch>.tar.gz` — keep the playbook, site and these
  names in sync when touching packaging.
