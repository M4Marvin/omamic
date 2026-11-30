// app-polish-audit.typ — compile: typst compile app-polish-audit.typ
// v3 redesign pass — captures from 1 Dec 2026, onboarding + orb + failure-matrix build.
#let accent = rgb("#1e8a4c")
#let ink = rgb("#132019")
#let soft = rgb("#55605a")

#set page(paper: "a4", margin: (x: 16mm, top: 18mm, bottom: 18mm), footer: context [
  #set text(size: 8pt, fill: soft)
  #line(length: 100%, stroke: 0.5pt + rgb("#e2e8e3"))
  #h(1fr) omamic — app polish audit #h(1fr) #counter(page).display("1 / 1", both: true)
])
#set text(font: "Noto Sans", size: 9.5pt, fill: ink)
#set par(justify: false, leading: 0.62em)
#set heading(numbering: none)

#show heading.where(level: 1): it => {
  set text(size: 16pt, weight: 700, fill: ink)
  v(14pt); block(it); v(2pt)
  line(length: 22mm, stroke: 2pt + accent)
  v(8pt)
}

#let slot(phone: true, label: "", source: "", img: none) = {
  let (w, h) = if phone { (46mm, 100mm) } else { (80mm, 45mm) }
  block(breakable: false, width: 100%)[
    #align(center)[
      #box(width: w, height: h, stroke: (paint: soft, dash: "dashed", thickness: 0.8pt), radius: 4pt, clip: true)[
        #if img != none [
          #image(img, height: h)
        ] else [
          #set text(size: 7pt, fill: soft)
          #align(center + horizon)[paste capture here]
        ]
      ]
    ]
    #v(3pt)
    #text(size: 8.5pt, weight: 700, fill: accent)[☐ ]
    #text(size: 8.5pt, weight: 600)[#label]
    #if source != "" { text(size: 7pt, fill: soft)[ — #source] }
  ]
}

#let check(txt) = par[
  #text(fill: accent, weight: 700)[☐ ] #txt
]

#let shots = "screens/"

= Global checks — every screen

#grid(columns: (1fr, 1fr), column-gutter: 14pt,
  check[Dark theme (primary) correct],
  check[Light theme correct],
  check[Dynamic type at XXL scale — nothing clips],
  check[Landscape usable; cutouts respected],
  check[TalkBack labels and focus order],
  check[Touch targets >= 48dp, thumb reach],
  check[Loading, empty, error states all designed],
  check[Haptics consistent],
  check[Status/nav bar edges match theme],
  check[Spanish strings read naturally],
)

= First launch

Source: `MainActivity`, `PermissionGate`, `DevicesApp`.

#columns(2, gutter: 6pt)[
  #slot(label: "Cold open — onboarding, no banner racing a dialog", source: "MainActivity", img: shots + "firstlaunch.cold-open.png")
  #slot(label: "Local network ask — only after Allow is tapped", source: "PermissionGate", img: shots + "firstlaunch.mic-ask.png")
  #slot(label: "Microphone ask — “while using the app”", source: "PermissionGate", img: shots + "permissions.mic-ask.png")
  #slot(label: "Notifications ask (Android 13+)", source: "PermissionGate", img: shots + "permissions.notifications-ask.png")
  #slot(label: "Mic permission denied — fix path", source: "PermissionGate")
  #slot(label: "Permanently denied — Settings deep-link", source: "PermissionGate")
  #slot(label: "Battery-optimization hint", source: "PermissionGate")
  #slot(label: "No computers yet — empty state", source: "NearbyDiscovery")
]

= Computers screen — discovery and pairing

Source: `ComputersScreen`, `NearbyDiscovery`, `AddComputer`, `ManualPairDialog`, `PairingCard`.

#columns(2, gutter: 6pt)[
  #slot(label: "One computer found — tap to pair", source: "NearbyDiscovery", img: shots + "computers.found.png")
  #slot(label: "Paired — connected, 4 ms · 0 drops", source: "pairing.rs / engine.rs", img: shots + "pairing.done.png")
  #slot(label: "Manual pair — address input", source: "ManualPairDialog")
  #slot(label: "Manual pair — unreachable host error", source: "ManualPairDialog")
  #slot(label: "Waiting for desktop approval (60 s)", source: "PairingCard")
  #slot(label: "Declined / timed out / revoked", source: "PairingCard")
  #slot(label: "Already paired — no duplicates", source: "ComputersScreen")
  #slot(label: "Discovery blocked (mDNS / Wi-Fi off)", source: "NearbyDiscovery")
]

= Connected — home

Source: `DeviceCard`, `MicHero`, `ListenCard`, `OmamicBars`, `StatusDot`, `SessionService`.

#columns(2, gutter: 6pt)[
  #slot(label: "Paired — connected, telemetry on the card", source: "pairing.rs / engine.rs", img: shots + "pairing.done.png")
  #slot(label: "Mic LIVE — timer, ring pulses with input level", source: "MicHero", img: shots + "home.mic-on.png")
  #slot(label: "Muted — dashed peach orb, tap to unmute", source: "MicHero", img: shots + "home.muted.png")
  #slot(label: "Monitor on — volume, sound-from", source: "ListenCard", img: shots + "home.listen-on.png")
  #slot(label: "Audio route sheet — cleaned sink names", source: "AudioChoiceSheet", img: shots + "home.audioroute-sheet.png")
  #slot(label: "Computer switcher sheet", source: "QuickSwitchSheet", img: shots + "computers.switcher-sheet.png")
  #slot(label: "Level meter — quiet speech", source: "OmamicSlider")
  #slot(label: "Level meter — loud speech", source: "OmamicSlider")
  #slot(label: "Bluetooth route change mid-session", source: "SessionService")
  #slot(label: "Screen off — audio still flowing", source: "SessionService")
  #slot(label: "Foreground notification (mic active)", source: "SessionService")
  #slot(label: "Notification mute action", source: "SessionService")
  #slot(label: "Lock screen controls", source: "SessionService")
  #slot(label: "Clean disconnect", source: "DeviceCard")
  #slot(label: "Reconnect after phone sleep", source: "SessionService")
]

= Failure states — every variant surfaced well

Each variant gets a designed surface: banner, dialog or inline — never a raw
string, never a silent stop. Source: `Failures.kt` over
`crates/phone/src/failure.rs`.

#table(
  columns: (auto, 1fr, auto),
  inset: (y: 4pt, x: 5pt),
  stroke: (bottom: 0.5pt + rgb("#e2e8e3")),
  table.header([*Failure*], [*How it should read*], [*done*]),
  table.hline(stroke: 1pt + ink),
  [Cancelled], [quiet dismissal, no alarm], [☐],
  [ConnectTimeout], [banner + retry], [☐],
  [ControlTimeout], [banner + retry], [☐],
  [AudioDiscontinuity], [subtle notice, self-heals], [☐],
  [ConnectionLost], [banner + auto-retry], [☐],
  [Revoked], [“removed on the computer” + unpair], [☐],
  [Moved], [explains the network moved], [☐],
  [Refused], [says *why*, per direction], [☐],
  [UnexpectedReply], [generic retry, no internals], [☐],
  [ProtocolMismatch], [“update the desktop app”], [☐],
  [IdentityChanged], [re-pairing required, explained], [☐],
  [InUse], [names the owner, takeover policy], [☐],
  [OutputsChanged], [notice, offers re-route], [☐],
  [NotConnected], [blocks acting while offline], [☐],
  [AudioUnavailable], [points at the route fix], [☐],
  [AudioDeviceDisconnected], [says which device vanished], [☐],
  [RouteDisconnected], [notice + retry], [☐],
  [PairingUnavailable], [per-case pairing copy], [☐],
  [PairingDeclined], [per-case pairing copy], [☐],
  [PairingFull], [per-case pairing copy], [☐],
  [PromptUnavailable], [“look at the computer”], [☐],
  [Internal], [honest "something broke" + diagnostics], [☐],
)

Captured failure examples from tonight's pass (airplane mode, desktop down,
recovery after airplane off):

#columns(2, gutter: 6pt)[
  #slot(label: "Airplane mode — No Wi-Fi at once, controls dimmed", source: "captured", img: shots + "failure.airplane.png")
  #slot(label: "Desktop service stopped — honest Connecting…", source: "captured", img: shots + "failure.not-connected.png")
  #slot(label: "Recovered — LIVE again after Wi-Fi back", source: "captured", img: shots + "home.reconnected.png")
]

= Settings

Source: `SettingsScreen`, `SectionCard`, `VoiceControls`, `update.rs`, `SessionUi`.

#columns(2, gutter: 6pt)[
  #slot(label: "Settings — input + processing", source: "SettingsScreen", img: shots + "settings.main.png")
  #slot(label: "Processing — suppression, auto gain, noise gate", source: "VoiceControls", img: shots + "settings.voice.png")
  #slot(label: "Equalizer + reset", source: "VoiceControls", img: shots + "settings.eq.png")
  #slot(label: "Auto-pair on trusted Wi-Fi", source: "SettingsScreen", img: shots + "settings.eq.png")
  #slot(label: "About — version, source code", source: "SettingsScreen", img: shots + "settings.about.png")
  #slot(label: "Diagnostics — full report + copy", source: "SessionUi", img: shots + "settings.diagnostics.png")
  #slot(label: "Suppression applies live while connected", source: "VoiceControls")
  #slot(label: "Update: up to date", source: "update.rs")
  #slot(label: "Update available -> download -> restart", source: "update.rs")
  #slot(label: "Settings survive process death", source: "Preferences")
]

= USB tethering

Source: `UsbTether`, `UsbMdns`, `UsbRoutes`.

#columns(2, gutter: 6pt)[
  #slot(label: "Plugged in — computer appears via USB", source: "UsbTether")
  #slot(label: "Unplugged — clean notice, no hang", source: "UsbRoutes")
  #slot(label: "Wi-Fi -> USB -> Wi-Fi without re-pairing", source: "UsbRoutes")
  #slot(label: "Reverse tether, Wi-Fi off", source: "UsbTether")
]

= Desktop mirrors

#columns(2, gutter: 6pt)[
  #slot(phone: false, label: "First-run welcome notification — once", source: "notification.rs")
  #slot(phone: false, label: "omamic doctor on a fresh pacman install", source: "doctor.rs")
  #slot(phone: false, label: "Virtual mic appears on session start", source: "server.rs")
  #slot(phone: false, label: "Desktop pairing approval dialog (60 s)", source: "pairing.rs")
]

= System abuse tests

#columns(2, gutter: 6pt)[
  #slot(phone: false, label: "Airplane mode mid-session -> recover", source: "")
  #slot(phone: false, label: "Network switch mid-session (2.4/5 GHz, guest)", source: "")
  #slot(phone: false, label: "Call app takes the mic, releases — recovery", source: "")
  #slot(phone: false, label: "Process death: service keeps audio, relaunch reattaches", source: "")
  #slot(phone: false, label: "Two phones, one computer — InUse copy", source: "")
  #slot(phone: false, label: "Reboot: pairing + settings survive", source: "")
]

#v(8pt)
#line(length: 100%, stroke: 0.5pt + rgb("#e2e8e3"))
#v(4pt)
#text(size: 8.5pt, fill: soft)[
  When a row is done, name the capture `screens/<screen>.<state>.png` and
  re-run `typst compile docs/app-polish-audit.typ` — filled boxes replace
  dashed ones. The finished captures are the new Fastlane metadata assets;
  the Litz-era screenshots retire with this document.
]
