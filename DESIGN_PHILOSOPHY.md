# `omamic` Design Philosophy

`omamic` is a **precision hardware audio bridge** in your pocket—not a settings app, not a SaaS dashboard, and not a generic Material form.

It spends 95% of its life sitting on a desk next to your keyboard while you are in a call, recording, or dictating. Every visual, spatial, and interaction decision is engineered for **desk-stand glanceability**, **zero-look thumb ergonomics**, and **honest real-time telemetry**, inspired by the industrial discipline of **Braun, Teenage Engineering, Nothing, and RME** rendered through **Omarchy** themes.

---

## 1. Core Principles

### 1. Instrument First, Settings Never
The Main Console is a **zero-scroll live instrument**. At default scaling, everything you need during a session fits in a single viewport—both in portrait and in landscape desk-stand mode. From two feet away, you should be able to tell in a split second whether your microphone is **LIVE**, **MUTED**, or **OFF**, whether **PC Audio** is **LISTENING**, and hit mute with your thumb without looking.

### 2. The 2-Channel Audio Bridge
`omamic` is a bidirectional bridge between your phone and your computer. The console reflects that reality directly through two self-contained, first-class channel modules:
* **Microphone** (phone → PC): Outgoing voice, live rolling level scope, elapsed session timer, voice processing strip, and dominant mute/stop deck.
* **PC Audio** (PC → phone): Incoming desktop audio, output source strip, pre-adjustable volume fader with a `100%` haptic detent, and dedicated listen/stop pad.

Both channels operate **independently or simultaneously**. Portrait allocates a balanced **60 / 40** split (`Microphone` / `PC Audio`); Landscape flips cleanly into a **50 / 50** tabletop mixing desk.

### 3. Hardware Illumination Polarity (OFF = Unlit, ON = Lit)
Physical studio gear never glows bright green when it is turned off. Neither does `omamic`:
* **OFF:** Calm, unlit, elevated neutral pads. Nothing screams for attention at rest.
* **Microphone LIVE:** Owns the **single solid `accent.primary` block** in the viewport. Unmistakable privacy presence.
* **Microphone MUTED:** Flips instantly to a recessed surface with a **`2 dp` `status.danger` ring**. Impossible to confuse with LIVE in peripheral vision.
* **PC Audio LISTENING:** Uses a distinct **tinted-outline polarity** (`accent.subtle` fill + `2 dp` `accent.primary` border) so both channels feel equally physical while remaining visually distinct at a glance.

### 4. Strict Engine Truth (Zero Phantom UI)
Every meter bar, dBFS readout, latency figure, denoiser mode, and audio source maps **1:1** to real `PhoneEngine` / `SessionController` state.
* No fake waveforms or decorative animations.
* No unwired sliders or placeholder toggles.
* Real-time audio levels are read in the **60 fps draw phase** via state lambdas—zero Compose recomposition churn per audio frame.

### 5. 1:1 Sheet Ownership & Plain Language
No nested settings trees and no telecom jargon (`TX` / `RX`) on the main console. Every tappable surface on the console owns one focused operational sheet that slides up over the live console without interrupting audio:
* **Host Capsule** → `Hosts & Pairing` (trusted computers, mDNS discovery, inline IP/Port, oversized `TOFU` verification)
* **Microphone Config Row** → `Microphone & Voice` (inline meter, neural denoiser, high-pass/gate/auto-gain, framed 3-band EQ, mic input mode)
* **PC Audio Source Row** → `PC Audio Output` (desktop PipeWire/WASAPI endpoints, active link details)
* **Control Center / Telemetry Footer** → `Control Center` (25 Omarchy themes, desk behavior, single-line live diagnostics)

---

## 2. Visual Grammar

### Typography: Two Voices, Zero Mixing
Every string in `omamic` has a strict typographic role, with `FontSynthesis.None` and optical line-height centering enforced globally:
* **Satoshi (`sans`)** — Human-facing UI hierarchy: channel headings (`Microphone`, `PC Audio`), sheet titles, body copy, descriptions, and action labels.
* **OpenMono Kinky Nerd (`mono`)** — Structured, numeric, and system-facing telemetry: hero dBFS readouts (`-42.7`), session timers (`00:04:12`), RTT/sample-rate/drops, volume percentages, 6-digit TOFU codes (`093 · 977`), IP:port endpoints, ALSA/PipeWire device IDs, status pills, and uppercase section eyebrows.

Never mix `Satoshi` and `OpenMono` inside a single button or segmented tab. All bundled `OpenMono` weights are glyph-subsetted to keep the APK lean while preserving exact `600`-unit fixed pitch so ticking numbers never jitter horizontally.

### Color & Surface Architecture: 25 Omarchy Themes
`omamic` ships with **25 registered Omarchy themes** spanning dark (`osaka-jade` reference), light (`flexoki-light`), and pure monochrome (`vantablack`, `white`).
* **Zero hardcoded colors** in UI or component code—every pixel binds to semantic `ThemeColors` (`bg.*`, `fg.*`, `border.*`, `accent.*`, `status.*`, `state.*`).
* **Zero theme-name branching** (`if (theme == ...)` is forbidden).
* **Three clear surface tiers on every card:**
  1. **Recessed (`bg.surfaceSubtle`):** Live signal wells (rolling mic scope, EQ graph, diagnostics readout).
  2. **Flush (`bg.surface` + `1 dp` `border.subtle` hairline):** Tappable config and source rows.
  3. **Tactile (`bg.surfaceElevated` / `accent.*`):** Physical transport pads and hardware controls.

### Iconography & Motion
* **Icons:** Unified **Phosphor (`regular`)** stroke language compiled to static Compose `ImageVector` code (`OmamicIcons`)—zero runtime SVG parsing, zero Material Icons mismatch, zero emoji as UI icons.
* **Motion:** Crisp, damped, instrument-grade transitions (`instant = 80 ms`, `fast = 150 ms`, `normal = 220 ms`). Zero bouncy `spring()` overshoot, zero parallax, zero gradient shimmer loaders.
* **Haptics:** Physical confirmation where hardware would click—distinct tap on `LIVE ↔ MUTED`, subtle notch detent when crossing `0.0 dB` or `100%` on a `PrecisionFader`, and confirmation pulse on pairing lock.

---

## 3. Non-Negotiable Anti-Patterns

Every pull request and release build is statically audited against these rules (must return **0 violations**):

| Forbidden Pattern | Why |
|---|---|
| Raw `Color(0x...)` or `#RRGGBB` in UI/components | Breaks 25-theme semantic fidelity |
| Raw `.dp` / `.sp` magic numbers outside `design/tokens/` | Erodes rhythmic alignment and optical scaling |
| `shadow()`, `shadowElevation`, `Brush.*`, `BlurEffect`, `shimmer` | Violates flat, zero-chrome hardware discipline |
| `spring(` overshoot animations | Feels like a toy, not a studio console |
| `if (themeId == ...)` branching | Breaks monochrome and light-theme guarantees |
| Emoji used as UI icons | Breaks stroke weight and optical alignment |
| Out-of-bounds focus rings | Breaks `16 dp` screen rails and clips on scroll edges |
| More than one solid `accent.primary` CTA per viewport | Dilutes privacy polarity of the live microphone |
| Unwired or mocked controls | Violates strict engine truth |

---

## 4. Accessibility & Hardware Resilience

* **Edge-to-Edge & IME Safe:** `bg.canvas` bleeds edge-to-edge while interactive controls respect status bars, display cutouts, 3-button/gesture nav bars, and `adjustResize` keyboard clearance.
* **Touch Targets:** Minimum `48 dp` (`size.hitMin`) hitboxes on every interactive control, with generous `>= 56 dp` hardware transport pads.
* **Stress Viewports:** Verified down to `360 dp` width at `1.3×` font scale (Top Bar stays pinned, cards scroll gracefully with zero clipped labels) and `300 dp @ 1.3×` (line-aware telemetry footer wraps cleanly without orphan separators).
* **Desk Endurance:** Reactive `FLAG_KEEP_SCREEN_ON` stays active while either channel is running and clears automatically when both channels are off.