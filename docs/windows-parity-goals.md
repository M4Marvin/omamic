# Windows parity — goals

What "good on Windows" means for omamic. This file is the reference for the
Windows-polish step, the same way `vision.md` is the reference for the
project as a whole: goals, not a task list. The tasks follow from the goals.

## What omamic is

omamic turns an Android phone into a wireless microphone (and speaker) for a
computer, over Wi-Fi or USB. Local-only and encrypted, no accounts, no cloud.
The phone app is the user interface; the desktop part is a small background
service. Noise suppression (DeepFilterNet3, ONNX model) ships inside the
desktop package. See `vision.md` for the full picture.

Two desktop platforms exist:

- **Linux** (Arch/Omarchy first, then any distro with PipeWire): installed by
  a pacman repo, a per-user install script, distro packages, or a NixOS
  flake. Runs as a systemd user service. This is the polished experience.
- **Windows**: installed by a per-user Inno Setup installer built from
  `packaging/windows/omamic.iss`. Autostarts at sign-in, lives in the tray,
  no admin rights needed for omamic itself. Released for the first time in
  v0.5.0. The README says it plainly: expect rough edges, more so on Windows.

## Where Windows stands today (state at v0.5.0)

Written right after installing omamic 0.5.0 on a real Windows 11 machine,
where it replaced the predecessor fork (litz / AirMic). Facts observed:

- The v0.5.0 GitHub release has no Windows installer, although the README and
  `docs/agents-install.md` both tell Windows users to download
  `omamic-setup-<version>.exe` from the releases page. The Linux assets and
  the APK are all there; the Windows artifact was never uploaded, and there
  is no CI to build it.
- `omamic doctor` prints: "doctor only diagnoses the Linux desktop setup."
  A Windows user has no equivalent one-command health check.
- The release `SHA256SUMS` file covers only the Linux and Android assets.
- Install, autostart, tray, pairing and listening-to-the-PC all work as the
  installer promises. Microphone mode needs the VB-CABLE virtual audio
  driver, which the installer links to but does not install.
- Firewall access for UDP 47165 (discovery/audio) had to be added by hand
  with an elevated command.

## Goals

### 1. Windows is a first-class platform, not an afterthought

The same "install, pair, done" experience the README promises for
Arch/Omarchy holds on Windows: release assets, docs and troubleshooting all
assume someone arrives on Windows and succeeds without reading
Linux-flavored instructions.

### 2. Nothing critical is hand-built or forgotten at release time

Every release produces every platform's artifacts — Windows setup included,
with checksums — automatically. "Fully done" means every platform is
actually downloadable, and docs never point at an asset that does not exist.

### 3. Diagnosing Windows is as easy as diagnosing Linux

`omamic doctor` gives Windows users the same one-command, tells-you-the-fix
health check it gives Linux users, covering the things Windows uniquely
depends on.

### 4. The known Windows friction points have guided paths

The things Windows uniquely needs — the virtual audio driver for microphone
mode, firewall/port setup, autostart, tray behavior — either just work, are
set up during install, or are surfaced by clear guidance instead of being
discovered as failures.

### 5. Windows docs and site match reality

README, `docs/agents-install.md`, `docs/troubleshooting.md` and the site's
install page describe Windows accurately and consistently, verified against
an actual Windows machine.

## What done looks like

A person on Windows installs from the release page, pairs a phone, uses the
phone as a microphone and listens to the PC, and only touches a terminal if
something is wrong — in which case `omamic doctor` names the problem and
the fix. Nothing in that path depends on a hand-uploaded file or a doc
sentence that has drifted from reality.

## Non-goals

- No desktop UI beyond what `vision.md` allows: status and one-tap actions
  only, the phone stays the main interface.
- No admin rights required to install omamic itself. Elevated rights remain
  the user's choice, needed only for drivers (VB-CABLE) and the firewall
  exception.
- No auto-installing drivers or changing system audio settings silently.
  Anything touching the system asks first.
- No Windows-specific transport, pairing or protocol differences: the same
  protocol, the same pairing model as Linux.
