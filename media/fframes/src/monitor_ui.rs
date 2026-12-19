//! Monitor screen UIs for Acts 1-5, strictly clipped to plate monitorScreen rects.

use fframes::{FFramesContext, Svgr, svgr};

use crate::{
    phone_ui::{T_PAIR_DONE, dsp_factor, mute_factor, pc_audio_factor, speech_envelope},
    plates::ScreenRect,
    tokens::{
        ACCENT_ON_PRIMARY, ACCENT_PRIMARY, BG_CANVAS, BG_SURFACE, BG_SURFACE_ELEVATED,
        BG_SURFACE_SUBTLE, BORDER_DEFAULT, BORDER_STRONG, BORDER_SUBTLE, FAST, FG_MUTED,
        FG_PRIMARY, FG_SECONDARY, FONT_MONO, FONT_SANS, NORMAL, STATUS_DANGER,
        STATUS_DANGER_SUBTLE, STATUS_POSITIVE, STATUS_POSITIVE_SUBTLE, STATUS_WARNING, lerp_hex,
        lerpf, ramp,
    },
};

const DICTATION_TEXT: &str = "Refactor the reconnect loop to drop zero frames on wake...";
const T_DICTATION_START: f32 = 5.35;
const T_DICTATION_END: f32 = 9.3;

/// Render the monitor screen in canonical `1070 x 601.875` (16:9) coordinates clipped to `rect`.
pub fn render_monitor_ui<'a>(
    t: f32,
    rect: ScreenRect,
    clip_id: &'static str,
    ctx: &FFramesContext<'a, '_>,
) -> Svgr<'a> {
    let sx = rect.w / 1070.0;
    let sy = rect.h / 601.875;

    let content = if t < 4.5 {
        render_act1_pairing(t)
    } else if t < 9.5 {
        let cross = ramp(t, 4.5, FAST);
        if cross < 0.999 {
            let prev = render_act1_pairing(4.499);
            let next = render_act2_dictation(t);
            svgr!(
                <g>
                    <g opacity={1.0 - cross}>{prev}</g>
                    <g opacity={cross}>{next}</g>
                </g>
            )
        } else {
            render_act2_dictation(t)
        }
    } else if t < 14.5 {
        let cross = ramp(t, 9.5, FAST);
        if cross < 0.999 {
            let prev = render_act2_dictation(9.499);
            let next = render_act3_tactical_hud(t, ctx);
            svgr!(
                <g>
                    <g opacity={1.0 - cross}>{prev}</g>
                    <g opacity={cross}>{next}</g>
                </g>
            )
        } else {
            render_act3_tactical_hud(t, ctx)
        }
    } else if t < 19.0 {
        let cross = ramp(t, 14.5, FAST);
        if cross < 0.999 {
            let prev = render_act3_tactical_hud(14.499, ctx);
            let next = render_act4_obs_dsp(t);
            svgr!(
                <g>
                    <g opacity={1.0 - cross}>{prev}</g>
                    <g opacity={cross}>{next}</g>
                </g>
            )
        } else {
            render_act4_obs_dsp(t)
        }
    } else {
        render_act5_game_viewport(t, ctx)
    };

    svgr!(
        <g>
            <defs>
                <clipPath id={clip_id}>
                    <rect x={rect.x} y={rect.y} width={rect.w} height={rect.h} rx={rect.rx} ry={rect.rx} />
                </clipPath>
            </defs>
            <g clip-path={format!("url(#{clip_id})")}>
                <g transform={format!("translate({:.3} {:.3}) scale({:.5} {:.5})", rect.x, rect.y, sx, sy)}>
                    <rect x="0" y="0" width="1070" height="601.875" fill={BG_SURFACE_SUBTLE} />
                    {content}
                </g>
            </g>
        </g>
    )
}

/// Act 1 (0.0s..4.5s): Clean dark desktop + omamic local pairing card connecting -> connected at t=2.0s.
fn render_act1_pairing(t: f32) -> Svgr<'static> {
    let connected = ramp(t, T_PAIR_DONE, FAST);
    let scan_progress = if t < T_PAIR_DONE {
        (t / T_PAIR_DONE).clamp(0.05, 0.96)
    } else {
        1.0
    };
    let card_border = lerp_hex(BORDER_DEFAULT, ACCENT_PRIMARY, connected);
    let status_bg = lerp_hex(BG_SURFACE_SUBTLE, STATUS_POSITIVE_SUBTLE, connected);
    let status_fg = lerp_hex(FG_MUTED, STATUS_POSITIVE, connected);
    let status_label = if connected >= 0.45 {
        "beast · 4.8 ms · QUIC"
    } else {
        "Scanning local QUIC..."
    };
    let sub_label = if connected >= 0.45 {
        "Encrypted LAN tunnel ready · 48 kHz 24-bit"
    } else {
        "Discovering omamic mobile node on local subnet"
    };
    let bar_w = lerpf(40.0, 444.0, scan_progress).max(2.0);

    svgr!(
        <g>
            // Subtle desktop grid lines
            <line x1="0" y1="36" x2="1070" y2="36" stroke={BORDER_SUBTLE} stroke-width="1" />
            <rect x="0" y="0" width="1070" height="36" fill={BG_CANVAS} />
            <text x="22" y="23" font-family={FONT_MONO} font-weight="500" font-size="12" fill={FG_MUTED}>"beast · archlinux · omamic-daemon"</text>
            <text x="1048" y="23" text-anchor="end" font-family={FONT_MONO} font-weight="500" font-size="12" fill={FG_SECONDARY}>"QUIC :4840"</text>

            // Centered local pairing card
            <rect x="265" y="152" width="540" height="296" rx="16" fill={BG_SURFACE} stroke={card_border} stroke-width="1.8" />
            <circle cx="306" cy="196" r="10" fill={ACCENT_PRIMARY} />
            <text x="328" y="203" font-family={FONT_SANS} font-weight="700" font-size="22" fill={FG_PRIMARY}>"omamic Desktop"</text>
            <text x="306" y="232" font-family={FONT_MONO} font-weight="400" font-size="13" fill={FG_MUTED}>{sub_label}</text>

            // Status capsule
            <rect x="306" y="260" width="458" height="48" rx="12" fill={status_bg} stroke={lerp_hex(BORDER_SUBTLE, ACCENT_PRIMARY, connected)} stroke-width="1.2" />
            <circle cx="332" cy="284" r="5.5" fill={if connected >= 0.45 { status_fg.clone() } else { "none".to_owned() }} stroke={status_fg.clone()} stroke-width="1.8" />
            <text x="348" y="290" font-family={FONT_MONO} font-weight="700" font-size="17" fill={status_fg.clone()}>{status_label}</text>

            // Device details row
            <rect x="306" y="328" width="458" height="58" rx="10" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1" />
            <text x="326" y="354" font-family={FONT_SANS} font-weight="500" font-size="16" fill={FG_PRIMARY}>"Desk Phone · USB / LAN"</text>
            <text x="326" y="374" font-family={FONT_MONO} font-weight="400" font-size="12" fill={FG_MUTED}>"AES-GCM · Zero cloud relay"</text>
            <text x="744" y="363" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="13" fill={status_fg}>{if connected >= 0.45 { "PAIRED" } else { "SYNC" }}</text>

            // Progress track
            <rect x="313" y="406" width="444" height="6" rx="3" fill={BG_SURFACE_SUBTLE} />
            <rect x="313" y="406" width={bar_w} height="6" rx="3" fill={lerp_hex(ACCENT_PRIMARY, STATUS_POSITIVE, connected)} />
        </g>
    )
}

/// Act 2 (4.5s..9.5s): Clean dark AI coding prompt bar typing in real time.
fn render_act2_dictation(t: f32) -> Svgr<'static> {
    let mic_live = ramp(t, 5.2, FAST);
    let env = speech_envelope(t) * mic_live;

    let chars_total = DICTATION_TEXT.chars().count();
    let typing_p = if t < T_DICTATION_START {
        0.0
    } else {
        ((t - T_DICTATION_START) / (T_DICTATION_END - T_DICTATION_START)).clamp(0.0, 1.0)
    };
    let typing_pos = (chars_total as f32) * typing_p;
    let visible_chars = typing_pos.floor() as usize;
    let next_char_op = if visible_chars < chars_total && typing_p > 0.0 {
        let f = typing_pos.fract();
        let inv = 1.0 - f;
        1.0 - inv * inv * inv
    } else {
        0.0
    };
    let display_count = if next_char_op > 0.02 {
        (visible_chars + 1).min(chars_total)
    } else {
        visible_chars
    };
    let typed: String = DICTATION_TEXT.chars().take(display_count).collect();

    // Split cleanly at a word boundary so it fits comfortably inside the prompt box.
    const LINE1_WRAP: usize = 31; // "Refactor the reconnect loop to "
    let (l1_full, l1_tail, l2_full, l2_tail): (String, String, String, String) =
        if display_count <= LINE1_WRAP {
            let full_n = visible_chars.min(display_count);
            let mut split_b = typed.len();
            if let Some((idx, _)) = typed.char_indices().nth(full_n) {
                split_b = idx;
            }
            (
                typed[..split_b].to_owned(),
                typed[split_b..].to_owned(),
                String::new(),
                String::new(),
            )
        } else {
            let mut wrap_b = typed.len();
            if let Some((idx, _)) = typed.char_indices().nth(LINE1_WRAP) {
                wrap_b = idx;
            }
            let l1 = &typed[..wrap_b];
            let l2 = &typed[wrap_b..];
            let full_l2 = visible_chars.saturating_sub(LINE1_WRAP).min(l2.chars().count());
            let mut l2_split = l2.len();
            if let Some((idx, _)) = l2.char_indices().nth(full_l2) {
                l2_split = idx;
            }
            (
                l1.to_owned(),
                String::new(),
                l2[..l2_split].to_owned(),
                l2[l2_split..].to_owned(),
            )
        };

    let mini_bars: Vec<Svgr<'static>> = (0..14)
        .map(|i| {
            let phase = ((t * 14.0 + i as f32 * 0.7).sin() * 0.5 + 0.5) * env;
            let h = lerpf(3.0, 20.0, phase).max(2.0);
            let bx = 768.0 + i as f32 * 7.5;
            let by = 186.0 - h * 0.5;
            svgr!(<rect x={bx} y={by} width="4" height={h} rx="2" fill={if mic_live > 0.5 { STATUS_POSITIVE } else { FG_MUTED }} />)
        })
        .collect();

    let placeholder_op = (1.0 - ramp(t, T_DICTATION_START - 0.12, 0.16)).clamp(0.0, 1.0);
    let cursor_pulse = 0.35 + 0.65 * ((t * 4.5).sin() * 0.5 + 0.5);
    let cursor_op = (placeholder_op * cursor_pulse).clamp(0.0, 1.0);

    svgr!(
        <g>
            // Subtle dark editor background blocks
            <rect x="0" y="0" width="1070" height="36" fill={BG_CANVAS} />
            <text x="24" y="23" font-family={FONT_MONO} font-weight="500" font-size="12" fill={FG_MUTED}>"crates/transport/src/session.rs — AI Assistant"</text>

            // Faint code context lines in background
            <rect x="76" y="74" width="380" height="10" rx="5" fill={BG_SURFACE} opacity="0.45" />
            <rect x="76" y="96" width="520" height="10" rx="5" fill={BG_SURFACE} opacity="0.35" />
            <rect x="76" y="118" width="290" height="10" rx="5" fill={BG_SURFACE} opacity="0.3" />

            // AI Coding Prompt Bar
            <rect x="135" y="148" width="800" height="310" rx="18" fill={BG_SURFACE} stroke={lerp_hex(BORDER_DEFAULT, ACCENT_PRIMARY, mic_live)} stroke-width="2" />

            // Header with live omamic Mic pill + mini waveform
            <rect x="167" y="170" width="256" height="32" rx="16" fill={lerp_hex(BG_SURFACE_SUBTLE, STATUS_POSITIVE_SUBTLE, mic_live)} />
            <circle cx="187" cy="186" r="5" fill={lerp_hex(FG_MUTED, STATUS_POSITIVE, mic_live)} />
            <text x="200" y="191" font-family={FONT_MONO} font-weight="700" font-size="14" fill={lerp_hex(FG_MUTED, STATUS_POSITIVE, mic_live)}>"omamic Mic · 4.8 ms"</text>

            {mini_bars}

            // Input area
            <rect x="167" y="222" width="736" height="156" rx="12" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1.2" />
            <g opacity={placeholder_op}>
                <text x="195" y="270" font-family={FONT_SANS} font-weight="500" font-size="27" fill={FG_MUTED}>"Speak to dictate prompt..."</text>
                <rect x="192" y="246" width="3" height="30" rx="1.5" fill={STATUS_POSITIVE} opacity={cursor_op} />
            </g>
            <g>
                <text x="195" y="276" font-family={FONT_SANS} font-weight="500" font-size="28" fill={FG_PRIMARY}>
                    {l1_full}<tspan fill-opacity={next_char_op}>{l1_tail}</tspan>
                </text>
                <text x="195" y="322" font-family={FONT_SANS} font-weight="500" font-size="28" fill={FG_PRIMARY}>
                    {l2_full}<tspan fill-opacity={next_char_op}>{l2_tail}</tspan>
                </text>
            </g>

            // Bottom prompt toolbar
            <text x="167" y="420" font-family={FONT_MONO} font-weight="400" font-size="13" fill={FG_MUTED}>"LOCAL VOICE -> CODE AGENT · ZERO CLOUD STT"</text>
            <rect x="783" y="396" width="120" height="38" rx="10" fill={lerp_hex(BG_SURFACE_ELEVATED, ACCENT_PRIMARY, ramp(typing_p, 0.85, 0.15))} />
            <text x="833" y="421" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="15" fill={if typing_p > 0.9 { ACCENT_ON_PRIMARY } else { FG_PRIMARY }}>"Send"</text>
            <path d="M 868 409 L 868 417 L 857 417 M 860 414 L 857 417 L 860 420" fill="none" stroke={if typing_p > 0.9 { ACCENT_ON_PRIMARY } else { FG_PRIMARY }} stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
        </g>
    )
}

/// Act 3 (9.5s..14.5s): Real Valorant gameplay + osaka-jade squad voice overlay synced to mute at 11.50s.
fn render_act3_tactical_hud<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let muted = mute_factor(t);
    let speaking = (1.0 - muted).clamp(0.0, 1.0);
    let env = speech_envelope(t) * speaking;

    let marv_bg = lerp_hex(BG_SURFACE, BG_SURFACE_SUBTLE, muted);
    let marv_border = lerp_hex(ACCENT_PRIMARY, STATUS_DANGER, muted);
    let marv_ring = lerp_hex(STATUS_POSITIVE, STATUS_DANGER, muted);
    let marv_status = if muted > 0.5 { "marv · Muted" } else { "marv · Speaking" };
    let marv_fg = lerp_hex(FG_PRIMARY, STATUS_DANGER, muted);

    let game_img = match ctx.get_image("game-valorant.png") {
        Some(img) => svgr!(
            <image href={img.href()} x="0" y="0" width="1070" height="601.875" preserveAspectRatio="xMidYMid slice" />
        ),
        None => Svgr::empty(),
    };

    let marv_right_indicator = if muted > 0.5 {
        svgr!(
            <g opacity={((muted - 0.5) * 2.0).clamp(0.25, 1.0)}>
                <rect x="952" y="131" width="60" height="22" rx="11" fill={STATUS_DANGER_SUBTLE} stroke={STATUS_DANGER} stroke-width="1" />
                <text x="982" y="146" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="10.5" letter-spacing="0.6" fill={STATUS_DANGER}>
                    "MUTED"
                </text>
            </g>
        )
    } else {
        let voice_bars: Vec<Svgr<'static>> = (0..6)
            .map(|i| {
                let h = lerpf(4.0, 18.0, ((t * 16.0 + i as f32 * 0.9).sin() * 0.5 + 0.5) * env).max(3.0);
                svgr!(<rect x={974.0 + i as f32 * 7.0} y={142.0 - h * 0.5} width="4" height={h} rx="2" fill={marv_ring.clone()} opacity={0.95 * speaking} />)
            })
            .collect();
        svgr!(<g>{voice_bars}</g>)
    };

    svgr!(
        <g>
            <defs>
                <radialGradient id="act3-top-right-scrim" cx="0.88" cy="0.16" r="0.45">
                    <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0.72" />
                    <stop offset="55%" stop-color={BG_CANVAS} stop-opacity="0.34" />
                    <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0" />
                </radialGradient>
                <linearGradient id="act3-top-edge-scrim" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0.46" />
                    <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0" />
                </linearGradient>
            </defs>

            // Real Valorant gameplay filling 1070x601.875 monitor screen
            <rect x="0" y="0" width="1070" height="601.875" fill="#0B1310" />
            {game_img}

            // Subtle dark vignette/scrim for crisp overlay legibility
            <rect x="0" y="0" width="1070" height="110" fill="url(#act3-top-edge-scrim)" />
            <rect x="540" y="0" width="530" height="280" fill="url(#act3-top-right-scrim)" />

            // Top-left subtle VALORANT · LIVE COMMS pill
            <rect x="24" y="24" width="224" height="30" rx="15" fill={BG_CANVAS} fill-opacity="0.86" stroke={BORDER_DEFAULT} stroke-width="1.2" />
            <circle cx="42" cy="39" r="4.5" fill={if muted > 0.5 { STATUS_DANGER } else { STATUS_POSITIVE }} />
            <text x="55" y="43.5" font-family={FONT_MONO} font-weight="700" font-size="11.5" letter-spacing="1.0" fill={FG_PRIMARY}>
                "VALORANT · LIVE COMMS"
            </text>

            // SQUAD VOICE CARD (top-right, synced to exact mute frame!)
            <rect x="742" y="30" width="298" height="148" rx="14" fill={BG_CANVAS} fill-opacity="0.93" stroke={lerp_hex(BORDER_DEFAULT, STATUS_DANGER, muted * 0.6)} stroke-width="1.5" />
            <text x="762" y="54" font-family={FONT_MONO} font-weight="500" font-size="11" letter-spacing="1.4" fill={FG_SECONDARY}>"SQUAD VOICE · LOCAL MIC"</text>

            // Teammate row
            <rect x="756" y="66" width="270" height="40" rx="9" fill={BG_SURFACE_SUBTLE} fill-opacity="0.92" stroke={BORDER_SUBTLE} stroke-width="1" />
            <circle cx="776" cy="86" r="10" fill="none" stroke={BORDER_STRONG} stroke-width="1.6" />
            <circle cx="776" cy="86" r="4" fill={FG_MUTED} />
            <text x="796" y="91" font-family={FONT_SANS} font-weight="500" font-size="15" fill={FG_MUTED}>"kai · Listening"</text>

            // Marv row — synced on exact frame to phone Mute/Unmute
            <rect x="756" y="116" width="270" height="48" rx="10" fill={marv_bg} stroke={marv_border} stroke-width="1.6" />
            <circle cx="778" cy="140" r="12" fill="none" stroke={marv_ring.clone()} stroke-width={lerpf(2.5, 1.3, muted)} opacity={lerpf(1.0, 0.42, muted)} />
            <circle cx="778" cy="140" r="5" fill={marv_ring.clone()} opacity={lerpf(1.0, 0.65, muted)} />
            <text x="800" y="145" font-family={FONT_SANS} font-weight="700" font-size="16" fill={marv_fg}>{marv_status}</text>
            {marv_right_indicator}
        </g>
    )
}

/// Act 4 (14.5s..19.0s): OBS Studio audio dock with raw fan-noise vs DFN3 + 3-Band EQ transition.
fn render_act4_obs_dsp(t: f32) -> Svgr<'static> {
    let dsp = dsp_factor(t);

    let mode_label = if dsp > 0.5 {
        "DSP: DFN3 + 3-BAND EQ"
    } else {
        "INPUT: DIRECT (RAW)"
    };
    let mode_bg = lerp_hex(BG_SURFACE_SUBTLE, STATUS_POSITIVE_SUBTLE, dsp);
    let mode_fg = lerp_hex(STATUS_WARNING, STATUS_POSITIVE, dsp);

    // 44 waveform bars: before 15.8s shows jagged fan-noise floor; after 15.8s smoothly gates into clean floor while voice peaks stay full.
    let wave_bars: Vec<Svgr<'static>> = (0..44)
        .map(|i| {
            let sample_t = t - (43 - i) as f32 * 0.04;
            let voice = speech_envelope(sample_t);
            let gate = ((voice - 0.28) / 0.18).clamp(0.0, 1.0);
            let gate_smooth = gate * gate * (3.0 - 2.0 * gate);
            let raw_noise = ((sample_t * 53.0 + i as f32 * 2.1).sin().abs() * 0.42
                + (sample_t * 89.0 + i as f32 * 1.3).cos().abs() * 0.28)
                * (1.0 - dsp);
            let clean_val = lerpf(0.04, voice * 0.92, gate_smooth);
            let level = (clean_val + raw_noise).clamp(0.03, 0.98);
            let bh = (level * 124.0).max(2.0);
            let bx = 98.0 + i as f32 * 19.8;
            let by = 248.0 - bh * 0.5;
            let noise_tint = ((1.0 - gate_smooth) * (1.0 - dsp)).clamp(0.0, 1.0);
            let base_fill = lerp_hex(FG_SECONDARY, STATUS_POSITIVE, dsp);
            let fill = lerp_hex(&base_fill, STATUS_WARNING, noise_tint * 0.85);
            svgr!(<rect x={bx} y={by} width="12" height={bh} rx="3" fill={fill} />)
        })
        .collect();

    // 3-Band EQ curve nodes: flat at 0dB (y=460) before 15.8s, sculpted curve after 15.8s
    let eq_start_y = lerpf(460.0, 494.0, dsp); // flat 0dB -> 80Hz high-pass rolloff
    let eq_y0 = lerpf(460.0, 488.0, dsp); // 80Hz high-pass cut
    let eq_y1 = lerpf(460.0, 434.0, dsp); // 1kHz clarity boost
    let eq_y2 = lerpf(460.0, 424.0, dsp); // 8kHz presence air
    let eq_path = format!(
        "M 110 {eq_start_y:.1} C 190 {eq_y0:.1}, 270 {eq_y0:.1}, 350 {eq_y0:.1} C 440 {eq_y0:.1}, 480 {eq_y1:.1}, 555 {eq_y1:.1} C 640 {eq_y1:.1}, 700 {eq_y2:.1}, 790 {eq_y2:.1} L 940 {eq_y2:.1}"
    );
    let eq_fill_path = format!("{eq_path} L 940 508 L 110 508 Z");
    let eq_stroke = lerp_hex(BORDER_STRONG, STATUS_POSITIVE, dsp);

    svgr!(
        <g>
            <rect x="0" y="0" width="1070" height="38" fill={BG_CANVAS} />
            <circle cx="28" cy="19" r="5" fill={STATUS_POSITIVE} />
            <text x="42" y="24" font-family={FONT_MONO} font-weight="700" font-size="14" fill={FG_PRIMARY}>"OBS · omamic Microphone · 48 kHz · 4.8 ms"</text>

            <rect x="758" y="6" width="290" height="26" rx="13" fill={mode_bg} />
            <text x="903" y="23" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="12" fill={mode_fg.clone()}>{mode_label}</text>

            // Live Input Waveform Panel
            <rect x="64" y="62" width="942" height="254" rx="16" fill={BG_SURFACE} stroke={lerp_hex(BORDER_DEFAULT, ACCENT_PRIMARY, dsp)} stroke-width="1.8" />
            <text x="92" y="94" font-family={FONT_MONO} font-weight="500" font-size="13" letter-spacing="1.4" fill={FG_SECONDARY}>"INPUT WAVEFORM · NOISE FLOOR"</text>
            <text x="978" y="94" text-anchor="end" font-family={FONT_MONO} font-weight="700" font-size="13" fill={mode_fg}>{if dsp > 0.5 { "-62 dB FLOOR (CLEAN)" } else { "-26 dB FAN NOISE" }}</text>

            <rect x="88" y="112" width="894" height="184" rx="10" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1" />
            <line x1="96" y1="248" x2="972" y2="248" stroke={BORDER_SUBTLE} stroke-width="1" />
            {wave_bars}

            // Recessed 3-Band EQ Panel
            <rect x="64" y="336" width="942" height="232" rx="16" fill={BG_SURFACE} stroke={BORDER_DEFAULT} stroke-width="1.6" />
            <text x="92" y="368" font-family={FONT_MONO} font-weight="500" font-size="13" letter-spacing="1.4" fill={FG_SECONDARY}>"3-BAND PARAMETRIC EQ"</text>
            <text x="978" y="368" text-anchor="end" font-family={FONT_MONO} font-weight="500" font-size="12" fill={FG_MUTED}>"80 Hz · 1.2 kHz · 8.0 kHz"</text>

            <rect x="88" y="384" width="894" height="156" rx="10" fill={BG_SURFACE_SUBTLE} stroke={BORDER_SUBTLE} stroke-width="1" />
            <line x1="110" y1="460" x2="940" y2="460" stroke={BORDER_SUBTLE} stroke-width="1" />

            <path d={eq_fill_path} fill={ACCENT_PRIMARY} opacity={dsp * 0.24} />
            <path d={eq_path} fill="none" stroke={eq_stroke} stroke-width="3" />

            <circle cx="350" cy={eq_y0} r="7" fill={lerp_hex(BORDER_STRONG, STATUS_POSITIVE, dsp)} stroke={BG_CANVAS} stroke-width="2" />
            <circle cx="555" cy={eq_y1} r="7" fill={lerp_hex(BORDER_STRONG, STATUS_POSITIVE, dsp)} stroke={BG_CANVAS} stroke-width="2" />
            <circle cx="790" cy={eq_y2} r="7" fill={lerp_hex(BORDER_STRONG, STATUS_POSITIVE, dsp)} stroke={BG_CANVAS} stroke-width="2" />
        </g>
    )
}

/// Act 5 (19.0s..22.8s): Real Cyberpunk 2077 gameplay inside sleek dark player chrome + live stereo meters.
fn render_act5_game_viewport<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let enter = ramp(t, 19.0, NORMAL);
    let pc_on = pc_audio_factor(t);
    let local_t = (t - 19.0).max(0.0);

    let timeline_p = ((local_t / 3.8) * 0.65 + 0.22).clamp(0.1, 0.96);
    let timeline_w = (700.0 * timeline_p).max(4.0);

    let l_meter = 136.0 * (0.42 + 0.54 * ((t * 9.4).sin() * 0.5 + 0.5)) * lerpf(0.62, 1.0, pc_on);
    let r_meter = 136.0 * (0.42 + 0.54 * ((t * 10.8 + 0.7).sin() * 0.5 + 0.5)) * lerpf(0.62, 1.0, pc_on);

    let route_bg = lerp_hex(BG_SURFACE_SUBTLE, STATUS_POSITIVE_SUBTLE, pc_on);
    let route_fg = lerp_hex(FG_MUTED, STATUS_POSITIVE, pc_on);
    let route_text = if pc_on > 0.5 {
        "48 kHz STEREO -> PHONE"
    } else {
        "DESKTOP SPEAKERS · 48 kHz"
    };

    let game_img = match ctx.get_image("game-pc-audio.png") {
        Some(img) => svgr!(
            <image href={img.href()} x="44" y="34" width="982" height="436" preserveAspectRatio="xMidYMid slice" />
        ),
        None => Svgr::empty(),
    };

    svgr!(
        <g opacity={enter}>
            <defs>
                <clipPath id="act5-viewport-clip">
                    <rect x="44" y="34" width="982" height="436" rx="14" ry="14" />
                </clipPath>
                <linearGradient id="act5-viewport-top-scrim" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0.72" />
                    <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0" />
                </linearGradient>
            </defs>

            <rect x="0" y="0" width="1070" height="601.875" fill="#0A120F" />

            // Sleek game/video viewport with real Cyberpunk 2077 gameplay clipped cleanly
            <g clip-path="url(#act5-viewport-clip)">
                <rect x="44" y="34" width="982" height="436" fill={BG_CANVAS} />
                {game_img}
                <rect x="44" y="34" width="982" height="84" fill="url(#act5-viewport-top-scrim)" />
            </g>
            <rect x="44" y="34" width="982" height="436" rx="14" fill="none" stroke={lerp_hex(BORDER_DEFAULT, ACCENT_PRIMARY, pc_on * 0.55)} stroke-width="1.8" />

            // Overlay timecode & route badge
            <rect x="64" y="52" width="212" height="30" rx="9" fill={BG_CANVAS} fill-opacity="0.86" stroke={BORDER_DEFAULT} stroke-width="1" />
            <text x="170" y="72" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="12.5" fill={FG_PRIMARY}>"CYBERPUNK · 01:14:08"</text>

            <rect x="708" y="52" width="298" height="30" rx="15" fill={route_bg} fill-opacity="0.94" stroke={lerp_hex(BORDER_DEFAULT, STATUS_POSITIVE, pc_on)} stroke-width="1.3" />
            <circle cx="728" cy="67" r="4.5" fill={lerp_hex(FG_MUTED, STATUS_POSITIVE, pc_on)} />
            <text x="864" y="72" text-anchor="middle" font-family={FONT_MONO} font-weight="700" font-size="12" letter-spacing="0.5" fill={route_fg}>{route_text}</text>

            // Active playback bar & stereo meters at bottom of monitor
            <rect x="44" y="490" width="982" height="82" rx="14" fill={BG_SURFACE} stroke={BORDER_DEFAULT} stroke-width="1.4" />

            // Play indicator + progress bar
            <polygon points="78,520 78,542 96,531" fill={STATUS_POSITIVE} />
            <rect x="122" y="527" width="700" height="8" rx="4" fill={BG_SURFACE_SUBTLE} />
            <rect x="122" y="527" width={timeline_w} height="8" rx="4" fill={ACCENT_PRIMARY} />
            <circle cx={122.0 + timeline_w} cy="531" r="7" fill={FG_PRIMARY} />

            // Stereo L/R meters
            <text x="846" y="523" font-family={FONT_MONO} font-weight="500" font-size="11" fill={FG_MUTED}>"L"</text>
            <rect x="866" y="514" width="136" height="10" rx="5" fill={BG_SURFACE_SUBTLE} />
            <rect x="866" y="514" width={l_meter.max(4.0)} height="10" rx="5" fill={if pc_on > 0.3 { STATUS_POSITIVE } else { FG_MUTED }} />

            <text x="846" y="546" font-family={FONT_MONO} font-weight="500" font-size="11" fill={FG_MUTED}>"R"</text>
            <rect x="866" y="537" width="136" height="10" rx="5" fill={BG_SURFACE_SUBTLE} />
            <rect x="866" y="537" width={r_meter.max(4.0)} height="10" rx="5" fill={if pc_on > 0.3 { FG_SECONDARY } else { BORDER_STRONG }} />
        </g>
    )
}
