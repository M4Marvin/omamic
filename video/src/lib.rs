//! omamic launch video — 1920×1080, 60 FPS, 26.0 s, Catppuccin Mocha.
//!
//! Six scenes, hard cuts on exact 0.5 s beats (5.5 / 10.5 / 16.5 / 20.0 / 23.5):
//! Pain → Real-world fix → Noise-suppression wipe + dictation → Bento →
//! Terminal install → End card. Motion is geometric SVG math with steep
//! ease-out entrances; optional live-action clips, logos and A/B audio come
//! from `assets/` at runtime and gracefully fall back to placeholders.
use fframes::{
    AudioMap, AudioTrack, AudioTimestamp::*, Duration, FFramesContext, FFramesSyncedVideoFrame,
    FontQuery, Frame, Scene, Scenes, Svgr, SyncVideoFrameInput, Transform, Video, include_media_dir,
};
use fframes_media::{ImageData, PreloadedAudioData, VideoMedia};
use std::borrow::Cow;
use std::sync::OnceLock;

include_media_dir!(pub struct OmamicLaunchMedia, "media");

pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;

// Catppuccin Mocha — exact hexes only.
const BG: &str = "#1E1E2E"; // Base
const MANTLE: &str = "#181825"; // Mantle
const CARD: &str = "#242436"; // elevated card fill
const BORDER: &str = "#313244"; // Surface0 hairlines
const TEXT: &str = "#CDD6F4";
const SUBTEXT: &str = "#A6ADC8";
const OVERLAY: &str = "#6C7086"; // Overlay0
const MAUVE: &str = "#CBA6F7";
const GREEN: &str = "#A6E3A1";
const PEACH: &str = "#FAB387";
const RED: &str = "#F38BA8";
const SCRIM: &str = "#11111B"; // readability scrim / dark vignette

const SANS: &str = "Inter";
const MONO: &str = "JetBrains Mono";

// ---------------------------------------------------------------------------
// Audio hooks (exact beats). Optional A/B mics are wired in `fn audio`.
pub const HOOK_STRIKE: f32 = 4.4; // strike-through click
pub const HOOK_TOGGLE: f32 = 17.2; // monitor toggle snap
pub const HOOK_CHECK: f32 = 22.75; // terminal ✓ (just after the ✓ snap at 22.5, as vo7 ends)
pub const HOOK_WIPE: (f32, f32) = (12.5, 14.2); // filter-sweep whoosh
pub const HOOK_AB: (f32, f32) = (10.5, 16.5); // raw-vs-filtered mic A/B slot

// ---------------------------------------------------------------------------
// Easing & progress helpers (spec, f64).

fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

fn ease_out_expo(t: f64) -> f64 {
    let t = clamp01(t);
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2.0_f64.powf(-10.0 * t)
    }
}

fn ease_in_out_cubic(t: f64) -> f64 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn progress(time_sec: f64, start: f64, duration: f64) -> f64 {
    clamp01((time_sec - start) / duration)
}

/// Entrance: returns (vertical offset, opacity) for an ease_out_expo rise.
fn enter(t: f64, at: f64, dur: f64, travel: f64) -> (f64, f64) {
    let p = ease_out_expo(progress(t, at, dur));
    ((1.0 - p) * travel, p)
}

fn hash01(x: f64) -> f64 {
    let s = (x * 12.9898 + 78.233).sin() * 43758.5453;
    s - s.floor()
}

/// Deterministic speech envelope for the MicHero pulse (spec formula).
fn level(t: f64) -> f64 {
    (0.5 + 0.5 * (t * 9.0).sin() * (t * 3.7).cos()).powf(2.0)
}

/// Microphone glyph: capsule + U-bracket + stem + base, drawn around (cx, cy).
fn mic_icon(cx: f64, cy: f64, s: f64, capsule: &'static str, ink: &'static str) -> Svgr<'static> {
    let u_left = cx - 36.0 * s;
    let u_top = cy - 6.0 * s;
    let u_drop = 18.0 * s;
    let u_r = 36.0 * s;
    fframes::svgr!(
        <g>
            <rect x={cx - 26.0 * s} y={cy - 78.0 * s} width={52.0 * s} height={104.0 * s} rx={26.0 * s} fill={capsule} />
            <path d={format!("M {u_left:.1} {u_top:.1} v {u_drop:.1} a {u_r:.1} {u_r:.1} 0 0 0 {:.1} 0 v -{u_drop:.1}", 72.0 * s)}
                stroke={ink} stroke-width={6.0 * s} fill="none" stroke-linecap="round" />
            <line x1={cx} y1={cy + 48.0 * s} x2={cx} y2={cy + 64.0 * s} stroke={ink} stroke-width={6.0 * s} stroke-linecap="round" />
            <line x1={cx - 26.0 * s} y1={cy + 70.0 * s} x2={cx + 26.0 * s} y2={cy + 70.0 * s} stroke={ink} stroke-width={6.0 * s} stroke-linecap="round" />
        </g>
    )
}

/// Placeholder backdrop for missing footage: dark panel + diagonal grid + tag.
fn placeholder(tag: &'static str) -> Svgr<'static> {
    let mut lines: Vec<Svgr> = Vec::new();
    for i in -8..20 {
        let x0 = i as f64 * 160.0;
        lines.push(fframes::svgr!(
            <line x1={x0} y1="1080" x2={x0 + 1080.0} y2="0" stroke={BORDER} stroke-width="1" opacity="0.35" />
        ));
    }
    fframes::svgr!(
        <g>
            <rect width="1920" height="1080" fill={MANTLE} />
            {lines}
            <text x="96" y="104" font-family={MONO} font-size="16" fill={OVERLAY}>{tag}</text>
        </g>
    )
}

/// Covers the canvas with a clip frame (`object-fit: cover`) or a placeholder.
fn cover_clip(
    frame: &mut Frame,
    ctx: &FFramesContext<'_, '_>,
    file: &str,
    present: bool,
    start_from: f32,
    tag: &'static str,
) -> Svgr<'static> {
    let input = SyncVideoFrameInput { start_from, ..Default::default() };
    let clip = if present {
        frame.get_synced_video_frame(ctx, file, &input)
    } else {
        None
    };
    match clip {
        Some(clip) => {
            let image = clip.into_image();
            fframes::svgr!(
                <image href={image.href()} x="0" y="0" width="1920" height="1080" preserveAspectRatio="xMidYMid slice" />
            )
        }
        None => placeholder(tag),
    }
}

// ---------------------------------------------------------------------------
// Measured-once caches.

/// Which optional `assets/` files were found at startup (set in `main`).
pub static RUNTIME_ASSETS: OnceLock<Assets> = OnceLock::new();

static PUNCHLINE: OnceLock<(f64, f64, f64)> = OnceLock::new(); // (skip_w, $150_w, total_w)
static LOGO_NAMES: OnceLock<[f64; 3]> = OnceLock::new(); // name widths at 18px
static CHAR_W28: OnceLock<f64> = OnceLock::new();
static CHAR_W30: OnceLock<f64> = OnceLock::new();

fn sans(size: u16, weight: u16) -> FontQuery<'static> {
    FontQuery { family: SANS, size: size as usize, weight, ..Default::default() }
}

// ===========================================================================
// Scene 1 — The Relatable Pain (0.0 – 5.5)
// ===========================================================================
#[derive(Debug)]
struct Pain;

const DICTATION_RAW: &str = "uhh... [PC FAN] ...refactor the *CLACK CLACK*...";

impl Scene for Pain {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(5.5)
    }

    fn render_frame<'a>(&'a self, mut frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds() as f64;

        // Layer 0: live-action footage (or placeholder) + readability scrim.
        let bg = cover_clip(
            &mut frame,
            ctx,
            "clip-fail.mp4",
            RUNTIME_ASSETS.get().map(|a| a.fail_clip).unwrap_or(false),
            0.0,
            "[PLACEHOLDER: clip-fail.mp4]",
        );
        let scrim = fframes::svgr!(
            <defs>
                <linearGradient id="s1_scrim" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stop-color={SCRIM} stop-opacity="0.72" />
                    <stop offset="0.5" stop-color={SCRIM} stop-opacity="0.25" />
                    <stop offset="1" stop-color={SCRIM} stop-opacity="0.72" />
                </linearGradient>
            </defs>
            <rect width="1920" height="1080" fill="url(#s1_scrim)" />
        );

        // Layer 2: logo dock slides down + setup headline.
        let (dock_ty, dock_o) = enter(t, 0.0, 0.45, 60.0);
        let dock = self.logo_dock(&mut frame, ctx);
        let (head_ty, head_o) = enter(t, 0.15, 0.45, 30.0);

        // Layer 3: dictation card snaps in, choppy text, error pill.
        let (card_ty, card_o) = enter(t, 2.2, 0.3, 30.0);
        let bursts = ((t - 2.4).max(0.0) / 0.14).floor() * 5.0;
        let shown = &DICTATION_RAW[..(bursts as usize).min(DICTATION_RAW.len())];
        let dot_pulse = 0.45 + 0.55 * (0.5 + 0.5 * (t * 10.0).sin());
        let err = enter(t, 3.8, 0.25, 16.0);

        // Mini jagged red waveform, right side of the card header.
        let mut mini = String::new();
        let mut x = 1150.0_f64;
        while x <= 1330.0 {
            let y = 784.0 + (hash01(x * 0.7 + t * 8.0) * 2.0 - 1.0) * 14.0;
            mini.push_str(&format!("{x:.0},{y:.1} "));
            x += 8.0;
        }

        // Punchline + animated strike across $150.
        let (skip_w, dollar_w, total_w) = *PUNCHLINE.get_or_init(|| {
            let f = sans(56, 700);
            let skip = frame.text_width(ctx, f, "Don't buy a ").unwrap_or(310) as f64;
            let dollar = frame.text_width(ctx, f, "$150").unwrap_or(140) as f64;
            let total = frame.text_width(ctx, f, "Don't buy a $150 desk mic.").unwrap_or(700) as f64;
            (skip, dollar, total)
        });
        let (p_ty, p_o) = enter(t, 4.2, 0.35, 36.0);
        let strike_p = ease_out_expo(progress(t, 4.4, 0.4));
        let strike_w = (0.5 + (dollar_w - 0.5) * strike_p).max(0.5);

        fframes::svgr!(
            {bg}
            {scrim}

            <g opacity={dock_o} transform={Transform::translate(0.0, dock_ty)}>
                {dock}
                <text x="960" y="216" font-family={SANS} font-size="48" font-weight="700" fill={TEXT} text-anchor="middle"
                    opacity={head_o} transform={Transform::translate(0.0, head_ty)}>
                    "Everyone's talking to their computer now."
                </text>
            </g>

            // Fake OS dictation card
            <g opacity={card_o} transform={Transform::translate(0.0, card_ty)}>
                <rect x="560" y="740" width="800" height="180" rx="18" fill={MANTLE} stroke={RED} stroke-width="2" />
                <circle cx="596" cy="784" r="7" fill={RED} opacity={dot_pulse} />
                <text x="614" y="790" font-family={MONO} font-size="16" fill={SUBTEXT}>"Listening..."</text>
                <polyline points={mini} fill="none" stroke={RED} stroke-width="2" stroke-linejoin="round" opacity={0.9} />
                <text x="584" y="844" font-family={MONO} font-size="24" fill={SUBTEXT}>{shown}</text>
                <g opacity={err.1} transform={Transform::translate(0.0, err.0)}>
                    <rect x="584" y="862" width="480" height="44" rx="10" fill={RED} opacity="0.14" />
                    <path d="M 600 894 l 11 -19 l 11 19 z" fill="none" stroke={RED} stroke-width="2.5" stroke-linejoin="round" />
                    <text x="634" y="890" font-family={MONO} font-size="16" fill={RED}>"No clean microphone input"</text>
                </g>
            </g>

            // Punchline + strike-through
            <g opacity={p_o} transform={Transform::translate(0.0, p_ty)}>
                <text x={960.0 - total_w / 2.0} y="660" font-family={SANS} font-size="56" font-weight="700" fill={TEXT}>
                    "Don't buy a $150 desk mic."
                </text>
                <rect x={960.0 - total_w / 2.0 + skip_w} y="638" width={strike_w} height="6" rx="3" fill={RED} />
            </g>
        )
    }
}

impl Pain {
    /// Logo dock: three logos (or pill fallbacks) side by side in a dark pill.
    fn logo_dock(&self, frame: &mut Frame, ctx: &FFramesContext<'_, '_>) -> Svgr<'static> {
        let names = ["Superwhisper", "Wispr Flow", "Hex"];
        let widths = *LOGO_NAMES.get_or_init(|| {
            let f = sans(18, 500);
            [
                frame.text_width(ctx, f, names[0]).unwrap_or(110) as f64,
                frame.text_width(ctx, f, names[1]).unwrap_or(90) as f64,
                frame.text_width(ctx, f, names[2]).unwrap_or(40) as f64,
            ]
        });

        // Group widths: logo image + gap + name, or a pill with just the name.
        let have = RUNTIME_ASSETS.get().map(|a| a.logos).unwrap_or([false; 3]);
        let logos = [
            have[0].then(|| ctx.get_image("logos/superwhisper.png")).flatten(),
            have[1].then(|| ctx.get_image("logos/wispr-flow.png")).flatten(),
            have[2].then(|| ctx.get_image("logos/hex.png")).flatten(),
        ];
        let gw: Vec<f64> = (0..3)
            .map(|i| if logos[i].is_some() { 40.0 + 8.0 + widths[i] } else { widths[i] + 32.0 })
            .collect();
        let total: f64 = 80.0 + gw.iter().sum::<f64>() + 36.0 * 2.0; // padding + gaps

        let mut parts: Vec<Svgr> = Vec::new();
        let mut x = 960.0 - (gw.iter().sum::<f64>() + 36.0 * 2.0) / 2.0;
        for i in 0..3 {
            if let Some(img) = logos[i] {
                parts.push(fframes::svgr!(
                    <g transform={Transform::translate(x, 112.0)}>
                        <image href={img.href()} x="0" y="1" width="40" height="36" preserveAspectRatio="xMidYMid meet" />
                        <text x="48" y="27" font-family={SANS} font-size="18" font-weight="500" fill={TEXT}>{names[i]}</text>
                    </g>
                ));
            } else {
                parts.push(fframes::svgr!(
                    <g transform={Transform::translate(x, 108.0)}>
                        <rect x="0" y="0" width={gw[i]} height="44" rx="22" fill={CARD} stroke={BORDER} stroke-width="1" />
                        <text x={gw[i] / 2.0} y="28" font-family={SANS} font-size="18" font-weight="500" fill={TEXT} text-anchor="middle">{names[i]}</text>
                    </g>
                ));
            }
            x += gw[i] + 36.0;
        }

        fframes::svgr!(
            <rect x={960.0 - total / 2.0} y="96" width={total} height="68" rx="34" fill={MANTLE} opacity="0.92" stroke={BORDER} stroke-width="2" />
            {parts}
        )
    }
}

// ===========================================================================
// Scene 2 — The Real-World Fix (5.5 – 10.5)
// ===========================================================================
#[derive(Debug)]
struct Fix;

impl Scene for Fix {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(5.0)
    }

    fn render_frame<'a>(&'a self, mut frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds() as f64;

        let bg = cover_clip(
            &mut frame,
            ctx,
            "clip-fix.mp4",
            RUNTIME_ASSETS.get().map(|a| a.fix_clip).unwrap_or(false),
            0.0,
            "[PLACEHOLDER: clip-fix.mp4]",
        );
        let vignette = fframes::svgr!(<rect width="1920" height="1080" fill={SCRIM} opacity="0.35" />);

        // Phone overlay slides in from the right at 6.0 s (local 0.5).
        let (ph_tx, ph_o) = enter(t, 0.5, 0.45, 160.0);
        let secs = ((t - 0.5).floor().clamp(0.0, 4.0)) as i32;
        let live_label = format!("LIVE · 00:0{secs}");
        let lv = level(t);

        // Two RMS-driven pulse rings.
        let mut rings: Vec<Svgr> = Vec::new();
        for i in 0..2 {
            let ph = (t * 0.8 + 0.5 * i as f64) % 1.0;
            let r = 90.0 * (1.0 + 0.28 * ph);
            let o = 0.55 * (1.0 - ph) * (0.3 + 0.7 * lv);
            rings.push(fframes::svgr!(
                <circle cx="1510" cy="510" r={r} fill="none" stroke={MAUVE} stroke-width="3" opacity={o} />
            ));
        }

        // Desktop status badge + sub-pills at 7.2 s (local 1.7).
        let (bd_ty, bd_o) = enter(t, 1.7, 0.4, 30.0);
        let subs = ["Superwhisper", "Discord", "Meet", "OBS"];
        let sub_w = [160.0_f64, 110.0, 80.0, 80.0];
        let mut pills: Vec<Svgr> = Vec::new();
        let mut px = 760.0;
        for (i, label) in subs.iter().enumerate() {
            let (_, o) = enter(t, 1.85 + 0.08 * i as f64, 0.25, 12.0);
            let w = sub_w[i];
            if o > 0.0 {
                pills.push(fframes::svgr!(
                    <g opacity={o}>
                        <rect x={px} y="924" width={w} height="44" rx="22" fill={MANTLE} stroke={BORDER} stroke-width="1" />
                        <text x={px + w / 2.0} y="952" font-family={SANS} font-size="18" fill={SUBTEXT} text-anchor="middle">{*label}</text>
                    </g>
                ));
            }
            px += w + 10.0;
        }

        fframes::svgr!(
            {bg}
            {vignette}

            <g opacity={ph_o} transform={Transform::translate(ph_tx, 0.0)}>
                // Phone bezel + screen
                <rect x="1280" y="140" width="460" height="800" rx="38" fill={MANTLE} stroke={BORDER} stroke-width="2" />
                <rect x="1292" y="152" width="436" height="776" rx="30" fill={BG} />

                // Top bar
                <text x="1316" y="196" font-family={SANS} font-size="20" font-weight="700" fill={TEXT}>"omamic"</text>
                <g stroke={SUBTEXT} stroke-width="2" stroke-linecap="round">
                    <line x1="1666" y1="180" x2="1694" y2="180" />
                    <line x1="1672" y1="190" x2="1694" y2="190" />
                    <line x1="1666" y1="200" x2="1694" y2="200" />
                </g>

                // Device card
                <rect x="1316" y="216" width="388" height="84" rx="14" fill={CARD} stroke={BORDER} stroke-width="1" />
                <text x="1340" y="252" font-family={SANS} font-size="18" font-weight="700" fill={TEXT}>"beast"</text>
                <circle cx="1346" cy="276" r="5" fill={GREEN} />
                <text x="1358" y="281" font-family={MONO} font-size="13" fill={SUBTEXT}>"Connected · 4 ms · 48 kHz · 0 drops"</text>

                // MicHero + RMS pulse rings
                {rings}
                <circle cx="1510" cy="510" r="90" fill={CARD} stroke={MAUVE} stroke-width="3" />
                {mic_icon(1510.0, 502.0, 0.7, MAUVE, MAUVE)}
                <circle cx="1440" cy="640" r="5" fill={MAUVE} />
                <text x="1454" y="646" font-family={MONO} font-size="15" fill={MAUVE}>{live_label}</text>
            </g>

            // Connection badge
            <g opacity={bd_o} transform={Transform::translate(0.0, bd_ty)}>
                <rect x="760" y="840" width="400" height="64" rx="32" fill={MANTLE} stroke={GREEN} stroke-width="2" />
                <circle cx="796" cy="872" r="8" fill={GREEN} />
                <text x="816" y="880" font-family={SANS} font-size="24" font-weight="600" fill={TEXT}>"PipeWire Mic Active"</text>
                {pills}
            </g>
        )
    }
}

// ===========================================================================
// Scene 3 — Noise Wipe + Clean Dictation (10.5 – 16.5)
// ===========================================================================
#[derive(Debug)]
struct Wipe;

const DICTATION_CLEAN: &str = "Refactor the auth middleware and run the test suite.";

fn y_raw(x: f64, t: f64) -> f64 {
    440.0 + 48.0 * (x * 0.04 + t * 14.0).sin() + 36.0 * (x * 0.19 - t * 27.0).sin()
        + 22.0 * (x * 0.43 + t * 35.0).cos()
}

fn y_clean(x: f64, t: f64) -> f64 {
    440.0 + 38.0 * (x * 0.018 + t * 7.0).sin() * (0.6 + 0.4 * (x * 0.006 - t * 2.0).sin())
}

fn wave(f: fn(f64, f64) -> f64, t: f64) -> String {
    let mut s = String::with_capacity(2400);
    for i in 0..120 {
        let x = 120.0 + i as f64 * 14.0;
        s.push_str(&format!("{x:.0},{:.1} ", f(x, t)));
    }
    s
}

impl Scene for Wipe {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(6.0)
    }

    fn render_frame<'a>(&'a self, mut frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds() as f64;

        // Background: clip-fix continues (file position 5.0 s at scene start)
        // under a heavy dark overlay so the waveform is the hero.
        let bg = cover_clip(
            &mut frame,
            ctx,
            "clip-fix.mp4",
            RUNTIME_ASSETS.get().map(|a| a.fix_clip).unwrap_or(false),
            -5.0,
            "[PLACEHOLDER: clip-fix.mp4]",
        );
        let overlay = fframes::svgr!(<rect width="1920" height="1080" fill={BG} opacity="0.68" />);

        // Scanner wipe position: 12.5 s – 14.2 s (local 2.0 – 3.7).
        let wipe_x = 120.0 + ease_in_out_cubic(progress(t, 2.0, 1.7)) * 1680.0;

        // Noise tags fade out as the wipe passes them.
        let tags = [
            ("mechanical keyboard", 460.0, 260.0_f64),
            ("pc fans", 980.0, 130.0),
            ("room echo", 1480.0, 150.0),
        ];
        let mut tag_svgrs: Vec<Svgr> = Vec::new();
        for (label, tx, tw) in tags.iter() {
            let pass = clamp01((wipe_x - tx) / 120.0);
            if pass < 1.0 {
                tag_svgrs.push(fframes::svgr!(
                    <g opacity={1.0 - pass} transform={Transform::translate(*tx, 300.0)}>
                        <rect x={-tw / 2.0} y="-20" width={*tw} height="40" rx="20" fill={MANTLE} />
                        <text x="0" y="7" font-family={MONO} font-size="20" fill={RED} text-anchor="middle">{*label}</text>
                    </g>
                ));
            }
        }

        // Headline + clean dictation card snap in at 14.2 s (local 3.7).
        let (h_ty, h_o) = enter(t, 3.7, 0.35, 30.0);
        let (d_ty, d_o) = enter(t, 3.7, 0.3, 24.0);
        let n = (((t - 3.8).max(0.0)) * 35.0).floor() as usize;
        let typed = &DICTATION_CLEAN[..n.min(DICTATION_CLEAN.len())];
        let cw = *CHAR_W30.get_or_init(|| {
            let f = FontQuery { family: MONO, size: 30, weight: 400, ..Default::default() };
            frame.text_width(ctx, f, "0").unwrap_or(18) as f64
        });
        let cur_x = 396.0 + typed.len() as f64 * cw;
        let typing = (3.8..5.35).contains(&t);
        let cur_o = if typing {
            1.0
        } else if t > 5.9 {
            0.0
        } else if (t * 2.4).fract() < 0.7 {
            1.0
        } else {
            0.0
        };

        // Scanner bar + pill (visible 12.4 – 14.3).
        let bar_o = ease_out_expo(progress(t, 1.9, 0.1)) * (1.0 - ease_out_expo(progress(t, 3.7, 0.1)));
        let pill_x = clamp01(1.0).min(1.0) * (wipe_x - 190.0).clamp(96.0, 1424.0);

        fframes::svgr!(
            <defs>
                <clipPath id="wipe_clean"><rect x="0" y="0" width={wipe_x} height="1080" /></clipPath>
                <clipPath id="wipe_raw"><rect x={wipe_x} y="0" width={(1920.0 - wipe_x).max(0.5)} height="1080" /></clipPath>
            </defs>

            {bg}
            {overlay}
            {tag_svgrs}

            // Left of the bar: clean voice. Right of the bar: raw noise.
            <g clip-path="url(#wipe_clean)">
                <polyline points={wave(y_clean, t)} fill="none" stroke={GREEN} stroke-width="4" stroke-linejoin="round" stroke-linecap="round" />
            </g>
            <g clip-path="url(#wipe_raw)">
                <polyline points={wave(y_raw, t)} fill="none" stroke={RED} stroke-width="3.5" stroke-linejoin="round" stroke-linecap="round" />
            </g>

            <g opacity={h_o} transform={Transform::translate(0.0, h_ty)}>
                <text x="960" y="180" font-family={SANS} font-size="56" font-weight="700" fill={TEXT} text-anchor="middle">
                    "Just your voice. Nothing else."
                </text>
            </g>

            // Clean dictation card, typed at 35 chars/s.
            <g opacity={d_o} transform={Transform::translate(0.0, d_ty)}>
                <rect x="360" y="680" width="1200" height="140" rx="18" fill={MANTLE} stroke={GREEN} stroke-width="2" />
                <text x="396" y="758" font-family={MONO} font-size="30" fill={TEXT}>{typed}</text>
                <rect x={cur_x} y="730" width={cw} height="38" fill={MAUVE} opacity={cur_o} />
            </g>

            // Scanner bar + badge
            <g opacity={bar_o}>
                <line x1={wipe_x} y1="240" x2={wipe_x} y2="620" stroke={MAUVE} stroke-width="3" />
                <g transform={Transform::translate(pill_x, 210.0)}>
                    <rect x="0" y="-28" width="380" height="56" rx="28" fill={MAUVE} />
                    <text x="190" y="10" font-family={MONO} font-size="24" font-weight="700" fill={SCRIM} text-anchor="middle">
                        "Noise Suppression · ON"
                    </text>
                </g>
            </g>
        )
    }
}

// ===========================================================================
// Scene 4 — Monitor + Local-Only Bento (16.5 – 20.0)
// ===========================================================================
#[derive(Debug)]
struct Bento;

impl Scene for Bento {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(3.5)
    }

    fn render_frame<'a>(&'a self, _frame: Frame, _ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = _frame.seconds() as f64;

        let (l_ty, l_o) = enter(t, 0.0, 0.4, 40.0);
        let (r_ty, r_o) = enter(t, 0.15, 0.4, 40.0);
        let tog = ease_out_expo(progress(t, 0.7, 0.15));
        let slide = ease_out_expo(progress(t, 0.7, 0.9));
        let knob_x = 812.0 + 56.0 * tog;
        let fill_w = (0.5 + 668.0 * slide).min(670.0);
        let thumb_x = 200.0 + 670.0 * slide;

        // Animated dotted signal line (marching toward the Linux box).
        let dash = -(t * 40.0) % 16.0;

        fframes::svgr!(
            // ---- Left card: DESKTOP MONITOR
            <g opacity={l_o} transform={Transform::translate(0.0, l_ty)}>
                <rect x="140" y="240" width="790" height="600" rx="24" fill={MANTLE} stroke={BORDER} stroke-width="2" />
                <rect x="140" y="240" width="790" height="600" rx="24" fill="none" stroke={MAUVE} stroke-width="2" opacity={0.35 * tog} />
                <text x="200" y="310" font-family={MONO} font-size="14" fill={SUBTEXT} letter-spacing="2">"DESKTOP MONITOR"</text>
                <text x="200" y="360" font-family={SANS} font-size="38" font-weight="700" fill={TEXT}>"Hear your computer on your phone."</text>

                <text x="200" y="452" font-family={SANS} font-size="28" font-weight="600" fill={TEXT}>"Monitor"</text>
                <rect x="790" y="420" width="100" height="48" rx="24" fill={BORDER} />
                <rect x="790" y="420" width="100" height="48" rx="24" fill={MAUVE} opacity={tog} />
                <circle cx={knob_x} cy="444" r="20" fill={TEXT} />

                <rect x="200" y="560" width="670" height="4" rx="2" fill={BORDER} />
                <rect x="200" y="560" width={fill_w} height="4" rx="2" fill={MAUVE} />
                <circle cx={thumb_x} cy="562" r="18" fill={MAUVE} stroke={MANTLE} stroke-width="4" />
                <text x="870" y="530" font-family={MONO} font-size="24" font-weight="700" fill={MAUVE} text-anchor="end"
                    opacity={ease_out_expo(progress(t, 1.5, 0.3))}>"100%"</text>
            </g>

            // ---- Right card: LOCAL-ONLY
            <g opacity={r_o} transform={Transform::translate(0.0, r_ty)}>
                <rect x="990" y="240" width="790" height="600" rx="24" fill={MANTLE} stroke={BORDER} stroke-width="2" />
                <text x="1050" y="310" font-family={MONO} font-size="14" fill={SUBTEXT} letter-spacing="2">"LOCAL-ONLY"</text>

                <text x="1062" y="348" font-family={MONO} font-size="12" fill={OVERLAY} letter-spacing="2">"YOUR NETWORK"</text>
                <rect x="1050" y="358" width="670" height="210" rx="16" fill="none" stroke={SUBTEXT} stroke-width="2" stroke-dasharray="10 8" opacity="0.35" />

                <line x1="1196" y1="470" x2="1584" y2="470" stroke={SUBTEXT} stroke-width="2" stroke-dasharray="6 10" stroke-dashoffset={dash} />
                <path d="M 1206 464 l -10 6 l 10 6 M 1574 464 l 10 6 l -10 6" fill="none" stroke={SUBTEXT} stroke-width="2" stroke-linecap="round" />
                <text x="1390" y="440" font-family={MONO} font-size="14" fill={SUBTEXT} text-anchor="middle">"Wi-Fi / USB"</text>

                <rect x="1118" y="435" width="44" height="70" rx="10" fill={CARD} stroke={BORDER} stroke-width="2" />
                <rect x="1126" y="445" width="28" height="46" rx="4" fill={MANTLE} />
                <rect x="1594" y="442" width="72" height="56" rx="10" fill={CARD} stroke={BORDER} stroke-width="2" />
                <text x="1630" y="477" font-family={MONO} font-size="18" fill={GREEN} text-anchor="middle">" >_"</text>

                <text x="1050" y="650" font-family={MONO} font-size="46" font-weight="700" fill={GREEN}>"~4 ms latency"</text>
                <text x="1050" y="706" font-family={MONO} font-size="30" fill={TEXT}>"Zero cloud. Zero accounts."</text>
                <text x="1050" y="754" font-family={MONO} font-size="26" fill={SUBTEXT}>"Free forever (GPL-3.0)"</text>
            </g>
        )
    }
}

// ===========================================================================
// Scene 5 — Arch / Omarchy Install (20.0 – 23.5)
// ===========================================================================
#[derive(Debug)]
struct Install;

impl Scene for Install {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(3.5)
    }

    fn render_frame<'a>(&'a self, mut frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds() as f64;
        let cw = *CHAR_W28.get_or_init(|| {
            let f = FontQuery { family: MONO, size: 28, weight: 400, ..Default::default() };
            frame.text_width(ctx, f, "0").unwrap_or(17) as f64
        });

        let cmd1 = "sudo pacman -Sy omamic-bin";
        let cmd2 = "systemctl --user enable --now omamic";
        let n1 = (((t - 0.1) / 0.0357).floor().clamp(0.0, 28.0)) as usize;
        let n2 = (((t - 1.2) / 0.0289).floor().clamp(0.0, 38.0)) as usize;

        let line1 = t < 1.15;
        let typing = (0.1..1.08).contains(&t) || (1.2..2.28).contains(&t);
        let cur_x = 368.0 + 2.0 * cw
            + if line1 { n1.min(cmd1.len()) as f64 } else { n2.min(cmd2.len()) as f64 } * cw;
        let cur_y = if line1 { 396.0 } else { 445.0 };
        let cur_o = if t >= 2.5 {
            0.0
        } else if typing {
            1.0
        } else if (t * 2.4).fract() < 0.7 {
            1.0
        } else {
            0.0
        };

        let check_o = ease_out_expo(progress(t, 2.5, 0.2));
        let check_draw = 54.0 * (1.0 - ease_out_expo(progress(t, 2.5, 0.2)));

        fframes::svgr!(
            // Terminal window
            <rect x="320" y="310" width="1280" height="460" rx="18" fill={MANTLE} stroke={BORDER} stroke-width="2" />
            <rect x="320" y="310" width="1280" height="48" rx="18" fill={CARD} />
            <rect x="320" y="334" width="1280" height="24" fill={CARD} />
            <line x1="320" y1="358" x2="1600" y2="358" stroke={BORDER} stroke-width="1" />
            <circle cx="356" cy="334" r="7" fill={RED} opacity="0.9" />
            <circle cx="386" cy="334" r="7" fill={PEACH} opacity="0.9" />
            <circle cx="416" cy="334" r="7" fill={GREEN} opacity="0.9" />
            <text x="960" y="341" font-family={MONO} font-size="18" fill={OVERLAY} text-anchor="middle">"omarchy — zsh"</text>

            // Command 1
            <text x="368" y="424" font-family={MONO} font-size="28" fill={GREEN}>"$"</text>
            <text x={368.0 + 2.0 * cw} y="424" font-family={MONO} font-size="28" fill={TEXT}>
                {&cmd1[..n1.min(cmd1.len())]}
            </text>
            // Command 2
            <text x="368" y="473" font-family={MONO} font-size="28" fill={GREEN}>"$"</text>
            <text x={368.0 + 2.0 * cw} y="473" font-family={MONO} font-size="28" fill={TEXT}>
                {&cmd2[..n2.min(cmd2.len())]}
            </text>

            // Block cursor
            <rect x={cur_x} y={cur_y} width={cw} height="36" fill={MAUVE} opacity={cur_o} />

            // ✓ result line
            <g opacity={check_o}>
                <path d="M 370 514 l 12 14 l 24 -26" fill="none" stroke={GREEN} stroke-width="5" stroke-linecap="round" stroke-linejoin="round"
                    stroke-dasharray="54" stroke-dashoffset={check_draw} />
                <text x="432" y="528" font-family={MONO} font-size="28" font-weight="700" fill={GREEN}>"omamic running · ready to pair"</text>
            </g>
        )
    }
}

// ===========================================================================
// Scene 6 — End Card (23.5 – 26.0)
// ===========================================================================
#[derive(Debug)]
struct EndCard;

impl Scene for EndCard {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(2.5)
    }

    fn render_frame<'a>(&'a self, _frame: Frame, _ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = _frame.seconds() as f64;
        let icon_s = (0.88 + 0.12 * ease_out_expo(progress(t, 0.0, 0.4))) * 160.0 / 108.0;

        let (t1, o1) = enter(t, 0.25, 0.35, 24.0);
        let (t2, o2) = enter(t, 0.4, 0.35, 24.0);
        let (t3, o3) = enter(t, 0.55, 0.35, 24.0);

        fframes::svgr!(
            // Exact omamic mark, 108 viewBox rendered at 160 px.
            <g transform={Transform::translate(960.0, 400.0)}>
                <g transform={Transform::scale(icon_s)}>
                    <g transform={Transform::translate(-54.0, -54.0)}>
                        <rect width="108" height="108" rx="24" fill={MANTLE} stroke={BORDER} stroke-width="2" />
                        <g fill="none" stroke={MAUVE} stroke-width="4.5" stroke-linecap="round">
                            <path d="M29 36a26 26 0 0 0 0 20" />
                            <path d="M79 36a26 26 0 0 1 0 20" />
                        </g>
                        <rect x="45" y="29" width="18" height="30" rx="9" fill={TEXT} />
                        <g fill="none" stroke={TEXT} stroke-width="4.5" stroke-linecap="round">
                            <path d="M39 49a15 15 0 0 0 30 0" />
                            <path d="M54 64v11" />
                            <path d="M44 75h20" />
                        </g>
                    </g>
                </g>
            </g>

            <text x="960" y="540" font-family={SANS} font-size="72" font-weight="700" fill={TEXT} text-anchor="middle"
                opacity={o1} transform={Transform::translate(0.0, t1)}>"omamic"</text>
            <text x="960" y="615" font-family={MONO} font-size="30" fill={MAUVE} text-anchor="middle"
                opacity={o2} transform={Transform::translate(0.0, t2)}>"omamic.m4marvin.com"</text>
            <text x="960" y="675" font-family={SANS} font-size="20" fill={SUBTEXT} text-anchor="middle"
                opacity={o3} transform={Transform::translate(0.0, t3)}>"Android + Linux · Free & open-source (GPL-3.0)"</text>
        )
    }
}

// ===========================================================================
// Video
// ===========================================================================

/// Which optional `assets/` files were found at startup.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assets {
    pub fail_clip: bool,
    pub fix_clip: bool,
    pub logos: [bool; 3],
    pub raw: bool,
    pub clean: bool,
}

pub struct OmamicLaunchVideo<'a> {
    pub media: &'a OmamicLaunchMedia,
    pub assets: Assets,
    pain: Pain,
    fix: Fix,
    wipe: Wipe,
    bento: Bento,
    install: Install,
    end: EndCard,
}

impl<'a> OmamicLaunchVideo<'a> {
    pub fn new(media: &'a OmamicLaunchMedia, assets: Assets) -> Self {
        Self { media, assets, pain: Pain, fix: Fix, wipe: Wipe, bento: Bento, install: Install, end: EndCard }
    }
}

impl std::fmt::Debug for OmamicLaunchVideo<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OmamicLaunchVideo").field("assets", &self.assets).finish()
    }
}

impl Video for OmamicLaunchVideo<'_> {
    const FPS: usize = 60;
    const WIDTH: usize = WIDTH;
    const HEIGHT: usize = HEIGHT;

    fn duration(&self) -> Duration<'_> {
        Duration::Auto // 5.5 + 5.0 + 6.0 + 3.5 + 3.5 + 2.5 = 26.0 s
    }

    fn audio(&self) -> AudioMap<'_> {
        // Voiceover (OmniVoice voice design) + synthesized UI SFX. Optional
        // raw-vs-filtered A/B mics replace the Scene 3 narration when present.
        let mut tracks = vec![
            AudioTrack::new("vo1.wav", Second(0.4)..Second(2.49)).gain_db(4.0),
            AudioTrack::new("vo2.wav", Second(2.5)..Second(4.58)).gain_db(4.0),
            AudioTrack::new("vo3.wav", Second(5.9)..Second(8.9)).gain_db(4.0),
        ];
        if self.assets.raw && self.assets.clean {
            tracks.push(
                AudioTrack::new("audio-raw.wav", Second(10.5)..Second(13.34))
                    .gain_db(-6.0)
                    .fade_in(0.04)
                    .fade_out(0.04),
            );
            tracks.push(
                AudioTrack::new("audio-clean.wav", Second(13.3)..Second(16.5))
                    .gain_db(-6.0)
                    .fade_in(0.04)
                    .fade_out(0.4),
            );
        } else {
            tracks.push(AudioTrack::new("vo4.wav", Second(10.8)..Second(12.5)).gain_db(4.0));
            tracks.push(AudioTrack::new("vo5.wav", Second(14.35)..Second(16.47)).gain_db(4.0));
        }
        tracks.extend([
            // Light 120 BPM bed (matches the beat grid), ducked under the VO.
            AudioTrack::new("beat.wav", Second(0.0)..Eof)
                .gain_db(-13.0)
                .duck_under_voice(),
            AudioTrack::new("vo6.wav", Second(16.8)..Second(19.2)).gain_db(4.0),
            AudioTrack::new("vo7.wav", Second(20.1)..Second(22.74)).gain_db(4.0),
            AudioTrack::new("vo8.wav", Second(23.55)..Second(25.95)).gain_db(4.0),
            AudioTrack::new("sfx-click.wav", Second(HOOK_STRIKE)..Second(HOOK_STRIKE + 0.1))
                .gain_db(-3.0),
            AudioTrack::new("sfx-whoosh.wav", Second(HOOK_WIPE.0)..Second(HOOK_WIPE.1))
                .gain_db(-1.0),
            AudioTrack::new("sfx-toggle.wav", Second(HOOK_TOGGLE)..Second(HOOK_TOGGLE + 0.1))
                .gain_db(-3.0),
            AudioTrack::new("sfx-check.wav", Second(HOOK_CHECK)..Second(HOOK_CHECK + 0.4))
                .gain_db(-1.0),
        ]);
        AudioMap::from(tracks)
    }

    fn define_scenes(&self) -> Scenes<'_> {
        Scenes::from(vec![
            &self.pain as &dyn Scene,
            &self.fix,
            &self.wipe,
            &self.bento,
            &self.install,
            &self.end,
        ])
    }

    fn render_frame<'a>(&'a self, frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        fframes::svgr!(
            <svg xmlns="http://www.w3.org/2000/svg" width={WIDTH} height={HEIGHT} viewBox={format!("0 0 {WIDTH} {HEIGHT}")}>
                <rect width={WIDTH} height={HEIGHT} fill={BG} />
                {ctx.render_scenes(&frame)}
            </svg>
        )
    }
}

// ============================================================================
// Poster GIF — 3 s loop matching poster-0.7.0.png (static poster, animated).
// One idea: the waveform cleans up left-to-right as a sweep front passes,
// phone on the left, laptop revealed once the signal arrives clean.
// ============================================================================
const POSTER_BG: &str = "#0D1016";
const POSTER_CYAN: &str = "#3CD2FF";
const POSTER_TITLE: &str = "#F5F8FF";
const POSTER_SUB: &str = "#AABECD";
const POSTER_LINE: &str = "#96AABE";

fn poster_wave_points(t: f64) -> String {
    let front = progress(t, 0.35, 1.9);
    let mut points = String::new();
    let mut i = 0;
    while i <= 200 {
        let norm = i as f64 / 200.0;
        let x = 470.0 + norm * 980.0;
        let clean = clamp01((front - norm) * 6.0);
        let jagged = (hash01(f64::from(i) * 12.9898) * 2.0 - 1.0) * 120.0 * (1.0 - norm).powf(1.3);
        let sine = (x * 0.045 + t * 2.2).sin() * 34.0 * (0.35 + 0.65 * clean);
        let y = 600.0 + jagged * (1.0 - clean) + sine;
        points.push_str(&format!("{x:.0},{y:.1} "));
        i += 1;
    }
    points
}

#[derive(Debug)]
struct PosterWave;

impl Scene for PosterWave {
    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(3.0)
    }

    fn render_frame<'a>(&'a self, frame: Frame, _ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds() as f64;
        let (title_ty, title_o) = enter(t, 0.05, 0.5, 24.0);
        let (sub_ty, sub_o) = enter(t, 0.35, 0.5, 18.0);
        let (phone_ty, phone_o) = enter(t, 0.15, 0.5, 30.0);
        let (lap_ty, lap_o) = enter(t, 1.85, 0.5, 24.0);
        let wave_o = ease_out_expo(progress(t, 0.3, 0.4));
        let fade = progress(t, 2.65, 0.35);
        let wave = poster_wave_points(t);
        let glow = poster_wave_points(t);

        fframes::svgr!(
            <g opacity={title_o} transform={Transform::translate(0.0, title_ty)}>
                <text x="300" y="214" font-family={SANS} font-size="92" font-weight="700" fill={POSTER_TITLE}>"omamic 0.7.0"</text>
            </g>
            <g opacity={sub_o} transform={Transform::translate(0.0, sub_ty)}>
                <text x="305" y="290" font-family={SANS} font-size="40" fill={POSTER_SUB}>"Your phone is now a broadcast mic"</text>
            </g>
            <g opacity={phone_o} transform={Transform::translate(0.0, phone_ty)}>
                <rect x="300" y="390" width="120" height="300" rx="24" fill="none" stroke={POSTER_CYAN} stroke-width="5" />
                <rect x="360" y="404" width="36" height="10" rx="5" fill={POSTER_CYAN} />
            </g>
            <g opacity={wave_o}>
                <polyline points={glow} fill="none" stroke={POSTER_CYAN} stroke-width="14" stroke-linejoin="round" stroke-linecap="round" opacity="0.25" />
                <polyline points={wave} fill="none" stroke={POSTER_CYAN} stroke-width="5" stroke-linejoin="round" stroke-linecap="round" />
            </g>
            <g opacity={lap_o} transform={Transform::translate(0.0, lap_ty)}>
                <rect x="1500" y="420" width="210" height="140" rx="10" fill="none" stroke={POSTER_LINE} stroke-width="5" />
                <rect x="1482" y="560" width="246" height="12" fill="none" stroke={POSTER_LINE} stroke-width="5" />
            </g>
            <rect width="1920" height="1080" fill={POSTER_BG} opacity={fade} />
        )
    }
}

/// 3-second loopable poster animation for social posts (see `poster-gif` bin).
pub struct PosterGifVideo {
    poster: PosterWave,
}

impl PosterGifVideo {
    pub fn new() -> Self {
        Self { poster: PosterWave }
    }
}

impl Default for PosterGifVideo {
    fn default() -> Self {
        Self::new()
    }
}

impl Video for PosterGifVideo {
    const FPS: usize = 30;
    const WIDTH: usize = WIDTH;
    const HEIGHT: usize = HEIGHT;

    fn duration(&self) -> Duration<'_> {
        Duration::Auto
    }

    fn audio(&self) -> AudioMap<'_> {
        AudioMap::none()
    }

    fn define_scenes(&self) -> Scenes<'_> {
        Scenes::from(vec![&self.poster as &dyn Scene])
    }

    fn render_frame<'a>(&'a self, frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        fframes::svgr!(
            <svg xmlns="http://www.w3.org/2000/svg" width={WIDTH} height={HEIGHT} viewBox={format!("0 0 {WIDTH} {HEIGHT}")}>
                <rect width={WIDTH} height={HEIGHT} fill={POSTER_BG} />
                {ctx.render_scenes(&frame)}
            </svg>
        )
    }
}