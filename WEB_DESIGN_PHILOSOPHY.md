# `omamic` Web Design Philosophy

`omamic` on the web follows the same industrial restraint as the native hardware console ([DESIGN_PHILOSOPHY.md](DESIGN_PHILOSOPHY.md)). The landing page is **an interactive hardware bench laid onto calm studio paper**—not a SaaS marketing template, not a sticker-covered feature grid, and not a stack of floating rounded cards.

Every layout choice, border opacity, font weight, and motion curve serves one goal: **put the working two-plane audio bridge above the fold with zero visual clutter**, so visitors feel the speed and physicality of `omamic` before reading a paragraph.

---

## 1. The Core Thesis: Studio Table vs. Sticker-Covered Dashboard

Hardware instruments earn authority by **removing** chrome until only the live surface and its physical consequences remain.

* **Sticker-covered dashboard (rejected):** Stacked cards inside cards, eyebrows above every headline, 3-line marketing paragraphs pushing the product below the fold, 6-card icon grids, glowing drop shadows, and competing bright green CTAs fighting the actual hardware status.
* **Studio table (required):** Pure `var(--bg-canvas)` ground, a two-tone display headline that states the product in one breath, high-contrast ink pills for navigation, and the live **Phone ↔ Desktop** hardware bench rising directly off the canvas with whisper-quiet `1 px` hairlines.

Restraint is not emptiness—it is **contrast budget**. When every decorative border, gradient, and shadow is stripped away, the single solid `accent.primary` pad on the live microphone immediately commands peripheral attention, just as it does on a physical desk.

---

## 2. Measured Reference Benchmarks (`1440×900`)

Before redesigning `site/`, we measured live DOM geometry and computed styles across three high-craft references and inspected `omacom/omarchy-site` source:

| Metric | Superlogical (`superlogical.com`) | Linear (`linear.app`) | Vercel (`vercel.com`) | Omarchy (`omacom/omarchy-site`) | `omamic` Target |
|---|---|---|---|---|---|
| **Header Chrome** | `0 px` topbar (`53 px` bottom footer, `6` links) | `73 px` sticky (`blur(20px)`, `1 px 0.08` border) | `64 px` sticky (`0 px` border, `4` nav items) | Minimal sticky header + palette trigger | **`56 px` sticky, `1 px --hairline`, `3` nav links** |
| **Hero H1 Scale** | `29.66 px` / `1.15`, `-0.02em`, wt `500` | `44 px` / `1.0`, `-0.01em`, wt `590` (`8` words) | `64 px` / `1.0`, `-0.06em`, wt `400` (`2` words) | Tight display grotesk + pixel field | **`clamp(2.4rem, 4.4vw, 3.6rem)`, `1.06`, `-0.035em`, wt `500`** |
| **Hero Top Air & Rhythm** | `32 px` outer margin; single `900 px` viewport | `160 px` header-to-H1 gap; `~1058 px` cadence | `264 px` header-to-H1 gap; `208 px` section gap | Generous canvas ground between blocks | **`60 px` hero top air; `128 px` section cadence** |
| **Hairline Opacity** | `0 px` card borders; `1 px` footer rule | `1 px rgba(255,255,255,0.08)` | `1 px rgba(0,0,0,0.08)` (`14×` on fold) | Subtle semantic `--t-border-subtle` | **`--hairline` (`9%`) & `--hairline-strong` (`16%`)** |
| **Product Staging** | Asymmetric `60/40` bento (`0 px` border) | Dark UI occupies lower hero (`9` mode tabs) | Centered `222×222` `<canvas>` focal emblem | Full-bleed live theme + parallelogram deck | **Phone (`320 px`) + Signal + Monitor directly on canvas** |
| **Theme Switching** | Single light canvas | Fixed dark `#0f1011` | Fixed light `#fafafa` | `10°` diagonal `startViewTransition` wipe + `T` deck | **Exact `omarchy-site` `10°` wipe + `T` deck (`25` themes)** |

### Adopted vs. Explicitly Rejected

* **Adopt:**
  * **Superlogical:** Single-screen restraint, minimal monospace footer (`6` links), `0` decorative card chrome.
  * **Linear:** Weight-`500` tight headline with primary/secondary tone split, interactive mode switching directly in the hero, low-opacity `1 px` hairlines.
  * **Vercel:** Monumental negative space, generous inter-section breathing room, high-contrast ink CTA pills (`var(--fg-primary)` on `var(--bg-canvas)`).
  * **Omarchy:** `10°` diagonal parallelogram View Transitions split-wipe, `2`-frame `.no-transitions` lock, `T`-triggered `5`-card fanned parallelogram deck, `/` -separated monospace theme strip, dynamic SVG favicon and `<meta name="theme-color">`.
* **Explicitly Reject:**
  * `backdrop-filter` blur on sticky bars or UI cards (`.topbar` is solid `var(--bg-canvas)`—never translucent glass over scrolling text).
  * Mega-menus, announcement pill walls, and prose paragraphs above the hero stage.
  * `box-shadow` elevation, CSS `linear/radial/conic-gradient` UI fills, and `8800 px` feature-card bloat.

---

## 3. Rule 1 — Negative Space and One Focal Idea Per Viewport

Every scroll stop on `omamic` owns **one** clear focal idea with generous empty canvas around it.

### The Boxes-Inside-Boxes Lesson
An earlier iteration wrapped the hero demo inside a large rounded stage card, which wrapped a phone bezel, which wrapped a screen, which wrapped channel cards, which wrapped scope wells—stacking roughly **35 nested border layers** across the page and creating cramped visual static.

We collapsed that hierarchy down to **3 structural planes** sitting directly on `var(--bg-canvas)`:
1. **Left Plane (`.phone-unit`, `320 px`):** One matte bezel housing the `60 / 40` interactive console (`Microphone` + `PC Audio`).
2. **Center Plane (`.signal-bridge`, `64 px`):** Two whisper-quiet `1 px` QUIC signal lanes (`TX` and `RX`) directly on open canvas.
3. **Right Plane (`.monitor-unit`, `1fr`):** One border-framed desktop stage showing the live consequence (`AI Dictation`, `Gaming`, or `Streaming`).

### Spatial Budgets
* **Topbar (`.topbar`):** Fixed `56 px` height, `1 px solid var(--hairline)` bottom border, at most **3** primary nav links (`Live Desk`, `Themes`, `Install`), plus theme trigger, `GitHub`, and `Install` ink pill.
* **Hero Top Air (`.hero`):** `60–112 px` desktop range (`60 px` top padding on `.hero` with `36 px` `.stage-bar` gap on `omamic` so the headline, CTAs, mode switcher, and the entire two-plane desk fit cleanly inside a `1440×900` first fold; `52 px` on `<= 640 px` mobile).
* **Above-the-Fold Text Cap:** Zero eyebrow tags, zero prose paragraphs, and zero keyboard-hint walls above the stage. Headline + action row + borderless mode bar only.
* **Section Cadence (`.section`):** `128–160 px` desktop spacing (`128 px` top padding on `omamic`, `88 px` on `<= 640 px` mobile) so every below-the-fold band arrives with clean silence.

---

## 4. Rule 2 — Whisper-Quiet Hairlines and Flat Hardware Polarity

Because `omamic` renders live across **25 Omarchy themes**—including dark (`osaka-jade`), warm light (`flexoki-light`), and strict monochrome (`vantablack`, `white`)—borders and surfaces must derive from semantic theme tokens rather than hardcoded `rgba(255,255,255,0.08)` hacks.

### Exact Hairline Tokens
```css
--hairline: color-mix(in srgb, var(--fg-primary) 9%, transparent);
--hairline-strong: color-mix(in srgb, var(--fg-primary) 16%, transparent);
```

* **`--hairline` (`9%`):** Default structural divider (`.topbar`, `.proof-strip`, `.channel-surface`, `.monitor-topbar`, `.cli-block`, `.tofu-panel`, `.footer`).
* **`--hairline-strong` (`16%`):** Outer hardware planes (`.phone-unit`, `.monitor-unit`), active tab sliders (`.seg-slider`), and subtle interactive button strokes (`.pill-ghost`).

### Flat Surface & Elevation Discipline
* **Zero `box-shadow`** anywhere in `site.css` (`0` occurrences verified by static gate). Depth comes strictly from surface steps (`--bg-canvas` → `--bg-surface` → `--bg-surface-elevated` / `--bg-surface-subtle`) and `1 px` hairlines.
* **Zero `backdrop-filter` on UI cards or `.topbar`.** (The fullscreen `#themePickerModal` overlay is the sole dimmed backdrop allowed `@supports (backdrop-filter: blur(4px))` to match `omarchy-site`.)
* **Zero UI gradients** (`linear-gradient`, `radial-gradient`, `conic-gradient` = `0` in `site.css`; the only `linear-gradient` in `themes.css` is the View Transitions `mask-image` alpha slit).

### The Single Solid `accent.primary` Rule
Solid `var(--accent-primary)` is **never** spent on marketing CTAs (`Install omamic`, `Android APK`, `Copy`):
* **Marketing CTAs (`.pill-ink`):** Use inverted high-contrast foreground ink (`background-color: var(--fg-primary); color: var(--bg-canvas);`).
* **Microphone `LIVE` (`.hw-pad-live`):** Owns the **single solid `var(--accent-primary)` button** in the hero viewport (`accent-on-primary` text).
* **Microphone `MUTED` (`.hw-pad-muted`):** Flips to recessed `var(--bg-surface-subtle)` with a `2 px solid var(--status-danger)` ring.
* **PC Audio `LISTENING` (`.hw-pad-listening`):** Uses tinted-outline polarity (`var(--accent-subtle)` fill + `2 px solid var(--accent-primary)` border).

---

## 5. Rule 3 — Two-Tone Display Typography and Two-Voice Discipline

### Size-Inverse Display Typography
Large headings tighten as scale rises, while body text stays relaxed:
* **Hero Headline (`.hero-headline`):** `Satoshi`, `clamp(2.4rem, 4.4vw, 3.6rem)`, weight `500`, line-height `1.06` (`1.04–1.08` target), letter-spacing `-0.035em`.
* **Two-Tone Split:** Every display and section headline pairs a primary statement (`.headline-primary` in `var(--fg-primary)`) with a quieter second line (`.headline-secondary` in `var(--fg-secondary)`):
  > **Turn your phone into a studio mic.**
  > *And hear your PC through it.*
* **Section Headlines (`.section-headline`):** `clamp(1.7rem, 2.8vw, 2.25rem)`, weight `500`, line-height `1.14`, letter-spacing `-0.03em`.
* **Body & Controls:** `1.5` line-height, natural `0` tracking.

### Two Voices, Zero Mixing
Just like the Android app, the web UI separates human copy from machine telemetry across **7 bundled `.woff2` faces** (`Satoshi` `400/500/600/700` and `OpenMono Kinky Nerd` `400/500/700`):
* **`Satoshi` (`--font-sans`):** Headlines, nav links, pill CTAs, mode tabs, channel names, captions.
* **`OpenMono Kinky Nerd` (`--font-mono` with `font-variant-numeric: tabular-nums`):** dBFS readouts (`-18.4`), timers (`00:00:14`), RTT/protocol (`4.8 ms · QUIC`), DSP chips (`DFN3`, `EQ Warm`), fader readout (`100%`), `TOFU` pairing code (`093 · 977`), CLI install snippets, inline theme strip, and footer links.

Never mix `Satoshi` and `OpenMono` inside a single button or segmented tab, and always enforce `tabular-nums` so ticking dBFS values and timers never jitter horizontally.

---

## 6. Rule 4 — Staging Interactive Product Demos

The hero stage is a **coupled hardware simulation**, not a static mockup or decorative animation:

* **Direct Canvas Staging:** `.stage-grid` sits straight on `var(--bg-canvas)` without an enclosing container card.
* **60 fps Canvas Instruments:** The phone's rolling `64 px` scope (`#phoneScopeCanvas`) and streaming `136 px` waveform (`#streamWaveCanvas`) scale with `devicePixelRatio` and react in real time to mic state (`LIVE` / `MUTED` / `OFF`), denoiser choice (`Off` / `RNNoise` / `DFN3`), and EQ curve (`Warm` / `Broadcast` / `Flat`).
* **Synchronized Real-World Consequences:** Tapping `Mute` on the phone immediately updates:
  1. The phone deck (`.hw-pad-muted` + `MUTED` pill + flatlined scope),
  2. The center `.signal-bridge` (`TX` dot stops, `MUTED` cut tag appears), and
  3. The active desktop monitor consequence:
     * **AI Dictation:** Pauses live local Whisper transcript typing (`Paused — Mic muted`).
     * **Gaming:** Flips the Valorant HUD badge (`COMMS LIVE` → `COMMS MUTED`) and `marv (you)` squad voice row (`SPEAKING` → `MUTED`).
     * **Streaming:** Switches OBS Virtual Mic waveform and denoiser telemetry (`DFN3`, `RNNoise`, `Off`) + `56 px` SVG 3-band EQ curve (`#eqCurveSvg`).
* **Audio Return Coupling (`.monitor-footer`):** Dragging or arrow-keying the `PrecisionFader` (`0%`–`200%`, `100%` magnetic detent) scales `.rx-bars`, adjusts `RX` packet speed (`--rx-speed`), and updates `Phone ← <n>%` in real time.
* **Polite Auto-Tour:** Cycles the three desktop modes every `7000 ms` with a subtle `2 px` top progress bar (`.tour-bar`), and yields **immediately** (`stopAutoTour()`) on any user click, drag, or key press—never fighting manual exploration. Disabled by default under `prefers-reduced-motion: reduce`.

---

## 7. Rule 5 — Theme Transitions and Motion Grammar

### Omarchy `10°` Diagonal Parallelogram Split-Wipe
Theme switching on the web uses the exact `omacom/omarchy-site` View Transitions recipe (`site/assets/css/themes.css` and `site/assets/js/themes.js`):

```css
@property --theme-wipe {
  syntax: '<length-percentage>';
  inherits: false;
  initial-value: 0px;
}

::view-transition-old(root),
::view-transition-old(theme-picker) {
  animation: theme-split-wipe 200ms cubic-bezier(0.7, 0, 1, 1) both;
  mask-image: linear-gradient(
    100deg,
    #000 0,
    #000 calc(50% - var(--theme-wipe) + 1px),
    #0000 calc(50% - var(--theme-wipe) + 1px),
    #0000 calc(50% + var(--theme-wipe) - 1px),
    #000 calc(50% + var(--theme-wipe) - 1px),
    #000 100%
  );
  mask-mode: alpha;
  mask-size: 100% 100%;
  mask-repeat: no-repeat;
}
```

* **Geometry & Timing:** A `100deg` (`10°` slant) slit splits from center (`50%`) outward (`0px` → `80%`) in `200 ms` (`cubic-bezier(0.7, 0, 1, 1)`).
* **Two-Frame `.no-transitions` Lock:** `applyTheme()` sets `.no-transitions` on `<html>`, swaps `data-theme`, persists to `localStorage` (`omamic-site-theme`), repaints the dynamic SVG favicon (`paintFavicon()`) and `<meta name="theme-color">` (`paintChrome()`), dispatches `omamic-theme`, and removes `.no-transitions` only after nested `requestAnimationFrame(() => requestAnimationFrame(...))` so individual CSS color transitions never lag behind the View Transition snapshot.
* **`T` Shortcut Fanned Parallelogram Deck (`#themePickerModal`):** Global `T` (outside text inputs) opens a `5`-card fanned horizontal deck (`depth <= 2`) using `clip-path: polygon(2.5% 0%, 100% 0%, 97.5% 100%, 0% 100%)`. Confirming from the picker applies `.theme-wipe-frosted` (`filter: blur(4px)` on `::view-transition-old(root)`) while keeping `view-transition-name: theme-picker` sharp at `z-index: 2` until the wipe finishes.

### Emil Kowalski & Apple Micro-Interaction Grammar
* **GPU-Only Properties:** Animate only `transform`, `opacity`, `clip-path`, and micro `filter`—never `width`, `height`, `margin`, or `padding`.
* **Tactile Press Feedback:** Every interactive pill, tab, chip, and pad compresses immediately on pointer-down (`:active { transform: scale(0.97); }`, `120 ms cubic-bezier(0.23, 1, 0.32, 1)`).
* **Panel Crossfades:** Mode switches use `@keyframes panelEnter` (`180 ms var(--ease-out)`, `opacity: 0; filter: blur(2px)` → `1; 0`), and the segmented pill slider glides via `transform: translateX(calc(var(--mode-idx, 0) * 100%))` (`220 ms`).
* **Hover Media Gating:** All `:hover` rules live inside `@media (hover: hover) and (pointer: fine)` so touch devices never get sticky hover states.
* **Reduced Motion (`@media (prefers-reduced-motion: reduce)`):** Stops signal dots, caret blink, ripples, and View Transition wipes; swaps panel enters to a flat `200 ms` opacity crossfade and forces `autoTour = false`.

---

## 8. Rule 6 — Below-the-Fold Editorial Pacing and Forbidden Patterns

Below the fold, each band follows a single quiet editorial cadence (`128 px` top padding, `1 px --hairline` dividers where warranted):

1. **4-Stat Borderless Proof Hairline (`.proof-strip`):** Bounded solely by top and bottom `1 px var(--hairline)` rules (`4.8 ms`, `RNNoise + DFN3`, `PipeWire & WASAPI`, `Zero accounts`). Zero stat cards.
2. **Borderless 25-Theme Strip (`.theme-strip-canvas`):** `/` -separated `OpenMono` buttons straight on `var(--bg-canvas)` plus a single `Open Theme Deck · T` ghost pill.
3. **Asymmetric Studio Photography (`#hardware`):** `1.35fr 1fr` lead (`60 / 40 hardware console.`) paired with two `16:10` frames (`50 / 50 Landscape Desk-Stand`, `Dark & Light Polarity`) bordered by `1 px var(--hairline)` with zero outer wrapper cards.
4. **Clean 2-Column Install + TOFU Pairing (`#install`):** `1.3fr 0.9fr` split pairing OS tabs (`Arch / Omarchy`, `Linux`, `Windows`, `AI Agent`) + Android APK row against a single calm `TOFU` verification card (`093 · 977`).
5. **Superlogical-Style Minimal Footer (`.footer`):** Compact monochrome footer (`margin-top: 128px; padding: 32px 0; border-top: 1px solid var(--hairline)`) with `omamic` mark + `6` monospace links (`Install`, `Agent Playbook`, `GitHub`, `Source`, `Design Philosophy`, `Themes (T)`).

### Forbidden Web Anti-Patterns

Every change to `site/` must maintain **zero** occurrences of:

| Forbidden Pattern | Why |
|---|---|
| `box-shadow` in `site.css` | Erodes flat hardware paper and breaks monochrome/light themes |
| `backdrop-filter` on `.topbar` or UI cards | Creates muddy glass over text; violates flat surface hierarchy |
| `linear-gradient` / `radial-gradient` / `conic-gradient` UI fills | Introduces glossy SaaS decoration instead of semantic surface steps |
| Outer wrapper boxes around interactive demos | Creates boxes-inside-boxes noise (`35` borders vs. `3` planes) |
| Multiple solid `accent.primary` CTAs per viewport | Dilutes the live microphone's privacy polarity |
| Icon-card feature grids or FAQ accordions on landing page | Turns a hardware bench into a generic SaaS template |
| Eyebrow + prose paragraph + shortcut wall above the fold | Pushes the working two-plane bench below `900 px` |
| Hardcoded hex colors in component styles | Breaks 25-theme semantic switching |
| Unverified CLI commands or stripped `@VERSION@` placeholders | Breaks release-pipeline version injection and user trust |

---

## 9. Rule 7 — Mandatory Pre-Ship Visual QA Gate

No redesign or style tweak ships without passing **both** the static audit and a live headless Chromium verification run (e.g., `uv run --with playwright python3`) against a local HTTP server (`python3 -m http.server`):

1. **Static Audit:**
   * `node --check site/assets/js/themes.js && node --check site/assets/js/bench.js` exits `0`.
   * `site/index.html` ends cleanly with `</html>`, preserves `@VERSION@` placeholders (`>= 3`), and resolves `100%` of local `<link>`, `<script>`, and `<img>` assets on disk.
   * `site/assets/css/site.css` has `0` `box-shadow`, `0` `backdrop-filter`, and `0` CSS gradient fills.
   * All DOM IDs referenced by `bench.js` resolve in `index.html` or dynamic deck templates.
2. **Runtime & Media Health (`1440×900` Desktop & `390×844` Mobile):**
   * `0` console errors, `0` uncaught `pageerror` exceptions, `0` HTTP `>= 400` responses.
   * `7/7` declared `.woff2` font faces (`Satoshi` + `OpenMono Kinky Nerd`) verified `loaded` via `document.fonts`.
   * `5/5` rendered `<img>` assets verified `complete && naturalWidth > 0`.
3. **Layout & Polarity Assertions:**
   * Above-the-fold clearance confirmed at `1440×900` (headline, CTAs, mode switcher, and interactive bench visible cleanly without clipping).
   * Mobile `390×844` has **zero** horizontal overflow (`document.documentElement.scrollWidth <= window.innerWidth`).
   * Screenshots inspected in both dark (`osaka-jade`) and light (`flexoki-light`) polarity, plus below-the-fold bands and mobile hero.
4. **Interactive Hardware & Theme Assertions:**
   * Switching modes (`AI Dictation` → `Gaming` → `Streaming`) activates the corresponding panel and pauses Auto-Tour.
   * Clicking `Mute` updates `#micStatusText` (`MUTED`), `#gameMicHudText` (`COMMS MUTED`), and `#squadMarvBadge` (`MUTED`).
   * Clicking `DFN3` in Streaming mode renders `#streamPillText` (`DFN3 Active`) and a non-empty `#eqCurvePath`.
   * Pressing `T` opens `#themePickerModal.is-open`; arrow navigation + `Enter` applies `flexoki-light` and closes the modal.
   * Stepping theme on the phone (`#phoneThemeNext`) updates `html[data-theme]`, `link[rel="icon"][data-theme-icon]` `href`, and `meta[name="theme-color"]` `content`.
   * `PrecisionFader` (`#pcFader`) responds to keyboard `ArrowRight` (`aria-valuenow` increments).
