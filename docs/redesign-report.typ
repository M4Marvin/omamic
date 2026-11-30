// redesign-report.typ — what came back from the v3 UI redesign. Compile:
// typst compile redesign-report.typ
#let accent = rgb("#CBA6F7") // mauve
#let ok = rgb("#A6E3A1")
#let warn = rgb("#FAB387")
#let ink = rgb("#CDD6F4")
#let base = rgb("#1E1E2E")
#let mantle = rgb("#181825")
#let soft = rgb("#A6ADC8")

#set page(paper: "a4", margin: (x: 16mm, top: 16mm, bottom: 16mm),
  fill: rgb("#ffffff"),
  footer: context [
    #set text(size: 8pt, fill: soft)
    #line(length: 100%, stroke: 0.5pt + rgb("#e6e6ee"))
    #h(1fr) omamic — v3 UI redesign, implementation report #h(1fr) #counter(page).display("1 / 1", both: true)
  ])
#set text(font: "Noto Sans", size: 9.5pt, fill: rgb("#1a1a2e"))
#set par(leading: 0.62em)
#set heading(numbering: none)

#show heading.where(level: 1): it => {
  set text(size: 15pt, weight: 700, fill: rgb("#1a1a2e"))
  v(12pt); block(it); v(2pt)
  line(length: 22mm, stroke: 2pt + accent)
  v(8pt)
}

#let shots = "screens/"

#let cap(label, img) = block(breakable: false)[
  #align(center)[
    #box(height: 62mm, clip: true, radius: 3pt)[
      #image(shots + img, height: 62mm)
    ]
  ]
  #v(2pt)
  #text(size: 8pt, weight: 600, fill: soft)[#label]
]

#let pass(txt) = par[#text(fill: ok, weight: 700)[✓ ] #txt]
#let part(txt) = par[#text(fill: warn, weight: 700)[◐ ] #txt]

= v3 redesign — implemented

Shipped on this machine (`beast`), verified live on the phone (Nothing Phone A059P,
Android 17 / API 37, debug build) on 1 Dec 2026. The Rust engine is untouched; every
change is in the Compose shell plus one deferred permission gate. `HomeScreen.kt`
(899 lines) was split into `DeviceCard` / `MicHero` / `ListenCard` / shared components
— net −500 lines. Unit tests: 30/31 green (`NearbyUpdatesTest` flaked identically
before the redesign; unrelated).

== Design system

#columns(2, gutter: 10pt)[
  #pass[Catppuccin Mocha tokens enforced: Base `#1E1E2E` edge-to-edge, Mantle `#181825` sheets, `#242436` cards, Surface0 `#313244` hairline borders, no drop shadows]
  #pass[All telemetry in monospace with `fontFeatureSettings = "tnum"`: ms, kHz, drops, `00:08`, %, dB, IP:port]
  #pass[Active border: Mauve at 35% (ListenCard on-state)]
  #pass[Section headers 11 sp, uppercase, 1 sp tracking, Subtext0]
]

== Anti-slop deletions — all seven

#columns(2, gutter: 10pt)[
  #pass["Paired with" banner → 2 s auto-dismissing snackbar]
  #pass[MutePill deleted; the orb is the only mic control]
  #pass[Stacked `…`/`v` icons → single chevron]
  #pass["Close" buttons removed from both sheets]
  #pass[Cyan left-edge bar removed from ListenCard]
  #pass[All three Material Sliders → `OmamicSlider`]
  #pass[Sheet titles fit one line at default and large scales]
]

#columns(2, gutter: 8pt)[
  #cap("LIVE orb — timer, Stop mic, telemetry on the card", "home.mic-on.png")
  #cap("MUTED — dashed peach ring, tap to unmute", "home.muted.png")
]

#columns(2, gutter: 8pt)[
  #cap("Monitor on — volume slider, source row, hairline divider", "home.listen-on.png")
  #cap("Route sheet — `GB206 (HDMI)` with `GO27QDOLD280` as the quiet second line", "home.audioroute-sheet.png")
]

#columns(2, gutter: 8pt)[
  #cap("Switcher sheet — mono endpoint, per-row forget menu, footer Add computer", "computers.switcher-sheet.png")
  #cap("Cold open — onboarding; no banner behind a dialog", "firstlaunch.cold-open.png")
]

= Failure matrix — every variant has a designed surface

`Failures.kt` grew a typed dispatch: `FailureSurface(text, kind, action)` over
*hidden / banner / toast / dialog / inline* and *retry / retry-now / unpair /
re-pair / take-over / switch / copy-logs*. The shell renders banners inline with
their action, toasts as themed snackbars, dialogs with confirm/dismiss. Raw
engine strings never reach the screen; `Internal`'s `detail` flows only into the
diagnostics report.

Two variants your table omitted, added per your decisions:

#columns(2, gutter: 10pt)[
  #pass[`ComputerRefused { reason }` — banner + retry, existing per-reason copy kept (`UNAUTHORIZED` reuses the Revoked copy with the host name)]
  #pass[`Internal { detail }` — banner "Something went wrong internally." + Copy logs; detail lives in the diagnostics report only]
]

#columns(2, gutter: 8pt)[
  #cap("Airplane mode — No Wi-Fi at once, controls dimmed", "failure.airplane.png")
  #cap("Desktop stopped — honest Connecting…, orb waits, Monitor sleeps", "failure.not-connected.png")
]

== No Wi-Fi precedence — a bug your spec caught

First on-device airplane-mode run still showed *Connecting…*: the engine keeps a
stale session for seconds, and the card's `connecting` branch outranked the
`ConnectivityManager` override. Fixed: the watcher (Wi-Fi / ethernet / USB-tether
transports, any-match) now outranks everything except a live USB link — airplane
mode reads *No Wi-Fi* immediately and dims the mic and Monitor controls, never
pretending to connect. Captured above, left.

= Onboarding and permissions

The core's own discovery effect used to fire the system dialog on cold open —
that was the banner-behind-dialog race. The ask is now deferred: the onboarding
button is the only path to the dialog, discovery starts on the grant, and a
denial shows the inline warning with *Open Settings* on the onboarding screen
itself. Devices below API 37 have no local-network gate and skip onboarding
entirely (unchanged behavior).

#columns(2, gutter: 8pt)[
  #cap("Local network ask — only after Allow is tapped", "firstlaunch.mic-ask.png")
  #cap("Mic ask → notifications ask, both captured live", "permissions.mic-ask.png")
]

= Settings

INPUT / PROCESSING / PAIRING / ABOUT sections, hairline borders, internal
dividers. Mic source, Noise suppression (RNNoise · DeepFilterNet · Off), Auto
gain, Noise gate (threshold meter drawn by the same slider), Equalizer with a
*Reset* action and three bipolar `OmamicSlider` rows that fill from the 0 dB
centre outward with a haptic detent. Diagnostics is the two-column monospace
report with instant *Copied to clipboard* feedback.

#columns(2, gutter: 8pt)[
  #cap("Input + processing", "settings.main.png")
  #cap("Equalizer + reset, pairing, about", "settings.eq.png")
]

#columns(2, gutter: 8pt)[
  #cap("About section", "settings.about.png")
  #cap("Diagnostics — two-column mono, Copy report", "settings.diagnostics.png")
]

= OmamicSlider

4 dp track, rounded ends, inactive Surface0 / active Mauve; 16 dp solid thumb
with a 2 dp Base edge; 48 dp touch target. Bipolar mode fills from the centre
with a `2 × 10 dp` centre tick and a gentle snap plus haptic at 0 dB. An optional
level read draws the live input under the value (open past the threshold, closed
before it) — the old threshold meter survives inside the new control.

= Open items and honest gaps

#part[XXL font-scale pass and 48 dp audit are pending manual device checks (by design, not automated this pass)]
#part[Spanish (`values-es`) intentionally left behind: dead keys removed, `Internal` arg-count fixed; remaining new copy is English-only until a translation pass]
#part[The phone currently runs the debug build (release was uninstalled for the fresh-flow captures); restoring the release build costs one uninstall]
#part[Take-over from the InUse banner takes over the mic unless Listen was already driving — heuristic, not remembered intent]
#part[`NearbyUpdatesTest` fails on this machine identically before and after the redesign (Robolectric NSD shadow), untouched]

= State of the phone at hand-back

Paired to `beast` over Wi-Fi, telemetry healthy, the redesign build installed,
mic stopped, desktop service back on its normal systemd unit (pairing itself was
performed once with a temporary `--trusted` agent run, then restored).
