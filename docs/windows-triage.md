# Windows triage — 2026-12-01

Problems found while installing omamic on a real Windows 11 machine, replacing
the predecessor fork (litz / AirMic), and getting a phone paired and talking
through it. Written the day it happened, while the details were fresh. Each
problem has the symptom, the cause, the evidence, and where it stands. Read
together with `windows-parity-goals.md`, which turns these findings into
goals.

The machine: Windows 11 x86_64, omamic connected by Ethernet at
192.168.0.59/24 (network profile Private), phone on the same subnet by Wi-Fi
at 192.168.0.48, zone Arabian Standard Time (UTC+4). Times below are UTC from
`%LOCALAPPDATA%\omamic\omamic.log`; local time is UTC+4.

## 1. The release had no Windows installer

**Symptom.** The README and `docs/agents-install.md` tell Windows users to
download `omamic-setup-<version>.exe` from the releases page. The v0.5.0
release (2026-11-30) has no such asset: only `install.sh`, the Linux
tarball, the APK, `.rpm` and `.deb`, and a `SHA256SUMS` that covers none
of the Windows story.

**Cause.** Releases are built by hand. There is no CI (the repo has no
workflows), and the Inno Setup project (`packaging/windows/omamic.iss`) is
compiled on a developer machine — so the Windows artifact depends on one
person remembering to build and upload it.

**Fix.** For v0.5.0, the installer was built locally with the Inno Setup 6
already on the machine (`ISCC /DAppVersion=0.5.0 packaging/windows/omamic.iss`)
and run silently. The real fix is CI that builds every platform's artifacts,
uploads them, and regenerates `SHA256SUMS` so a missing platform is a failed
pipeline, not a doc that points at nothing. (Goal 2 in
`windows-parity-goals.md`.)

**Status.** Worked around for v0.5.0; open upstream.

## 2. `omamic doctor` does nothing on Windows

**Symptom.** `omamic doctor` prints "[WARN] doctor only diagnoses the Linux
desktop setup" and stops.

**Cause.** The checks it runs are Linux-shaped: systemd user units, PipeWire,
firewalld-style ports.

**Why it matters here.** This session's problems (broken driver instance,
unfriendly device name, firewall port) are exactly what a Windows doctor
should name. A Windows user with today's failure would see a hint line on
the phone and nothing on the computer.

**Status.** Open upstream. (Goal 3.)

## 3. A broken duplicate VB-CABLE driver instance

**Symptom.** The desktop log at every start: "virtual microphone unavailable:
install VB-CABLE, then select CABLE Output in calling apps; listening remains
available" — although VB-CABLE was installed and its endpoints existed.

**Cause.** Two VB-CABLE driver instances existed in the device tree:

- `ROOT\MEDIA\0000` — Code 10, "This device cannot start". A leftover from
  a previous install or upgrade.
- `ROOT\MEDIA\0001` — working properly. Its endpoints are the ones in use,
  named `Speakers (2- VB-Audio Virtual Cable)`,
  `CABLE In 16 Ch (2- …)` and `CABLE Output (2- …)`.

omamic matched the broken instance by name, failed to open it, and gave up;
the healthy one was invisible to it (see problem 4).

**Fix.** Removed the broken instance with an elevated
`pnputil /remove-device ROOT\MEDIA\0000`. Removing a Code-10 duplicate is
safe; the working instance and its endpoints were untouched.

**Status.** Fixed on this machine. Upstream, omamic should not let one dead
device instance disable the whole microphone path: skip devices that fail to
open and try the next match (and see problem 4, which made the healthy device
unmatchable anyway). (Goal 4.)

## 4. Exact-name match breaks on Windows' dedup naming

**Symptom.** Same as problem 3, and it survived the cleanup of the broken
instance: after `0000` was removed, the start warning still appeared.

**Cause.** `crates/desktop/src/audio/wasapi/mod.rs`:

    fn is_cable(device: &wasapi::Device) -> bool {
        device.get_interface_friendlyname()
            .is_ok_and(|name| name == "VB-Audio Virtual Cable")
    }

When two devices would carry the same friendly name, Windows renames the
second to `2- VB-Audio Virtual Cable` (then `3- `, and so on). That is why
this machine's working endpoints all read `(2- …)`. After the cleanup, the
only remaining instance was the renamed one, so the exact `==` match failed
and omamic behaved as if VB-CABLE were not installed at all. Any user who has
reinstalled VB-CABLE, or has it twice, hits this.

**Fix.** Stop matching names altogether. A name — the interface friendly
name the driver registers, or the endpoint name users can edit in Sound
settings — is not identity. omamic now walks the Plug and Play tree instead:
each active endpoint lives under a `SWD\MMDEVAPI\` device node whose parent
is the audio adapter, and the adapter reports its driver service as a device
property (`DEVPKEY_Device_Service`). VB-CABLE installs the service
`VBAudioVACMME`, which survives reinstalls and Windows' dedup renames and
is invisible to users. `is_cable()` resolves the endpoint node with
`CM_Locate_DevNodeW`, reads the parent's service with
`CM_Get_DevNode_PropertyW` and compares it to `VBAudioVACMME`.

Two CfgMgr32 details cost time and are worth recording: the property call
rejects a null property-type pointer (`CR_INVALID_POINTER`, not the
documented-but-ignored optional it looks like), and it returns raw property
data (a `REG_SZ` UTF-16 string), not a `PROPVARIANT`. The first size probe
must also pass a valid pointer, then returns `CR_BUFFER_SMALL` with the
length.

Verified on this machine: the walk resolves both render endpoints to
`VBAudioVACMME` while other adapters resolve to their own services
(`HdAudAddService`, `NVHDA`, `SteamStreamingSpeakers`), and omamic
opened the virtual microphone after the swap.

**Status.** Fixed locally, committed; open upstream. The matcher now
tolerates Windows' dedup naming, endpoint renames and reinstalls by
construction instead of by string surgery.

## 5. The phone hangs on "Connecting…" when the desktop mic is missing

**Symptom.** With the phone connected (Monitor streaming worked, 19-21 ms,
48 kHz, 0 drops), tapping the microphone put it in "Connecting…" — sometimes
with the hint "Make sure your computer's firewall allows omamic on UDP port
47165" — and it stayed there for minutes. Nothing appeared in the desktop
log.

**Cause.** The desktop advertises microphone availability (`mic_available`
comes straight from whether `Render::open()` succeeded), and the phone app
ignores it: it shows a connecting spinner for a microphone the computer has
already said it does not have. The firewall hint is a guess that happens to
be wrong here — the traffic path was fine, the mic device was not.

**Fix.** The desktop now reports the microphone's availability as a field on
`DesktopRoutes` (`mic_available`), pushed over the control stream whenever it
changes, and the phone acts on it in both directions. When the computer
refuses `Start(Mic)` because the mic is missing, the phone stops asking and
shows its existing "the computer has no virtual microphone" verdict instead
of the spinner; the mic orb no longer sits on "Connecting…" for a question
already answered. When the mic disappears mid-stream, the desktop stops the
mic direction gracefully — the control plane and listening keep working,
where a dropped session used to force a reconnect — and the phone stops its
own encoder and records why.

Verified with new tests on both ends: the desktop
(`a_virtual_microphone_that_goes_away_stops_the_mic_not_the_session`) stops
the mic, pushes the change and keeps answering, and the phone
(`a_virtual_microphone_that_goes_away_stops_ours`) stops its encoder and
surfaces the refusal.

**Status.** Fixed locally, committed; open upstream. Not Windows-specific:
any machine without a mic route gets the same clear message now.

## 6. The firewall hole is the user's job

**Symptom.** First run, phone shows the computer Offline; adding
`netsh advfirewall firewall add rule name=omamic dir=in action=allow
protocol=UDP localport=47165 profile=private remoteip=localsubnet`
needs elevation (UAC), which a silent per-user install cannot do itself.

**Cause.** The installer is deliberately per-user with
`PrivilegesRequired=lowest`, and Windows blocks unsolicited inbound UDP by
default. The installer's finish text tells the user to "allow UDP 47165 on
your private-network firewall", which on Windows means finding netsh or the
Defender UI themselves.

**Notes.** mDNS (UDP 5353) has no explicit allow rule either; discovery
worked here because the phone keeps the paired computer's address, but a
fresh Nearby list on a locked-down machine may need `5353` allowed too.
Outbound is unrestricted, so PC-to-phone paths (adb, replies) always worked —
the asymmetry made the failure look one-sided.

**Status.** Open upstream. Options to weigh against the "no silent system
changes" rule in `vision.md`: an optional elevated firewall step in the
installer (unchecked by default, like the VB-CABLE link today), a doctor
check that prints the exact netsh command, or a first-run prompt in the
tray. (Goal 4.)

## 7. Leftovers from the predecessor app

**Symptom.** Mixed signals after switching from litz to omamic: the
`android` helper script reported "app NOT installed" while omamic was
installed (it still probes `audio.litz`); the user PATH kept a
`…\Programs\Litz Audio` entry pointing at a deleted folder; the phone had
the old app uninstalled and the new one paired within minutes.

**Cause.** litz was the same product under a previous identity
(AirMic 0.5.0-fork5, package `audio.litz`). Its uninstaller cleaned its own
Run key and folder but not the PATH entry; the local tooling never learned
the new package name.

**Status.** PATH cleaned by hand; the helper needs its package name updated.
A small note for any future rename: uninstallers should sweep PATH, and
helper scripts should take the package name as an argument.

## 8. Phone clock an hour and a half fast

**Symptom.** Phone showed 06:09 when the PC (verified against an HTTP Date
header, accurate to the second) said 04:54 local.

**Cause.** The phone's clock is set manually (or to the wrong zone), not to
network time.

**Why it matters.** omamic's transport is QUIC/TLS. A clock fast enough to
run past a certificate's NotBefore window, or a slow clock before it, would
fail handshakes in ways that look like network trouble. Pairing worked here,
so the skew was tolerated, but it is the kind of environment factor a doctor
check should rule out.

**Status.** User-side fix (enable network time on the phone). Candidate for
a doctor/phone-app check.

## Timeline

    00:05:08Z  daemon start (predecessor upgrade path), listens on 47165
    00:05:42Z  phone pairs (trusted mode), connects
    00:38:21Z  daemon restart: "virtual microphone unavailable" (problem 3+4)
    00:38:58Z  phone reconnects
    00:39:08Z  phone unpairs (user), re-pairs 2 s later, connects
    00:43:26Z  drop: "the phone stopped answering" after 4m16s
    00:45:32Z  reconnect; 00:45:34 connection lost; audio flaps; 00:45:53 stable
    00:47:59Z  daemon restart (after removing the broken device): still no mic
    00:48:04Z  reconnect (monitor route now NVIDIA HDMI output)
    00:48:47Z  connection lost; unpair/repair 00:48:51-54; connects
    00:53:07Z  patched daemon starts, no mic warning; phone reconnect pending

Two disconnect causes appear in the log: "the phone stopped answering" and
"connection lost", both mid-stream, both recovering on reconnect. Wi-Fi
power-save on the phone is the prime suspect; nothing on the PC pointed the
other way. If it recurs, log the interval and the last frames — the
Windows-parity work should not silently inherit phone-side drop bugs.

## What worked

Worth saying, because it frames the parity gap: install, autostart, tray,
pairing (including unpair/re-pair without prompts, trusted mode), Monitor
streaming at 19-21 ms with 0 drops, and the whole per-user/no-admin install
model. The bones are good; problems 1-6 are the polish.
