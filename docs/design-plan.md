# omamic — UI/UX redesign plan

*For design review. Everything below is a proposal; the "Open questions for the designer" section at the end lists the decisions we most want your read on.*

> **STATUS — v2 adopted and implemented.** The expert-designer review (v2, final) ruled on every
> open question: dark-only v1 (Latte deferred), orb always start/stop only with a dedicated mute
> pill in a locked 52 dp slot, quick-switch sheet as a first-class interaction, peach = muted,
> sky = in-flight, grouped mono pairing code, gradient launcher mark on crust, zero-shift Home
> zones, and the five release gates in §7 of the review.
>
> Landed: `Theme.kt`/`Type.kt`/shapes (dark-only Mocha), 19 drawn icons (`design/icons/` →
> `to-drawables.mjs` → `res/drawable/ic_*.xml`), the DevicesUi split into
> `DevicesApp`/`HomeScreen`/`ComputersScreen`/`SettingsScreen`, the Home rebuild (switcher card +
> quick-switch sheet, 176 dp Canvas hero orb with draw-phase level glow, locked mute pill slot,
> sky-accented Listen card), Settings/diagnostics in mono, the pairing-code moment, the quiet
> mantle donation strip, the notification (state-first title, mono address, drawn action icons,
> lavender accent), and the gradient launcher. Gates: assembleFossDebug green, host JVM tests
> 24/26 (the 2 pre-existing Windows-host failures), contrast audit all-pass
> (`scripts/contrast-audit.mjs`), redesign live on device (offline / connecting states verified;
> orb state derivation fixed to honour requested-but-not-running = pending and mute-before-stream).
>
> Remaining when the device is free: the rest of the state walkthrough on the phone
> (mute = peach dashed orb, live = mauve ring + level glow, quick-switch sheet, Computers,
> Settings + diagnostics, notification shade), the worst-case viewport + dark-room checks,
> the device-gate recomposition/churn probe, and a TalkBack pass.

---

## 1. The product, the moment, the job

omamic turns an Android phone into a wireless microphone for a desktop (and the reverse: the phone becomes a listener). It is used **live** — while streaming, presenting, teaching, gaming. Sessions run long. The phone is often held one-handed, in a dark room, at a distance, while the user's attention is mostly somewhere else.

The UI has three jobs, in order:

1. **Tell the truth at a glance.** Am I on air? Am I muted? Is the computer connected? — readable from one metre away, in peripheral vision, in the dark.
2. **Make the hero decision effortless.** Starting/stopping the microphone is the product. One control, huge, unambiguous.
3. **Stay out of the way.** Everything else (settings, diagnostics, pairing) is calm, quiet, and one level down.

The emotional register: **a well-made instrument.** Confident, calm, precise. Not a toy, not a dashboard, not a dev tool.

### What is wrong with the current design

- Two switch rows ("Microphone", "Listen") — the product's entire reason to exist is visually identical to a settings toggle.
- Connection state is a text line inside a green card; healthy/connected/offline have the same visual weight.
- No hierarchy of surfaces: three different card treatments on one screen, no elevation story.
- Generic Material look: no identity, no relation to the brand mark (five animated bars), no typographic voice.
- Diagnostics are dense text rows; machine data (codes, ms, kHz, dB) is set in the same face as human words.

---

## 2. Design principles

1. **State is the interface.** Colour and shape carry state; text only confirms it. A glance, not a read.
2. **One hero per screen.** The microphone is the biggest thing on Home. Everything else is quieter than it.
3. **The computer is the other half.** Connection gets a first-class card with its own telemetry, not a status footnote.
4. **Machine data speaks mono.** Codes, IPs, milliseconds, sample rates, decibels: always monospace. Human words: never.
5. **Calm by default, alive when live.** Nothing moves unless audio is moving. When it is, the movement is the audio's.
6. **Every colour has a job.** The palette is a token system mapped to meaning (below), never decoration.

---

## 3. Colour — Catppuccin Mocha as a token system

The user chose **Catppuccin Mocha** as the main theme. It maps onto Material 3 roles like this (this is already implemented as code on a branch-in-progress, so the numbers are real, not aspirational):

### Surfaces — the stage

| Token | Hex | Role |
|---|---|---|
| `crust` | `#11111B` | Deepest layer: status bar, on-accent text, wells |
| `mantle` | `#181825` | Insets, space between cards, sheet scrims' underlay |
| `base` | `#1E1E2E` | Screen background |
| `surfaceContainer` | `#262637` | Resting cards |
| `surfaceContainerHigh` | `#2C2C3F` | Hover/pressed cards |
| `surface0` | `#313244` | Elevated cards, sheet containers, text fields |
| `surface1` / `surface2` | `#45475A` / `#585B70` | Hairlines (`outlineVariant`) / strong borders (`outline`) |

### Text — three voices

| Token | Hex | Role |
|---|---|---|
| `text` | `#CDD6F4` | Primary words, on dark |
| `subtext0` | `#A6ADC8` | Secondary words, values, hints |
| `crust` | `#11111B` | Words on accent fills |

### Accents — each with exactly one job

| Token | Hex | Job | Where |
|---|---|---|---|
| **Lavender** | `#B4BEFE` | *Interactive.* Buttons, links, active controls, focus | Primary role |
| **Mauve** | `#CBA6F7` | *The microphone is live.* The signature colour of being on air | Hero orb, live dot, mic telemetry |
| **Green** | `#A6E3A1` | *Connected & healthy* | Status dot, success notices |
| **Sky** | `#89DCEB` | *In progress / connecting / in use by another* | Connecting states |
| **Peach** | `#FAB387` | *Warning* — degraded but working | Hints like "not answering", boost hints |
| **Red** | `#F38BA8` | *Error, destructive* | Errors, "forget", revoked |

Rules:
- Accent ink never sits on `base` at body sizes without meeting 4.5:1 (all six do on `base`/`surface0`).
- Mauve and Lavender are cousins; they must never both be "buttons" on the same screen. Lavender is always the interactive one; Mauve is always the *state* one.
- A **Latte (light)** scheme ships in parallel, same token mapping (lavender `#7300D0`, mauve `#8839EF`, green `#40A02B`, …) so system-light users get a real theme, not a white flash. *(See open question 5.)*

---

## 4. Typography — two voices, one scale

System sans (SF/Roboto) for people; monospace for machines. No bundled font in v1 — the identity comes from weight, tracking, and the mono rule.

| Style | Size/weight | Voice | Used for |
|---|---|---|---|
| `headlineSmall` | 24 sp / 600 / −0.3 | Screen titles | "omamic", "Settings" |
| `titleLarge` | 20 sp / 600 / −0.2 | Section leads | Computer name, "Your computers" |
| `titleMedium` | 16 sp / 600 / +0.1 | Row titles | "Noise suppression" |
| `bodyLarge` | 16 sp / 400 | Row bodies | Control descriptions |
| `bodyMedium` | 14 sp / 400 | Support | Hints, values |
| `bodySmall` | 12 sp / 400 | Whispers | Legalese, sheet footnotes |
| `labelLarge` | 14 sp / 600 / +0.1 | Actions | Buttons, "Show" |
| `labelSmall` | 11 sp / 500 / +0.5 | Micro-labels, uppercase | "LATENCY", "SAMPLE" |
| **mono** (custom) | 14–34 sp / 500 | **The machine** | Pairing code, IP, rtt, kHz, dB, drops |

The pairing code is the mono voice at its loudest: 34 sp monospace, +6 sp tracking — reads like a code, feels secure.

---

## 5. Layout, shape, elevation

- **Grid:** 4 dp base unit. Screen margins 20 dp; max content width 600 dp; 16 dp between cards; 20 dp inside cards; 12–14 dp inside rows.
- **Radii:** one system, five steps — 8 / 10 / 16 / 22 / **28**. Cards are 22; the hero control is a circle; sheets take the M3 top-radius. Radii echo the icon DNA (squircle) — the whole app shares one corner signature.
- **Elevation, told with tone, not shadow:** the app is *layered colour*, not drop shadows. `base → surfaceContainer → surface0` is the entire depth model. Shadows only on sheets/dialogs (platform default).
- **One-hand reach:** the hero control sits in the vertical middle of Home, dead centre of thumb arc; destructive actions ("Forget") stay top-right, far from it.

### Home, sketched

```
┌─────────────────────────────────┐
│ omamic                     ⚙    │   headlineSmall + icon button
│                                 │
│ ┌─────────────────────────────┐ │
│ │ ▂▄▆▂▄  DESKTOP-HD9HF5Q      │ │   status card, surfaceContainer
│ │ ● Connected · Wi‑Fi         │ │   green dot + bodyMedium
│ │ 4 ms · 48 kHz · 0 drops     │ │   mono voice, subtext0
│ └─────────────────────────────┘ │
│                                 │
│          ╭───────────╮          │
│         (     ◠      )          │   hero: 176 dp mic orb, surface0,
│         (   ⟋  │  ⟍   )         │   mauve ring when live, level ring
│          ╰───────────╯          │   tracks the input level
│        ● LIVE — 12:04           │   mauve, mono, pulsing dot
│         Tap to stop             │   bodyMedium, subtext0
│                                 │
│ ┌─────────────────────────────┐ │
│ │ 🎧 Listen            [ ◯ ]  │ │   row card, off
│ └─────────────────────────────┘ │
│ ┌─────────────────────────────┐ │
│ │ Mute (mic)           [ ● ]  │ │   appears only while mic is live
│ └─────────────────────────────┘ │
└─────────────────────────────────┘
```

---

## 6. Screen-by-screen

### Home — the one screen that matters

States of the status card (each is a *colour + dot + one line + zero-or-one action*):

| State | Dot / accent | Line | Action |
|---|---|---|---|
| Connected (Wi-Fi) | Green | "Connected" | — |
| Connected (USB) | Green | "Connected over USB" | — |
| Reconnecting (quiet) | Sky, breathing | "Reconnecting" | — (no chase; app is backgrounded) |
| Connecting | Sky | "Connecting…" | — |
| Offline | Outline grey | "Offline" + hint ("connects on its own when…") | — |
| Not answering | Peach | "Found on your network, but not answering" | "Try again" |
| Revoked | Red | "This computer no longer trusts this phone" | "Pair again" |
| In use | Sky | "In use by ⟨owner⟩" | takeover on next toggle |

The hero orb: the single source of truth for the microphone.
- Off: surface0 disc, lavender mic glyph, subtext0 label "Tap to start".
- Live: the disc keeps its dark tone, a **mauve ring** appears, a thin ring tracks input level in real time (the level feed already exists as `microphoneLevel()`), label "● LIVE — 12:04" in mono.
- Muted: ring goes dashed → solid grey; mic glyph gains a slash; label "MUTED" in peach. Unmute is always one tap away on the orb itself.
- Busy/pending: ring holds, no motion, 38% alpha on glyph — instant feedback without lying.
- In use by another phone: orb shows Sky with an override prompt on press ("Take over?").

"Listen" is a row card that, when on, expands to Volume (slider with live mono % readout) and "Sound from" (output picker). Mute is a slim row under the orb, only present while the mic can be muted.

Empty state (no computers yet): one calm column — headline "Add your computer", two-line body, then the Nearby list; the five-bar brand mark animates quietly above while discovering.

Pairing: the code moment gets the mono treatment — big, centred, no other content competes; the brand bars animate above in Lavender.

### Computers

List of saved computers with the same status dots; the active one tagged "Using now". Nearby computers appear as tappable cards with a "Tap to pair" subline; incompatible ones are visually retired (reduced alpha, update hint, no affordance).

### Settings

Grouped section cards (Mantle gaps between, `surfaceContainer` fills, `labelSmall` uppercase Lavender headers):
**Phone microphone** (recording mode) · **Voice processing** (suppression / auto level / sensitivity with live level track / 3-band EQ — every value in mono) · **Pairing** (trusted network toggle) · **About** (version, source, support, diagnostics).

Diagnostics: same data, new voice — section titles in `labelSmall` uppercase, labels subtext0, **values right-aligned mono**; "Copy report" as a full-width tonal button.

### Sheets & dialogs

Bottom sheets (`surface0`, drag handle, title + close icon — replacing the current text "Close" buttons), radio rows with real selected-state checkmarks in Lavender, 48 dp minimum targets. Dialogs: crust-on-surface0, destructive actions in Red, titles in `titleLarge`.

### Notification

Rebuilt: "omamic · Streaming" title with the state word up front (Reconnecting/Streaming/Connected), monospace device address in the body, action buttons with drawn icons (Stop, Mute microphone), the five-bar mark as the small icon. Colours follow the palette (Lavender accent colour on the notification).

### Launcher icon & splash

Adaptive icon: **five rounded bars** (the brand mark) in Lavender on `base` `#1E1E2E`, generous padding for the mask crop; monochrome slot in white. Splash: same mark, same colours, on `base` (dark) / Latte `base` (light). The five bars become the whole brand system: notification, launcher, splash, pairing.

---

## 7. Iconography — drawn, not stocked

Icons come from a custom set (the `draw-icons` pipeline): one DNA, drawn as functions of the product.

- **DNA:** outline style, 1.5 stroke on a 24 grid, **squircle corners, round caps & joins**, 45° angle system, low detail. Soft like the palette; sits quietly beside 14 sp text.
- **Sizes:** 20 dp (in-row) and 24 dp (buttons); drawn and linted for exactly these sizes.

Inventory (name — metaphor — used for):

| Icon | Metaphor | Used for |
|---|---|---|
| `mic` | Studio microphone capsule | Microphone direction, hero orb |
| `mic-off` | mic + slash | Muted state |
| `headphones` | Over-ear headphones | Listen direction |
| `monitor` | Desktop display | Computer / connection card |
| `gear` | Gear | Settings |
| `activity` | Pulse line | Diagnostics |
| `refresh` | Circular arrows | Refresh / try again |
| `check` | Checkmark | Selected rows |
| `x` | Cross | Close sheets |
| `chevron-right` | Disclosure chevron | Navigable rows |
| `ellipsis` | Three dots | "More" menu |
| `copy` | Two sheets | Copy report |
| `usb` | USB plug | USB-tether hints |
| `wifi` | Waves | Link type |
| `alert` | Triangle + ! | Warnings |
| `shield` | Shield | Trusted network |
| `sliders` | Three faders | Voice processing / EQ |
| `volume` | Speaker + waves | Volume row |
| `plus` | Plus | Add computer |
| `moon`? / `sun`? | — | *(only if light-theme toggle ships — see Q5)* |

---

## 8. Motion — alive only when it should be

| What | Spec |
|---|---|
| State changes (dot, colour, text) | Crossfade 150 ms, standard easing |
| Card / row presence (expand when toggled) | 250 ms, `FastOutSlowIn`, height + fade |
| Live dot | 2 s breathe (alpha 0.6→1) — **only** while live |
| Level ring | Driven by the audio level feed per frame (draw-phase, no recomposition) |
| Sheets/dialogs | Platform M3 defaults |
| Brand bars | The existing 5-bar animation, in pairing/empty states only |

**Performance guardrail (hard):** the refactor that just landed removed a recomposition storm; motion must not reintroduce one. Everything that animates continuously animates in the **draw phase** (`graphicsLayer`/Canvas with a `State<Float>` read), never by invalidating composition. No infinite animations run while a session is live except the level ring and the live dot — both cheap, both in `drawBehind`.

---

## 9. Accessibility & ergonomics

- All body-size accent pairs on their real backgrounds meet 4.5:1; large text 3:1. (Verified per token in review.)
- 48 dp minimum touch targets on every toggle, including the orb (it is 176 dp).
- Rows keep their `toggleable`/`selectable` semantics and content descriptions; the orb announces "Microphone: live/muted/off" state changes.
- State is never colour alone: dot + word + icon all shift together (muted = slash + word + grey).
- Mono voice doubles as a disambiguator: codes/addresses can't be confused with prose at any size.
- Both themes ship with the same token roles, so no state depends on dark alone.

---

## 10. What changes, what cannot

**Changes:** theme tokens, typography, shapes, all screens' layout & hierarchy, all components' look, icon set, notification, launcher/splash assets, motion. Code-wise: presentation-only; **no event, state, string, or locale changes** (en/es strings stay byte-identical — copy is already excellent).

**Cannot change (by design):** information architecture (Home/Computers/Settings), the state machine behind the screens, the wording, the five-bar brand mark's identity (it only gets refined geometry and new colours).

---

## 11. Open questions for the designer

1. **Hero control shape.** Circle orb (recommended — icon-like, iconic, thumb-native) vs full-width capsule with inline waveform vs restyled row switch (conservative). Our mock-ups lean orb.
2. **Mute placement.** Slim row under the orb (proposed) vs a secondary ring/tap-state on the orb itself (faster, but two gestures on one control) vs in-line with the status card.
3. **Telemetry on Home.** Mono stat chips (4 ms · 48 kHz · 0 drops) always on the status card when connected (proposed), or only in diagnostics?
4. **Dual-live state.** When both mic and listen run, does the orb split (half mauve ring / half sky), or does Listen get its own mini-hero?
5. **Latte (light).** Ship both themes v1 (proposed — it's already tokenised) or dark-only v1 and light later?
6. **Pairing code.** Pure mono type (proposed) vs boxed digits (each digit in its own cell — more "enter this code", but heavier)?
7. **In-use / takeover.** How loud? Proposed: sky orb + confirmation on press. Alternative: full takeover card replacing the orb.
8. **The ad/donation slot** (foss flavour). Integrated as a quiet mantle strip (proposed) or dismissed entirely from the visual system (left as-is)?
9. **Launcher mark.** Lavender bars on `base` (proposed, understated) vs Mauve-to-Lavender gradient bars on `crust` (louder, more store-presence).
10. **How alive is "live"?** Level ring + breathing dot only (proposed) vs the whole status card's hairline shifting hue with level (ambient, riskier).

---

## 12. Verification plan (how we'll know it's impeccable)

- Screenshot matrix on device: every Home state × dark/light, Computers, Settings (expanded diagnostics), pairing, sheets, notification.
- Contrast audit per token pair (scripted, not eyeballed).
- Recomposition counter stays flat while idle-connected (the §1.3 probe) — motion must not regress the refactor.
- One-handed reach check: hero orb and Listen reachable without stretching (thumb-arc overlay on screenshots).
- Screen-reader walkthrough: every state announced correctly without vision.
