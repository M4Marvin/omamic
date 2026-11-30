# App polish audit — every screen, every state

The final polish pass checklist before the next release build. Walk every
screen top to bottom, in every listed state, and tick the box only when it
looks and behaves right. Each screen also inherits the global checks below.

Ground truth for what exists: `android/app/src/main/java/audio/omamic/`
(`HomeScreen`, `ComputersScreen`, `SettingsScreen`, `SessionUi`,
`PermissionGate`, `NearbyDiscovery`, `VoiceControls`, `Failures`,
`SessionService`) and the failure vocabulary in
`crates/phone/src/failure.rs`.

## Global checks — apply to every screen

- [ ] Dark theme (primary) and light theme both correct
- [ ] Dynamic type at XXL font scale; nothing truncates, clips or overflows
- [ ] Landscape orientation usable; nothing critical is lost to cutouts
- [ ] TalkBack: every control has a label; focus order makes sense
- [ ] Touch targets ≥ 48dp; comfortable thumb reach one-handed
- [ ] Loading, empty and error states are all designed, not blank
- [ ] Haptics consistent (same actions, same weight)
- [ ] Status bar / navigation bar colors match the theme edge to edge
- [ ] Spanish strings exist and read naturally (`values-es`)

## 1. First launch (no permissions, no history)

Source: `MainActivity`, `PermissionGate`, `DevicesApp`.

- [ ] Cold open to a friendly empty state — no spinner hanging forever
- [ ] Microphone permission rationale explains *why* before asking **[user consent]**
- [ ] Microphone permission denied: state explains the fix, offers Settings deep-link
- [ ] "Don't ask again" handled (permanently-denied path, not a silent loop)
- [ ] POST_NOTIFICATIONS (13+): asked at the right moment, skippable without breaking the mic
- [ ] Battery-optimization hint: shown once, dismissible, not nagging
- [ ] No computers yet: empty state names the next action (install on the computer, tap to pair)
- [ ] Second launch: remembered trust state restored, no re-asking

## 2. Computers screen (discovery + pairing)

Source: `ComputersScreen`, `NearbyDiscovery`, `AddComputer`,
`ManualPairDialog`, `PairingCard`, `CodeDisplay`.

- [ ] Empty state while discovery runs: honest, shows it is scanning
- [ ] Discovery finds 1 computer; finds several; stale entries age out or mark offline
- [ ] Discovery unavailable (mDNS blocked, Wi-Fi off, multicast lock): explains, offers manual pair
- [ ] USB-tethered computer appears through the USB path and is distinguishable from Wi-Fi
- [ ] Manual pair dialog: address input validation, paste works, error copy for unreachable host
- [ ] Pairing code display legible; matches what the desktop shows
- [ ] Desktop approval window lapses: clear "timed out, try again" state
- [ ] Desktop refuses / declines: distinct, non-blaming copy
- [ ] Trust revoked from the desktop while pairing: handled mid-flow
- [ ] Already-paired computer: shown as paired, re-pairing does not duplicate entries

## 3. Connected — home

Source: `HomeScreen`, `MicHero`, `MutePill`, `ListenCard`,
`OmamicBars`, `StatusDot`, `QuickSwitchSheet`, `AudioChoiceSheet`,
`SessionService`.

- [ ] Connect transition: not jarring; status dot settles on `connected`
- [ ] Mic hero: on/off reads at a glance; level track animates with real input
- [ ] Level meter feels right with quiet speech, loud speech, silence (no dead zone, no pinning)
- [ ] Mute: instant, obvious state change, survives app backgrounding
- [ ] Listen card (hear the computer on the phone): volume slider, auto-level toggle, no echo
- [ ] Listen-back latency is acceptable on Wi-Fi *and* USB; note both
- [ ] Quick switch between paired computers: sheet opens fast, switch is seamless
- [ ] Audio routing choice (speaker / earpiece / BT) opens, changes, persists per session
- [ ] Bluetooth device connects mid-session: graceful route change, no audio gap storm
- [ ] Screen off: audio keeps flowing (foreground service + wake lock working)
- [ ] Foreground notification: mic-active indication correct, mute action works from it
- [ ] Notification tap returns to the right screen, never a fresh instance
- [ ] Lock screen: controls visible per Android media/mic conventions
- [ ] Leaving the app without disconnecting: stated behavior is consistent
- [ ] Disconnect (by choice): clean teardown, no stuck "microphone on"
- [ ] Phone sleeps: reconnect on wake is quick and silent

## 4. Failure states — every variant, surfaced well

Source: `Failures.kt` over `crates/phone/src/failure.rs`. Each variant gets
a designed surface (banner / dialog / inline) — never a raw string, never a
silent stop. Record where each one surfaces and how recovery reads.

| Failure | Surfaced as | Checked |
|---|---|---|
| `Cancelled` | quiet dismissal, no alarm | ☐ |
| `ConnectTimeout` | banner + retry | ☐ |
| `ControlTimeout` | banner + retry | ☐ |
| `AudioDiscontinuity` | subtle notice, self-heals | ☐ |
| `ConnectionLost` | banner + auto-retry | ☐ |
| `Revoked` | clear "removed on the computer" + unpair action | ☐ |
| `Moved` | explains the computer moved networks | ☐ |
| `Refused` / `ComputerRefused` | says *why* per direction | ☐ |
| `UnexpectedReply` | generic retry, no internals shown | ☐ |
| `ProtocolMismatch` | "update the desktop app" with version guidance | ☐ |
| `IdentityChanged` | explains re-pairing is required | ☐ |
| `InUse` | names the owner, offers to take over per policy | ☐ |
| `OutputsChanged` | notice, offers re-route | ☐ |
| `NotConnected` | prevents acting while offline | ☐ |
| `AudioUnavailable` | points at the audio route fix | ☐ |
| `AudioDeviceDisconnected` | says which device vanished | ☐ |
| `RouteDisconnected` | notice + retry | ☐ |
| `PairingUnavailable` / `PairingDeclined` / `PairingFull` | per-case pairing copy | ☐ |
| `PromptUnavailable` | tells the user to look at the computer | ☐ |
| `Internal` | honest "something broke" + diagnostics link | ☐ |

## 5. Settings

Source: `SettingsScreen`, `SettingRow`, `SectionCard`, `VoiceControls`,
`update.rs` (in-app update), `SessionUi` (diagnostics).

- [ ] Voice processing: None / RNNoise / DeepFilterNet3 — labels + honest descriptions; DFN3 default correct
- [ ] Suppression change applies live (audible while connected), not just next session
- [ ] EQ sliders: fine-touch usable, reset affordance, values persist
- [ ] Input sensitivity / background level: ranges sensible, no dead zones
- [ ] Automatic level toggle: what it does is described in one line
- [ ] Update flow: up-to-date state; update-available state; download → install → restart does not lose the session
- [ ] Diagnostics section: rows populated, copyable, no secrets in the text
- [ ] Every setting persists across process death and reinstalls-over
- [ ] Desktop-side mirrored settings (suppression routes) stay in sync or explain ownership

## 6. USB tethering path

Source: `UsbTether`, `UsbMdns`, `UsbRoutes`.

- [ ] Plug in with tethering on: computer appears via USB path within seconds
- [ ] Unplug: clean failure/notice, not a hang
- [ ] Wi-Fi → USB → Wi-Fi transitions reconnect without re-pairing
- [ ] Reverse tether (USB) with Wi-Fi off works end to end

## 7. Desktop-side mirrors (brief, but part of the same pass)

- [ ] First-run welcome notification appears once, is dismissible, not repeated
- [ ] `omamic doctor` passes on a fresh machine after the README/pacman flow
- [ ] Virtual mic appears as "omamic Microphone" the moment a session starts, disappears on stop
- [ ] Pairing approval dialog on the desktop: 60s window obvious, allow/deny both graceful

## 8. System abuse tests

- [ ] Airplane mode on/off mid-session
- [ ] Network switch (2.4↔5GHz, guest Wi-Fi) mid-session
- [ ] Another app takes the mic (call app) and releases it: omamic recovers or explains
- [ ] Process death: app swiped away mid-session, service keeps audio; relaunch reattaches
- [ ] Reboot: pairing and settings survive; notification reappears only when connected
- [ ] Two phones paired to one computer: second phone sees `InUse` and the copy reads well
- [ ] Android upgrade / WebView-independent smoke: nothing depends on WebView

## Recording results

Capture a screenshot for every checked row (that is the point: the polished
state becomes the new metadata assets). Name them
`screens/<screen>.<state>.png` and keep them out of the repo until the
Fastlane pass, then wire the best ones into `fastlane/metadata`.
