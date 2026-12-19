//! Phone UI displays (Portrait & Landscape 50/50) clipped strictly to plate screen rects.

use fframes::{Svgr, svgr};

use crate::{
    plates::ScreenRect,
    tokens::{
        ACCENT_ON_PRIMARY, ACCENT_PRIMARY, ACCENT_SUBTLE, BG_CANVAS, BG_SURFACE,
        BG_SURFACE_ELEVATED, BG_SURFACE_SUBTLE, BORDER_DEFAULT, BORDER_STRONG, BORDER_SUBTLE,
        FAST, FG_MUTED, FG_PRIMARY, FG_SECONDARY, FONT_MONO, FONT_SANS, INSTANT,
        STATUS_DANGER, STATUS_DANGER_SUBTLE, STATUS_POSITIVE, STATUS_POSITIVE_SUBTLE,
        STATUS_WARNING, lerp_hex, lerpf, ramp,
    },
};

pub const T_PAIR_DONE: f32 = 2.0;
pub const T_MIC_TAP: f32 = 5.2;
pub const T_MUTE_TAP: f32 = 11.5;
pub const T_UNMUTE_TAP: f32 = 13.4;
pub const T_DSP_TAP: f32 = 15.8;
pub const T_PCAUDIO_TAP: f32 = 19.8;
pub const T_FADER_START: f32 = 20.4;
pub const T_FADER_END: f32 = 21.8;

/// Deterministic natural speech cadence envelope in `[0.0, 1.0]` for frame-accurate 60fps meters.
pub fn speech_envelope(t: f32) -> f32 {
    let phrase = ((t * 1.45).sin() * 0.5 + 0.5).powf(0.65);
    let syllable = ((t * 7.8 + 0.6).sin() * 0.5 + 0.5) * 0.65
        + ((t * 13.4 + 1.9).sin() * 0.5 + 0.5) * 0.35;
    let breath_s = (t * 0.62 + 0.3).sin();
    let gap_t = ((breath_s + 0.85) / 0.17).clamp(0.0, 1.0);
    let breath_gap = lerpf(0.18, 1.0, gap_t * gap_t * (3.0 - 2.0 * gap_t));
    (0.14 + 0.86 * phrase * syllable * breath_gap).clamp(0.08, 1.0)
}

/// Deterministic bar height `[0.0, 1.0]` for rolling 60fps LevelScope (`52` bars).
pub fn speech_bar(t: f32, idx: usize, total: usize) -> f32 {
    // Scroll leftward at ~28 bars/sec so waveform reads naturally across 60fps.
    let sample_t = (t - (total.saturating_sub(1 + idx)) as f32 * 0.036).max(0.0);
    let env = speech_envelope(sample_t);
    let harmonic = ((sample_t * 29.0 + idx as f32 * 0.37).sin() * 0.5 + 0.5) * 0.35
        + ((sample_t * 47.0).cos() * 0.5 + 0.5) * 0.15;
    (env * (0.55 + harmonic)).clamp(0.06, 0.98)
}

/// Instantaneous dBFS readout corresponding to live speech.
pub fn speech_dbfs(t: f32) -> f32 {
    let env = speech_envelope(t);
    lerpf(-28.4, -8.2, env)
}

/// Returns `[0.0, 1.0]` mute state (0.0 = live, 1.0 = muted) with 80ms instant polarity transition.
pub fn mute_factor(t: f32) -> f32 {
    if t < T_MUTE_TAP {
        0.0
    } else if t < T_UNMUTE_TAP {
        ramp(t, T_MUTE_TAP, INSTANT)
    } else {
        1.0 - ramp(t, T_UNMUTE_TAP, INSTANT)
    }
}

/// Returns `[0.0, 1.0]` mic active state (0.0 = off, 1.0 = active).
pub fn mic_active_factor(t: f32) -> f32 {
    ramp(t, T_MIC_TAP, FAST)
}

/// Returns `[0.0, 1.0]` DSP (DFN3 + 3-Band EQ) activation.
pub fn dsp_factor(t: f32) -> f32 {
    ramp(t, T_DSP_TAP, FAST)
}

/// Returns `[0.0, 1.0]` PC Audio listening activation.
pub fn pc_audio_factor(t: f32) -> f32 {
    ramp(t, T_PCAUDIO_TAP, FAST)
}

/// Volume fader normalized value (`0.65` -> `1.00` during Act 5).
pub fn fader_level(t: f32) -> f32 {
    let p = ramp(t, T_FADER_START, T_FADER_END - T_FADER_START);
    lerpf(0.65, 1.0, p)
}

/// Subtle concentric tap ripple indicator (pure cubic decelerate, zero overshoot).
pub fn tap_ripple(t: f32, cx: f32, cy: f32, tap_time: f32, color: &'static str) -> Svgr<'static> {
    let dt = t - tap_time;
    if !(0.0..=0.42).contains(&dt) {
        return Svgr::empty();
    }
    let p = ramp(t, tap_time, 0.42);
    let r_outer = lerpf(6.0, 34.0, p);
    let r_inner = lerpf(3.0, 18.0, p);
    let alpha_outer = ((1.0 - p) * 0.72).clamp(0.0, 1.0);
    let alpha_inner = ((1.0 - p) * 0.90).clamp(0.0, 1.0);

    svgr!(
        <g>
            <circle cx={cx} cy={cy} r={r_outer} fill="none" stroke={color} stroke-width="2" opacity={alpha_outer} />
            <circle cx={cx} cy={cy} r={r_inner} fill={color} opacity={alpha_inner * 0.28} />
            <circle cx={cx} cy={cy} r="5" fill={color} opacity={alpha_inner} />
        </g>
    )
}

fn format_elapsed(seconds: f32) -> String {
    let s = seconds.max(0.0).floor() as u32;
    let hh = s / 3600;
    let mm = (s % 3600) / 60;
    let ss = s % 60;
    format!("{hh:02}:{mm:02}:{ss:02}")
}

/// Render the LevelScope (52 crisp vertical bars) inside a given box.
fn render_level_scope(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    t: f32,
    mic_on: f32,
    muted: f32,
    dsp_on: f32,
) -> Svgr<'static> {
    const BARS: usize = 52;
    let pad_x = 10.0_f32;
    let inner_w = w - pad_x * 2.0;
    let step = inner_w / BARS as f32;
    let bar_w = (step * 0.62).max(1.5);
    let baseline_y = y + h - 10.0;
    let max_bar_h = h - 20.0;

    let live_scale = (mic_on * (1.0 - muted)).clamp(0.0, 1.0);

    let bar_svgs: Vec<Svgr<'static>> = (0..BARS)
        .map(|i| {
            let bx = x + pad_x + i as f32 * step;
            let raw_amp = speech_bar(t, i, BARS);
            // Subtle noise jitter in raw mode vs cleaner floor with DFN3.
            let floor_jitter = if dsp_on < 0.5 {
                ((t * 43.0 + i as f32 * 1.9).sin() * 0.5 + 0.5) * 0.08 * (1.0 - dsp_on)
            } else {
                0.0
            };
            let amp = (raw_amp + floor_jitter).clamp(0.06, 0.98);
            let bh = if mic_on < 0.02 {
                2.0
            } else {
                lerpf(2.0, max_bar_h * amp, live_scale).max(2.0)
            };
            let by = baseline_y - bh;
            let fill = if mic_on < 0.02 {
                BORDER_SUBTLE.to_owned()
            } else if muted > 0.5 {
                STATUS_DANGER.to_owned()
            } else if amp > 0.86 {
                STATUS_WARNING.to_owned()
            } else if amp > 0.55 {
                STATUS_POSITIVE.to_owned()
            } else {
                ACCENT_PRIMARY.to_owned()
            };
            let opacity = if mic_on < 0.02 {
                0.7
            } else if muted > 0.5 {
                0.35
            } else {
                0.95
            };
            svgr!(
                <rect x={bx} y={by} width={bar_w} height={bh} rx="1" fill={fill} opacity={opacity} />
            )
        })
        .collect();

    // -48 dBFS danger datum line illuminates on mute.
    let datum_color = if muted > 0.3 {
        lerp_hex(BORDER_SUBTLE, STATUS_DANGER, muted)
    } else {
        BORDER_SUBTLE.to_owned()
    };
    let datum_opacity = lerpf(0.55, 0.95, muted);

    svgr!(
        <g>
            <rect x={x} y={y} width={w} height={h} rx="10" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1" />
            <line x1={x + 8.0} y1={y + h * 0.35} x2={x + w - 8.0} y2={y + h * 0.35} stroke={BORDER_SUBTLE} stroke-width="0.7" opacity="0.45" />
            <line x1={x + 8.0} y1={baseline_y} x2={x + w - 8.0} y2={baseline_y} stroke={datum_color} stroke-width={lerpf(1.0, 1.8, muted)} opacity={datum_opacity} />
            {bar_svgs}
        </g>
    )
}

/// Portrait phone display rendered into canonical 300x664.44 coordinates and clipped to `rect`.
pub fn render_portrait_phone(t: f32, rect: ScreenRect, clip_id: &'static str) -> Svgr<'static> {
    let sx = rect.w / 300.0;
    let sy = rect.h / 664.443;

    let paired = ramp(t, T_PAIR_DONE, FAST);
    let mic_on = mic_active_factor(t);
    let muted = mute_factor(t);
    let dsp_on = dsp_factor(t);
    let pc_on = pc_audio_factor(t);
    let fader = fader_level(t);

    // Host capsule state
    let host_dot_color = if paired > 0.5 {
        lerp_hex(FG_MUTED, STATUS_POSITIVE, paired)
    } else {
        let pulse = (t * 4.0).sin() * 0.5 + 0.5;
        lerp_hex(BORDER_STRONG, FG_SECONDARY, pulse)
    };
    let host_border = lerp_hex(BORDER_SUBTLE, STATUS_POSITIVE_SUBTLE, paired);
    let host_text = if paired >= 0.45 { "beast" } else { "pairing..." };
    let host_text_color = lerp_hex(FG_MUTED, FG_PRIMARY, paired);

    // Mic card styling
    let mic_card_border = if muted > 0.05 {
        lerp_hex(ACCENT_PRIMARY, STATUS_DANGER, muted)
    } else {
        lerp_hex(BORDER_SUBTLE, ACCENT_PRIMARY, mic_on)
    };
    let mic_card_stroke_w = lerpf(1.2, 2.0, mic_on.max(muted));

    // Mic status pill
    let (mic_pill_bg, mic_pill_fg, mic_pill_label) = if mic_on < 0.4 {
        (BG_SURFACE_SUBTLE.to_owned(), FG_MUTED.to_owned(), "STANDBY")
    } else if muted > 0.5 {
        (STATUS_DANGER_SUBTLE.to_owned(), STATUS_DANGER.to_owned(), "MUTED")
    } else {
        (STATUS_POSITIVE_SUBTLE.to_owned(), STATUS_POSITIVE.to_owned(), "• LIVE")
    };

    // Elapsed timer keeps running even while muted in Act 3.
    let elapsed_secs = if t >= T_MIC_TAP { t - T_MIC_TAP } else { 0.0 };
    let timer_str = format_elapsed(elapsed_secs);
    let timer_color = if mic_on < 0.3 {
        FG_MUTED.to_owned()
    } else if muted > 0.5 {
        FG_SECONDARY.to_owned()
    } else {
        FG_PRIMARY.to_owned()
    };

    // monoHero dBFS readout
    let dbfs_str = if mic_on < 0.25 {
        "--.- dBFS".to_owned()
    } else if muted > 0.5 {
        "-48.0 dBFS".to_owned()
    } else {
        format!("{:.1} dBFS", speech_dbfs(t))
    };
    let dbfs_color = if mic_on < 0.25 {
        FG_MUTED.to_owned()
    } else if muted > 0.5 {
        STATUS_DANGER.to_owned()
    } else {
        FG_PRIMARY.to_owned()
    };

    // DSP Patch bar colors — clear active contrast even at thumbnail scale
    let direct_bg = lerp_hex(BG_SURFACE_ELEVATED, BG_SURFACE_SUBTLE, dsp_on);
    let direct_border = lerp_hex(BORDER_STRONG, BORDER_SUBTLE, dsp_on);
    let direct_fg = lerp_hex(FG_PRIMARY, FG_MUTED, dsp_on);
    let dsp_bg = lerp_hex(BG_SURFACE_SUBTLE, "#32684D", dsp_on);
    let dsp_border = lerp_hex(BORDER_SUBTLE, STATUS_POSITIVE, dsp_on);
    let dsp_fg = lerp_hex(FG_MUTED, "#C7F2D4", dsp_on);
    let dsp_sw = lerpf(1.0, 1.6, dsp_on);

    // Primary Mic Action Pad ("Start Mic" -> "Mute" -> "Unmute" -> "Mute")
    let pad_bg = if mic_on < 0.99 {
        lerp_hex(BG_SURFACE_ELEVATED, ACCENT_PRIMARY, mic_on)
    } else if muted > 0.01 {
        lerp_hex(ACCENT_PRIMARY, BG_SURFACE_SUBTLE, muted)
    } else {
        ACCENT_PRIMARY.to_owned()
    };
    let pad_border = if mic_on < 0.99 {
        lerp_hex(BORDER_DEFAULT, ACCENT_PRIMARY, mic_on)
    } else if muted > 0.01 {
        lerp_hex(ACCENT_PRIMARY, STATUS_DANGER, muted)
    } else {
        ACCENT_PRIMARY.to_owned()
    };
    let pad_stroke_w = if muted > 0.05 {
        lerpf(1.2, 2.2, muted)
    } else {
        1.2
    };
    let (pad_label, pad_fg) = if mic_on < 0.45 {
        ("Start Mic", FG_PRIMARY.to_owned())
    } else if muted > 0.5 {
        ("Unmute", STATUS_DANGER.to_owned())
    } else {
        ("Mute", ACCENT_ON_PRIMARY.to_owned())
    };

    // PC Audio Card (bottom ~40%)
    let pc_card_bg = lerp_hex(BG_SURFACE, ACCENT_SUBTLE, pc_on);
    let pc_card_border = lerp_hex(BORDER_SUBTLE, ACCENT_PRIMARY, pc_on);
    let pc_card_sw = lerpf(1.2, 2.0, pc_on);
    let pc_pill_bg = lerp_hex(BG_SURFACE_SUBTLE, STATUS_POSITIVE_SUBTLE, pc_on);
    let pc_pill_fg = lerp_hex(FG_MUTED, STATUS_POSITIVE, pc_on);
    let pc_pill_label = if pc_on > 0.5 { "• LISTENING" } else { "IDLE" };
    let pc_btn_bg = lerp_hex(BG_SURFACE_ELEVATED, ACCENT_PRIMARY, pc_on);
    let pc_btn_fg = if pc_on > 0.5 { ACCENT_ON_PRIMARY } else { FG_PRIMARY };
    let pc_btn_label = if pc_on > 0.5 { "Stop PC Audio" } else { "Start PC Audio" };

    // Fader geometry (track x=28..272, width=244, 100% detent at x=254)
    let fader_track_x = 28.0_f32;
    let fader_track_w = 244.0_f32;
    let fader_y = 540.0_f32;
    let detent_x = fader_track_x + fader_track_w - 14.0;
    let thumb_x = lerpf(fader_track_x + 12.0, detent_x, fader);
    let fader_fill_w = (thumb_x - fader_track_x).max(2.0);
    let at_detent = ramp(fader, 0.96, 0.04);
    let detent_color = lerp_hex(BORDER_STRONG, STATUS_POSITIVE, at_detent);
    let fader_pct = (fader * 100.0).round() as u32;

    // Touch indicator on fader while sliding (20.4s..21.8s)
    let touch_active = if (T_FADER_START..=T_FADER_END + 0.15).contains(&t) {
        let fade_in = ramp(t, T_FADER_START, 0.1);
        let fade_out = 1.0 - ramp(t, T_FADER_END, 0.15);
        (fade_in * fade_out).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Stereo L/R mini bars inside PC Audio card when listening
    let stereo_l = if pc_on > 0.05 {
        lerpf(4.0, 170.0 * (0.45 + 0.5 * ((t * 9.2).sin() * 0.5 + 0.5)), pc_on)
    } else {
        4.0
    };
    let stereo_r = if pc_on > 0.05 {
        lerpf(4.0, 170.0 * (0.45 + 0.5 * ((t * 10.6 + 0.8).sin() * 0.5 + 0.5)), pc_on)
    } else {
        4.0
    };

    // Tap ripples on the phone controls
    let ripple_mic = tap_ripple(t, 150.0, 355.0, T_MIC_TAP, STATUS_POSITIVE);
    let ripple_mute = tap_ripple(t, 150.0, 355.0, T_MUTE_TAP, STATUS_DANGER);
    let ripple_unmute = tap_ripple(t, 150.0, 355.0, T_UNMUTE_TAP, STATUS_POSITIVE);
    let ripple_dsp = tap_ripple(t, 186.0, 297.0, T_DSP_TAP, STATUS_POSITIVE);
    let ripple_pcaudio = tap_ripple(t, 150.0, 608.0, T_PCAUDIO_TAP, STATUS_POSITIVE);

    svgr!(
        <g>
            <defs>
                <clipPath id={clip_id}>
                    <rect x={rect.x} y={rect.y} width={rect.w} height={rect.h} rx={rect.rx} ry={rect.rx} />
                </clipPath>
            </defs>
            <g clip-path={format!("url(#{clip_id})")}>
                <g transform={format!("translate({:.3} {:.3}) scale({:.5} {:.5})", rect.x, rect.y, sx, sy)}>
                    // Phone screen canvas
                    <rect x="0" y="0" width="300" height="664.443" fill={BG_CANVAS} />

                    // Top bar: omamic wordmark + host capsule
                    <circle cx="24" cy="30" r="5" fill={ACCENT_PRIMARY} />
                    <text x="36" y="35" font-family={FONT_SANS} font-weight="700" font-size="16" fill={FG_PRIMARY}>"omamic"</text>

                    <rect x="176" y="17" width="110" height="26" rx="13" fill={BG_SURFACE_SUBTLE} stroke={host_border} stroke-width="1.2" />
                    <circle cx="192" cy="30" r="4" fill={host_dot_color} />
                    <text x="203" y="34" font-family={FONT_MONO} font-weight="500" font-size="11.5" fill={host_text_color}>{host_text}</text>

                    // MICROPHONE CARD (top ~54%)
                    <rect x="14" y="56" width="272" height="334" rx="16" fill={BG_SURFACE} stroke={mic_card_border} stroke-width={mic_card_stroke_w} />
                    <text x="28" y="80" font-family={FONT_MONO} font-weight="500" font-size="10.5" letter-spacing="1.4" fill={FG_SECONDARY}>"MICROPHONE"</text>

                    <rect x="200" y="66" width="72" height="20" rx="10" fill={mic_pill_bg} />
                    <text x="236" y="80" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="10" fill={mic_pill_fg}>{mic_pill_label}</text>

                    // Elapsed timer & monoHero dBFS
                    <text x="28" y="114" font-family={FONT_MONO} font-weight="500" font-size="15" fill={timer_color}>{timer_str}</text>
                    <text x="272" y="115" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="18" fill={dbfs_color}>{dbfs_str}</text>

                    // Rolling 60fps LevelScope (52 crisp vertical bars)
                    {render_level_scope(26.0, 130.0, 248.0, 136.0, t, mic_on, muted, dsp_on)}

                    // DSP Patch Bar
                    <rect x="26" y="281" width="74" height="30" rx="8" fill={direct_bg} stroke={direct_border} stroke-width="1.1" />
                    <text x="63" y="300" text-anchor="middle" font-family={FONT_MONO} font-weight="500" font-size="11" fill={direct_fg}>"Direct"</text>

                    <rect x="108" y="281" width="72" height="30" rx="8" fill={dsp_bg.clone()} stroke={dsp_border.clone()} stroke-width={dsp_sw} />
                    <text x="144" y="300" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="11" fill={dsp_fg.clone()}>"DFN3"</text>

                    <rect x="188" y="281" width="86" height="30" rx="8" fill={dsp_bg} stroke={dsp_border} stroke-width={dsp_sw} />
                    <text x="231" y="300" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="11" fill={dsp_fg}>"3-Band EQ"</text>

                    // Primary Mic Pad
                    <rect x="26" y="326" width="248" height="50" rx="12" fill={pad_bg} stroke={pad_border} stroke-width={pad_stroke_w} />
                    <text x="150" y="357" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="16" fill={pad_fg}>{pad_label}</text>

                    // PC AUDIO CARD (bottom ~40%)
                    <rect x="14" y="404" width="272" height="244" rx="16" fill={pc_card_bg} stroke={pc_card_border} stroke-width={pc_card_sw} />
                    <text x="28" y="428" font-family={FONT_MONO} font-weight="500" font-size="10.5" letter-spacing="1.4" fill={FG_SECONDARY}>"PC AUDIO"</text>

                    <rect x="180" y="414" width="92" height="20" rx="10" fill={pc_pill_bg} />
                    <text x="226" y="428" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="10" fill={pc_pill_fg}>{pc_pill_label}</text>

                    // Stereo L/R bars
                    <text x="28" y="458" font-family={FONT_MONO} font-weight="500" font-size="10" fill={FG_MUTED}>"L"</text>
                    <rect x="44" y="450" width="228" height="8" rx="4" fill={BG_SURFACE_SUBTLE} />
                    <rect x="44" y="450" width={stereo_l} height="8" rx="4" fill={if pc_on > 0.3 { STATUS_POSITIVE } else { BORDER_DEFAULT }} />

                    <text x="28" y="476" font-family={FONT_MONO} font-weight="500" font-size="10" fill={FG_MUTED}>"R"</text>
                    <rect x="44" y="468" width="228" height="8" rx="4" fill={BG_SURFACE_SUBTLE} />
                    <rect x="44" y="468" width={stereo_r} height="8" rx="4" fill={if pc_on > 0.3 { FG_SECONDARY } else { BORDER_DEFAULT }} />

                    // Volume PrecisionFader + 100% detent notch
                    <text x="28" y="514" font-family={FONT_MONO} font-weight="500" font-size="10.5" fill={FG_MUTED}>"IEM VOLUME"</text>
                    <text x="272" y="514" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="12" fill={if at_detent > 0.5 { STATUS_POSITIVE } else { FG_PRIMARY }}>{format!("{fader_pct}%")}</text>

                    <rect x={fader_track_x} y={fader_y - 3.0} width={fader_track_w} height="6" rx="3" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1" />
                    <rect x={fader_track_x} y={fader_y - 3.0} width={fader_fill_w} height="6" rx="3" fill={lerp_hex(BORDER_STRONG, ACCENT_PRIMARY, pc_on)} />

                    // Detent notch highlight at 100%
                    <rect x={detent_x - 2.0} y={fader_y - 11.0} width="4" height="22" rx="2" fill={detent_color} />
                    <circle cx={thumb_x} cy={fader_y} r="9.5" fill={FG_PRIMARY} stroke={if at_detent > 0.5 { STATUS_POSITIVE } else { BG_CANVAS }} stroke-width="2" />

                    // Subtle fader touch ring during slide
                    <circle cx={thumb_x} cy={fader_y} r="17" fill="none" stroke={STATUS_POSITIVE} stroke-width="1.6" opacity={touch_active * 0.85} />
                    <circle cx={thumb_x} cy={fader_y} r="12" fill={STATUS_POSITIVE} opacity={touch_active * 0.22} />

                    // Start / Stop PC Audio Pad
                    <rect x="26" y="582" width="248" height="48" rx="12" fill={pc_btn_bg} stroke={if pc_on > 0.5 { ACCENT_PRIMARY } else { BORDER_DEFAULT }} stroke-width="1.2" />
                    <text x="150" y="612" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="15.5" fill={pc_btn_fg}>{pc_btn_label}</text>

                    // Tap ripples
                    {ripple_mic}
                    {ripple_mute}
                    {ripple_unmute}
                    {ripple_dsp}
                    {ripple_pcaudio}
                </g>
            </g>
        </g>
    )
}

/// Centered 50/50 Landscape Desk-Stand phone display (Act 5: 22.8s..25.5s).
/// Both Microphone LIVE (left) and PC Audio LISTENING (right) run live at 60fps.
pub fn render_landscape_phone(t: f32, rect: ScreenRect, clip_id: &'static str) -> Svgr<'static> {
    let sx = rect.w / 1010.0;
    let sy = rect.h / 456.02;

    let elapsed_secs = (t - T_MIC_TAP).max(0.0);
    let timer_str = format_elapsed(elapsed_secs);
    let dbfs_str = format!("{:.1} dBFS", speech_dbfs(t));

    // Stereo L/R meters live at 60fps
    let l_w = 340.0 * (0.48 + 0.48 * ((t * 8.6).sin() * 0.5 + 0.5));
    let r_w = 340.0 * (0.46 + 0.48 * ((t * 9.9 + 1.1).sin() * 0.5 + 0.5));

    svgr!(
        <g>
            <defs>
                <clipPath id={clip_id}>
                    <rect x={rect.x} y={rect.y} width={rect.w} height={rect.h} rx={rect.rx} ry={rect.rx} />
                </clipPath>
            </defs>
            <g clip-path={format!("url(#{clip_id})")}>
                <g transform={format!("translate({:.3} {:.3}) scale({:.5} {:.5})", rect.x, rect.y, sx, sy)}>
                    <rect x="0" y="0" width="1010" height="456.02" fill={BG_CANVAS} />

                    // Top status bar
                    <circle cx="34" cy="29" r="7" fill={ACCENT_PRIMARY} />
                    <text x="50" y="36" font-family={FONT_SANS} font-weight="700" font-size="22" fill={FG_PRIMARY}>"omamic"</text>

                    <rect x="742" y="13" width="244" height="32" rx="16" fill={BG_SURFACE_SUBTLE} stroke={STATUS_POSITIVE_SUBTLE} stroke-width="1.4" />
                    <circle cx="762" cy="29" r="5" fill={STATUS_POSITIVE} />
                    <text x="776" y="34" font-family={FONT_MONO} font-weight="500" font-size="14" fill={FG_PRIMARY}>"beast · 4.8 ms · QUIC"</text>

                    // LEFT 50%: MICROPHONE LIVE
                    <rect x="24" y="60" width="470" height="374" rx="18" fill={BG_SURFACE} stroke={ACCENT_PRIMARY} stroke-width="2.2" />
                    <text x="46" y="92" font-family={FONT_MONO} font-weight="500" font-size="14" letter-spacing="1.8" fill={FG_SECONDARY}>"MICROPHONE"</text>

                    <rect x="378" y="74" width="94" height="26" rx="13" fill={STATUS_POSITIVE_SUBTLE} />
                    <text x="425" y="92" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="13" fill={STATUS_POSITIVE}>"• LIVE"</text>

                    <text x="46" y="136" font-family={FONT_MONO} font-weight="500" font-size="21" fill={FG_PRIMARY}>{timer_str}</text>
                    <text x="472" y="137" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="24" fill={FG_PRIMARY}>{dbfs_str}</text>

                    {render_level_scope(44.0, 154.0, 430.0, 146.0, t, 1.0, 0.0, 1.0)}

                    // DSP active pills
                    <rect x="44" y="316" width="124" height="32" rx="8" fill="#32684D" stroke={STATUS_POSITIVE} stroke-width="1.5" />
                    <text x="106" y="337" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="13" fill="#C7F2D4">"DFN3 ON"</text>
                    <rect x="180" y="316" width="144" height="32" rx="8" fill="#32684D" stroke={STATUS_POSITIVE} stroke-width="1.5" />
                    <text x="252" y="337" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="13" fill="#C7F2D4">"3-BAND EQ"</text>

                    <rect x="44" y="362" width="430" height="52" rx="13" fill={ACCENT_PRIMARY} />
                    <text x="259" y="395" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="21" fill={ACCENT_ON_PRIMARY}>"Mute"</text>

                    // RIGHT 50%: PC AUDIO LISTENING
                    <rect x="516" y="60" width="470" height="374" rx="18" fill={ACCENT_SUBTLE} stroke={ACCENT_PRIMARY} stroke-width="2.2" />
                    <text x="538" y="92" font-family={FONT_MONO} font-weight="500" font-size="14" letter-spacing="1.8" fill={FG_SECONDARY}>"PC AUDIO"</text>

                    <rect x="836" y="74" width="128" height="26" rx="13" fill={STATUS_POSITIVE_SUBTLE} />
                    <text x="900" y="92" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="13" fill={STATUS_POSITIVE}>"• LISTENING"</text>

                    // Stereo L/R live meters
                    <text x="538" y="146" font-family={FONT_MONO} font-weight="500" font-size="13" fill={FG_SECONDARY}>"STEREO IEM OUT · 48 kHz"</text>
                    <text x="538" y="182" font-family={FONT_MONO} font-weight="500" font-size="14" fill={FG_MUTED}>"L"</text>
                    <rect x="566" y="168" width="398" height="14" rx="7" fill={BG_SURFACE_SUBTLE} />
                    <rect x="566" y="168" width={l_w.max(6.0)} height="14" rx="7" fill={STATUS_POSITIVE} />

                    <text x="538" y="216" font-family={FONT_MONO} font-weight="500" font-size="14" fill={FG_MUTED}>"R"</text>
                    <rect x="566" y="202" width="398" height="14" rx="7" fill={BG_SURFACE_SUBTLE} />
                    <rect x="566" y="202" width={r_w.max(6.0)} height="14" rx="7" fill={FG_SECONDARY} />

                    // PrecisionFader locked at 100% detent
                    <text x="538" y="274" font-family={FONT_MONO} font-weight="500" font-size="14" fill={FG_SECONDARY}>"VOLUME DETENT"</text>
                    <text x="964" y="274" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="17" fill={STATUS_POSITIVE}>"100%"</text>

                    <rect x="538" y="294" width="426" height="10" rx="5" fill={BG_SURFACE_SUBTLE} />
                    <rect x="538" y="294" width="406" height="10" rx="5" fill={ACCENT_PRIMARY} />
                    <rect x="942" y="282" width="6" height="34" rx="3" fill={STATUS_POSITIVE} />
                    <circle cx="945" cy="299" r="13" fill={FG_PRIMARY} stroke={STATUS_POSITIVE} stroke-width="2.5" />

                    <rect x="538" y="362" width="426" height="52" rx="13" fill={ACCENT_PRIMARY} />
                    <text x="751" y="395" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="21" fill={ACCENT_ON_PRIMARY}>"Stop PC Audio"</text>
                </g>
            </g>
        </g>
    )
}
