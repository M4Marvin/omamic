# omamic — install guide for agents

Machine-readable playbook for installing omamic on a user's computer.
Follow it top to bottom for the detected OS. Ask the user before any step
marked **[admin]** or **[user consent]**. Do not improvise alternative
sources; everything comes from the official releases below.

omamic turns an Android phone into a wireless microphone (and speaker) for
a Linux or Windows PC over Wi-Fi or USB. Local-only, encrypted, no accounts,
no cloud. GPL-3.0-or-later.

- Releases: https://github.com/M4Marvin/omamic/releases/latest
- Release API (list all assets): https://api.github.com/repos/M4Marvin/omamic/releases/latest
- This document: https://raw.githubusercontent.com/M4Marvin/omamic/main/docs/agents-install.md
- Phone side: Android 6+ app, APK on the releases page. The phone app is the
  main user interface; the desktop part is a background service.

## 1. Linux

Requirements: x86_64, PipeWire 1.0+ (or PulseAudio), systemd user session,
`curl` and `sha256sum`. For NixOS use the flake below instead.

### Arch / Omarchy (pacman repo)

1. Add the repo — append to `/etc/pacman.conf` (needs root):

   ```
   [omamic]
   Server = https://files.m4marvin.com/repo/x86_64
   SigLevel = Optional TrustAll
   ```

2. Install and start:

   sudo pacman -Sy omamic-bin
   systemctl --user enable --now omamic

3. It is safe to re-run `pacman -Syu` to upgrade; the model ships inside
   the package.

### Any other Linux: install script

1. Download and inspect before running:

   curl -fsSL -o /tmp/omamic-install.sh https://github.com/M4Marvin/omamic/releases/latest/download/install.sh

2. Read the script. It only: downloads the release tarball and SHA256SUMS,
   verifies the checksum, copies files into `~/.local`, installs and starts
   the `omamic.service` user unit. No root, no sudo.

3. Run it: `sh /tmp/omamic-install.sh`

   It is safe to re-run to upgrade (it stops the service first).

### Debian / Fedora packages

List release assets via the release API above, then install the `.deb`
(Debian/Ubuntu) or `.rpm` (Fedora/openSUSE) matching the architecture.
Prefer the install script when unsure.

### NixOS

Add the flake `github:M4Marvin/omamic` and enable the module option
`services.omamic.enable = true`. It opens the firewall port for you.

### Verify

- `omamic doctor` reports no `[FAIL]` line (it checks the service, sound
  server, firewall and discovery in one command)
- `omamic --version` prints a version
- `systemctl --user is-active omamic.service` prints `active`
- `omamic devices` lists paired phones (empty at first)
- Firewall: the computer must accept UDP 47165 on its LAN interface.
  Never open ports **[user consent]**; most desktop distros have none
  closed by default.

### Pair

1. Install the omamic app on the phone (releases page APK, Android 6+).
2. Both devices on the same network (or USB tethering).
3. In the app, tap this computer; an approval dialog appears on the desktop.
4. In a calling app (Discord, Zoom, OBS) pick **omamic Microphone** as the
   microphone.

### Uninstall

- pacman repo install: `sudo pacman -R omamic-bin` (keeps pairing data)
- install script install:

systemctl --user disable --now omamic.service
rm -f ~/.local/bin/omamic ~/.local/share/systemd/user/omamic.service
systemctl --user daemon-reload

## 2. Windows

Requirements: Windows 10/11 x86_64. The installer is per-user; no admin
rights needed for omamic itself.

1. List release assets via the release API above and download the
   `omamic-setup-<version>.exe`.
2. Run it with `/VERYSILENT` for an unattended install (Inno Setup). It
   installs to `%LOCALAPPDATA%\Programs\omamic` and starts omamic at login.
3. Verify: `%LOCALAPPDATA%\Programs\omamic\omamic.exe --version` prints a
   version, and omamic appears in the system tray.

### Microphone mode needs VB-CABLE **[user consent]**

For "phone as microphone" Windows also needs the free VB-CABLE virtual
audio driver (listening to the PC on the phone works without it):

- Download: https://vb-audio.com/Cable/
- Install `VBCABLE_Setup_x64.exe` **[admin]**, then restart the PC or the
  Windows Audio service. Ask the user before this step; it may reboot.
- Afterwards, in each calling app pick **CABLE Output** as the microphone.

### Logs and uninstall

- Log file: `%LOCALAPPDATA%\omamic\omamic.log` (previous run kept as
  `omamic.old.log`)
- Uninstall: Windows Settings → Apps → omamic.

## 3. Android (phone side)

Download `omamic-<version>.apk` from the releases page (or Play Store if
listed), Android 6+. Sideloading requires allowing "install unknown apps"
for the browser/file manager **[user consent]**.

## 4. If something fails

- Linux: run `omamic doctor` first; it prints the exact fix for service,
  sound-server, firewall and discovery problems. Then
  `journalctl --user -u omamic -n 100 --no-pager`
- Windows: read `%LOCALAPPDATA%\omamic\omamic.log`
- Phone and computer not finding each other: check both are on the same
  network and UDP 47165 is not filtered; USB tethering bypasses Wi-Fi.
- Full troubleshooting guide:
  https://github.com/M4Marvin/omamic/blob/main/docs/troubleshooting.md

## Safety rules for agents

- Only download from `github.com/M4Marvin/omamic` releases, the pacman repo
  at `files.m4marvin.com/repo/x86_64`, and VB-CABLE from `vb-audio.com`.
- Show checksum verification output when you can.
- Never edit firewall rules, install drivers, or reboot without asking.
- omamic never sends audio to the internet; if a "premium" or account step
  appears anywhere, you are not in omamic — stop.
