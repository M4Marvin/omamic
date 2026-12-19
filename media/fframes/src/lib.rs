//! Standalone 30-second 1920x1080 @ 60fps launch film for omamic.

pub mod monitor_ui;
pub mod phone_ui;
pub mod plates;
pub mod tokens;

use fframes::{
    AudioMap, AudioTimestamp::*, AudioTrack, Color, Compressor, Ducking, Duration, FFramesContext,
    FadeCurve, Frame, Svgr, Video, svgr,
};

use monitor_ui::render_monitor_ui;
use phone_ui::{render_landscape_phone, render_portrait_phone};
use plates::{
    DESK_POV_FILE, DESK_POV_MONITOR, DESK_POV_PHONE, ENDCARD_SILHOUETTE_FILE,
    LANDSCAPE_STAND_FILE, LANDSCAPE_STAND_PHONE, PC_AUDIO_IEM_CABLE_PATH, PC_AUDIO_IEM_FILE,
    PC_AUDIO_IEM_MONITOR, PC_AUDIO_IEM_PHONE, Point, sample_polyline,
};
use tokens::{
    ACCENT_PRIMARY, BG_CANVAS, BG_SURFACE_SUBTLE, BORDER_DEFAULT, FG_PRIMARY,
    FG_SECONDARY, FONT_MONO, FONT_SANS, NORMAL, STATUS_POSITIVE, lerpf, ramp,
};

fframes::include_media_dir!(pub struct LaunchMedia, "media", stereo);

pub const FPS: usize = 60;
pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;
pub const TOTAL_SECONDS: f32 = 30.0;

const T_ACT2: f32 = 4.5;
const T_ACT3: f32 = 9.5;
const T_ACT4: f32 = 14.5;
const T_ACT5: f32 = 19.0;
const T_ACT5_LANDSCAPE: f32 = 22.8;
const T_ACT6: f32 = 25.5;

const T_PULSE_START: f32 = 20.1;
const T_PULSE_END: f32 = 22.6;

/// Pixel-verified braided USB-C/IEM cable centerline in `plate-landscape-stand.png`.
const LANDSCAPE_CABLE_OUT: [Point; 12] = [
    Point { x: 1499.4, y: 565.0 },
    Point { x: 1506.0, y: 590.0 },
    Point { x: 1508.5, y: 620.0 },
    Point { x: 1513.5, y: 650.0 },
    Point { x: 1519.5, y: 680.0 },
    Point { x: 1532.5, y: 710.0 },
    Point { x: 1550.0, y: 749.0 },
    Point { x: 1580.0, y: 803.0 },
    Point { x: 1615.0, y: 847.0 },
    Point { x: 1675.0, y: 899.0 },
    Point { x: 1775.0, y: 950.0 },
    Point { x: 1920.0, y: 998.0 },
];

/// Fast dip through `BG_CANVAS` between distinct 3D camera plates (avoids ghosted hardware overlap).
fn cross_dip<'a>(prev: Svgr<'a>, next: Svgr<'a>, t: f32, start: f32, duration: f32) -> Svgr<'a> {
    let half = duration * 0.5;
    if t < start + half {
        let out_p = ramp(t, start, half);
        svgr!(<g opacity={(1.0 - out_p).clamp(0.0, 1.0)}>{prev}</g>)
    } else {
        let in_p = ramp(t, start + half, half);
        svgr!(<g opacity={in_p.clamp(0.0, 1.0)}>{next}</g>)
    }
}

#[derive(Debug)]
pub struct OmamicLaunchVideo<'a> {
    pub media: &'a LaunchMedia,
    pub vo_attached: bool,
}

impl<'a> OmamicLaunchVideo<'a> {
    pub fn new(media: &'a LaunchMedia, vo_attached: bool) -> Self {
        Self { media, vo_attached }
    }
}

impl Video for OmamicLaunchVideo<'_> {
    const FPS: usize = FPS;
    const WIDTH: usize = WIDTH;
    const HEIGHT: usize = HEIGHT;
    const BACKGROUND_COLOR: Color = Color::rgb(17, 28, 24);

    fn duration(&self) -> Duration<'_> {
        Duration::Seconds(TOTAL_SECONDS)
    }

    fn audio(&self) -> AudioMap<'_> {
        let underscore = AudioTrack::new("underscore.wav", Second(0.0)..Second(30.0))
            .gain_db(-13.5)
            .fade_in(0.6)
            .fade_out(2.0)
            .fade_curve(FadeCurve::EqualPower)
            .duck(Ducking {
                depth_db: -9.0,
                ..Default::default()
            });

        let vo_comp = Compressor {
            threshold_db: -22.0,
            ratio: 3.5,
            attack: 0.008,
            release: 0.12,
            knee_db: 6.0,
            makeup_db: 0.0,
        };
        let vo_limiter = Compressor {
            threshold_db: -3.2,
            ratio: 20.0,
            attack: 0.001,
            release: 0.04,
            knee_db: 1.0,
            makeup_db: 0.0,
        };
        let vo_track = |name: &'static str, start: f32| {
            AudioTrack::new(name, Second(start)..Eof)
                .voice()
                .compress(vo_comp)
                .normalize_lufs(-13.8)
                .compress(vo_limiter)
                .gain_db(-1.2)
        };

        let sfx_connect = AudioTrack::new("sfx-connect.wav", Second(2.00)..Eof).gain_db(-10.0);
        let sfx_mic_on = AudioTrack::new("sfx-mic-on.wav", Second(5.20)..Eof).gain_db(-7.5);
        let sfx_mute = AudioTrack::new("sfx-mute.wav", Second(11.50)..Eof).gain_db(-6.5);
        let sfx_unmute = AudioTrack::new("sfx-unmute.wav", Second(13.40)..Eof).gain_db(-7.5);
        let sfx_dsp = AudioTrack::new("sfx-dsp.wav", Second(15.80)..Eof).gain_db(-7.0);
        let sfx_pc_on = AudioTrack::new("sfx-pc-on.wav", Second(19.80)..Eof).gain_db(-9.5);
        let sfx_detent = AudioTrack::new("sfx-detent.wav", Second(21.80)..Eof).gain_db(-8.5);

        if self.vo_attached {
            AudioMap::from([
                underscore,
                vo_track("vo.wav", 0.0),
                sfx_connect,
                sfx_mic_on,
                sfx_mute,
                sfx_unmute,
                sfx_dsp,
                sfx_pc_on,
                sfx_detent,
            ])
        } else {
            AudioMap::from([
                underscore,
                vo_track("vo-act1.wav", 0.35),
                vo_track("vo-act2.wav", 4.95),
                vo_track("vo-act3a.wav", 9.65),
                vo_track("vo-act3b.wav", 11.75),
                vo_track("vo-act4a.wav", 14.55),
                vo_track("vo-act4b.wav", 15.95),
                vo_track("vo-act5.wav", 19.45),
                vo_track("vo-act6.wav", 25.80),
                sfx_connect,
                sfx_mic_on,
                sfx_mute,
                sfx_unmute,
                sfx_dsp,
                sfx_pc_on,
                sfx_detent,
            ])
        }
    }

    fn render_frame<'a>(&'a self, frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let t = frame.seconds().clamp(0.0, TOTAL_SECONDS);

        let body = if t < T_ACT5 {
            render_desk_pov_acts(t, ctx)
        } else if t < T_ACT5_LANDSCAPE {
            if t < T_ACT5 + NORMAL {
                let prev = render_desk_pov_acts(t.min(T_ACT5 - 0.001), ctx);
                let next = render_pc_audio_iem_act(t, ctx);
                cross_dip(prev, next, t, T_ACT5, NORMAL)
            } else {
                render_pc_audio_iem_act(t, ctx)
            }
        } else if t < T_ACT6 {
            if t < T_ACT5_LANDSCAPE + NORMAL {
                let prev = render_pc_audio_iem_act(t.min(T_ACT5_LANDSCAPE - 0.001), ctx);
                let next = render_landscape_act(t, ctx);
                cross_dip(prev, next, t, T_ACT5_LANDSCAPE, NORMAL)
            } else {
                render_landscape_act(t, ctx)
            }
        } else if t < T_ACT6 + NORMAL {
            let prev = render_landscape_act(t.min(T_ACT6 - 0.001), ctx);
            let next = render_endcard_act(t, ctx);
            cross_dip(prev, next, t, T_ACT6, NORMAL)
        } else {
            render_endcard_act(t, ctx)
        };

        svgr!(
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1920 1080" width={Self::WIDTH} height={Self::HEIGHT}>
                <rect width={Self::WIDTH} height={Self::HEIGHT} fill={BG_CANVAS} />
                {body}
            </svg>
        )
    }
}

fn plate_image<'a>(ctx: &FFramesContext<'a, '_>, name: &str) -> Svgr<'a> {
    let Some(img) = ctx.get_image(name) else {
        return Svgr::empty();
    };
    svgr!(<image href={img.href()} x="0" y="0" width="1920" height="1080" />)
}

fn render_eyebrow(label: &'static str, t: f32, start: f32) -> Svgr<'static> {
    let p = ramp(t, start, NORMAL);
    let dy = lerpf(8.0, 0.0, p);
    svgr!(
        <g opacity={p} transform={format!("translate(0 {dy:.2})")}>
            <rect x="64" y="72" width="38" height="3.5" rx="1.75" fill={ACCENT_PRIMARY} />
            <text x="64" y="106" font-family={FONT_MONO} font-weight="700" font-size="18" letter-spacing="2.4" fill={FG_SECONDARY}>
                {label}
            </text>
        </g>
    )
}

fn render_bottom_caption(
    line1: &'static str,
    line2: Option<&'static str>,
    center_x: f32,
    t: f32,
    start: f32,
    end: f32,
) -> Svgr<'static> {
    render_bottom_caption_y(line1, line2, center_x, 0.0, true, t, start, end)
}

fn render_bottom_caption_y(
    line1: &'static str,
    line2: Option<&'static str>,
    center_x: f32,
    y_shift: f32,
    show_scrim: bool,
    t: f32,
    start: f32,
    end: f32,
) -> Svgr<'static> {
    let enter = ramp(t, start, NORMAL);
    let exit = if t > end - NORMAL {
        1.0 - ramp(t, end - NORMAL, NORMAL)
    } else {
        1.0
    };
    let opacity = (enter * exit).clamp(0.0, 1.0);
    let dy = lerpf(10.0, 0.0, enter);

    let text_el = if let Some(l2) = line2 {
        svgr!(
            <g>
                <text x={center_x} y={998.0 + y_shift} text-anchor="middle" font-family={FONT_SANS} font-weight="500" font-size="30" fill={FG_PRIMARY}>
                    {line1}
                </text>
                <text x={center_x} y={1038.0 + y_shift} text-anchor="middle" font-family={FONT_SANS} font-weight="500" font-size="30" fill={FG_PRIMARY}>
                    {l2}
                </text>
            </g>
        )
    } else {
        svgr!(
            <text x={center_x} y={1024.0 + y_shift} text-anchor="middle" font-family={FONT_SANS} font-weight="500" font-size="32" fill={FG_PRIMARY}>
                {line1}
            </text>
        )
    };

    let scrim_el = if show_scrim {
        svgr!(
            <g>
                <defs>
                    <linearGradient id="bottom-scrim-grad" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0" />
                        <stop offset="55%" stop-color={BG_CANVAS} stop-opacity="0.54" />
                        <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0.78" />
                    </linearGradient>
                </defs>
                <rect x="0" y="920" width="1920" height="160" fill="url(#bottom-scrim-grad)" opacity={opacity} />
            </g>
        )
    } else {
        svgr!(
            <g opacity={opacity}>
                <defs>
                    <radialGradient id="caption-pill-scrim" cx="0.5" cy="0.5" r="0.5">
                        <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0.52" />
                        <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0" />
                    </radialGradient>
                </defs>
                <ellipse cx={center_x} cy={1016.0 + y_shift} rx="420" ry="62" fill="url(#caption-pill-scrim)" />
            </g>
        )
    };

    svgr!(
        <g>
            {scrim_el}
            <g opacity={opacity} transform={format!("translate(0 {dy:.2})")}>
                {text_el}
            </g>
        </g>
    )
}

/// Acts 1-4 (0.0s..19.0s) on `plate-desk-pov.png`.
fn render_desk_pov_acts<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let plate = plate_image(ctx, DESK_POV_FILE);
    let phone = render_portrait_phone(t, DESK_POV_PHONE, "clip-desk-phone");
    let monitor = render_monitor_ui(t, DESK_POV_MONITOR, "clip-desk-monitor", ctx);

    let overlay = if t < T_ACT2 {
        // Act 1: 0.15s-1.95s -> 1.96s-4.5s Satoshi Bold headlines top-left (settled by 2.2s)
        let h1_in = ramp(t, 0.15, NORMAL);
        let h1_out = if t > 1.74 {
            1.0 - ramp(t, 1.74, 0.2)
        } else {
            1.0
        };
        let h1_op = (h1_in * h1_out).clamp(0.0, 1.0);
        let h1_dy = lerpf(10.0, 0.0, h1_in);

        let h2_in = ramp(t, 1.96, NORMAL);
        let h2_out = if t > 4.28 {
            1.0 - ramp(t, 4.28, NORMAL)
        } else {
            1.0
        };
        let h2_op = (h2_in * h2_out).clamp(0.0, 1.0);
        let h2_dy = lerpf(10.0, 0.0, h2_in);

        svgr!(
            <g>
                <g opacity={h1_op} transform={format!("translate(0 {h1_dy:.2})")}>
                    <text x="64" y="106" font-family={FONT_SANS} font-weight="700" font-size="48" letter-spacing="-0.8" fill={FG_PRIMARY}>
                        "No boom arm."
                    </text>
                    <text x="64" y="162" font-family={FONT_SANS} font-weight="700" font-size="48" letter-spacing="-0.8" fill={FG_SECONDARY}>
                        "No tangled headset."
                    </text>
                </g>
                <g opacity={h2_op} transform={format!("translate(0 {h2_dy:.2})")}>
                    <text x="64" y="106" font-family={FONT_SANS} font-weight="700" font-size="48" letter-spacing="-0.8" fill={FG_PRIMARY}>
                        "Just the phone"
                    </text>
                    <text x="64" y="162" font-family={FONT_SANS} font-weight="700" font-size="48" letter-spacing="-0.8" fill={STATUS_POSITIVE}>
                        "on your desk."
                    </text>
                </g>
            </g>
        )
    } else if t < T_ACT3 {
        let eye = render_eyebrow("AI & VOICE DICTATION", t, T_ACT2);
        let cap = render_bottom_caption(
            "Talk to your AI tools. Hands off the keyboard.",
            None,
            1150.0,
            t,
            T_ACT2,
            T_ACT3,
        );
        svgr!(<g>{eye}{cap}</g>)
    } else if t < T_ACT4 {
        let eye = render_eyebrow("GAMING COMMS", t, T_ACT3);
        let cap = render_bottom_caption(
            "Instant desk mute you can see from two feet away.",
            None,
            1150.0,
            t,
            T_ACT3,
            T_ACT4,
        );
        svgr!(<g>{eye}{cap}</g>)
    } else {
        let eye = render_eyebrow("STREAMING & CALLS", t, T_ACT4);
        let cap = render_bottom_caption(
            "Real-time neural denoise & 3-band EQ. Zero bulky mic.",
            None,
            1150.0,
            t,
            T_ACT4,
            T_ACT5,
        );
        svgr!(<g>{eye}{cap}</g>)
    };

    svgr!(
        <g>
            {plate}
            {phone}
            {monitor}
            {overlay}
        </g>
    )
}

/// Render crisp directional audio signal pulses along a polyline.
fn render_path_pulses(
    pts: &[Point],
    t: f32,
    start: f32,
    end: f32,
    count: usize,
    speed: f32,
) -> Svgr<'static> {
    if t < start || t > end {
        return Svgr::empty();
    }
    let master_fade = (ramp(t, start, 0.22) * (1.0 - ramp(t, end - 0.22, 0.22))).clamp(0.0, 1.0);
    let pulses: Vec<Svgr<'static>> = (0..count)
        .map(|i| {
            let phase = ((t - start) * speed + i as f32 / count as f32).fract();
            let pos = sample_polyline(pts, phase);
            let edge_fade = (phase * 5.0).min(1.0) * ((1.0 - phase) * 5.0).min(1.0);
            let op = (master_fade * edge_fade).clamp(0.0, 1.0);
            if pos.x < -20.0 || pos.x > 1940.0 || pos.y < -20.0 || pos.y > 1100.0 || op < 0.02 {
                return Svgr::empty();
            }
            svgr!(
                <g opacity={op}>
                    <circle cx={pos.x} cy={pos.y} r="7.5" fill="none" stroke={ACCENT_PRIMARY} stroke-width="1.6" opacity="0.75" />
                    <circle cx={pos.x} cy={pos.y} r="3.8" fill={STATUS_POSITIVE} />
                </g>
            )
        })
        .collect();

    svgr!(<g>{pulses}</g>)
}

/// Act 5 Beat 1 (19.0s..22.8s) on `plate-pc-audio-iem.png`.
fn render_pc_audio_iem_act<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let plate = plate_image(ctx, PC_AUDIO_IEM_FILE);
    let phone = render_portrait_phone(t, PC_AUDIO_IEM_PHONE, "clip-iem-phone");
    let monitor = render_monitor_ui(t, PC_AUDIO_IEM_MONITOR, "clip-iem-monitor", ctx);

    // Link path from Monitor audio output -> Phone right edge
    let link_pts = [
        Point { x: 772.0, y: 618.0 },
        Point { x: 630.0, y: 618.0 },
        Point { x: 489.0, y: 618.0 },
    ];
    // Pixel-verified centerline of the braided IEM cable in `plate-pc-audio-iem.png`.
    let visible_cable = [
        PC_AUDIO_IEM_CABLE_PATH[0],
        Point { x: 460.0, y: 1018.0 },
        Point { x: 560.0, y: 1028.5 },
        Point { x: 640.0, y: 1022.2 },
        Point { x: 740.0, y: 1011.0 },
        Point { x: 860.0, y: 1002.5 },
        Point { x: 1000.0, y: 1000.3 },
        Point { x: 1140.0, y: 1003.0 },
        Point { x: 1280.0, y: 1010.0 },
        Point { x: 1420.0, y: 1019.8 },
        Point { x: 1560.0, y: 1034.3 },
        Point { x: 1700.0, y: 1054.5 },
        Point { x: 1860.0, y: 1080.0 },
    ];
    let link_pulses = render_path_pulses(&link_pts, t, T_PULSE_START, T_PULSE_END, 3, 1.05);
    let cable_pulses = render_path_pulses(
        &visible_cable,
        t,
        T_PULSE_START + 0.12,
        T_PULSE_END + 0.15,
        5,
        0.78,
    );

    let eye = render_eyebrow("PC AUDIO ON YOUR PHONE", t, T_ACT5);
    // Lift caption cleanly onto open desk space above the braided cable so zero pulses cross text.
    let cap = render_bottom_caption_y(
        "Hear your games and videos through your phone.",
        Some("Mic + PC audio, together."),
        1210.0,
        -104.0,
        false,
        t,
        T_ACT5,
        T_ACT6,
    );

    svgr!(
        <g>
            {plate}
            {phone}
            {monitor}
            {link_pulses}
            {cable_pulses}
            {eye}
            {cap}
        </g>
    )
}

/// Act 5 Beat 2 (22.8s..25.5s) on `plate-landscape-stand.png`.
fn render_landscape_act<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let plate = plate_image(ctx, LANDSCAPE_STAND_FILE);
    let phone = render_landscape_phone(t, LANDSCAPE_STAND_PHONE, "clip-landscape-phone");
    let cable_pulses = render_path_pulses(&LANDSCAPE_CABLE_OUT, t, T_ACT5_LANDSCAPE + 0.1, T_ACT6 - 0.1, 3, 0.95);
    let eye = render_eyebrow("PC AUDIO ON YOUR PHONE", t, T_ACT5);
    let cap = render_bottom_caption(
        "Hear your games and videos through your phone.",
        Some("Mic + PC audio, together."),
        960.0,
        t,
        T_ACT5,
        T_ACT6,
    );

    svgr!(
        <g>
            {plate}
            {phone}
            {cable_pulses}
            {eye}
            {cap}
        </g>
    )
}

/// Act 6 (25.5s..30.0s) End Card on `plate-endcard-silhouette.png` — completely still from 28.5s..30.0s.
fn render_endcard_act<'a>(t: f32, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let plate = plate_image(ctx, ENDCARD_SILHOUETTE_FILE);

    // All animations finish cleanly by ~26.7s so 28.5s..30.0s is a calm 1.5s hold.
    let icon_p = ramp(t, T_ACT6 + 0.12, NORMAL);
    let word_p = ramp(t, T_ACT6 + 0.24, NORMAL);
    let tag_p = ramp(t, T_ACT6 + 0.36, NORMAL);
    let pills_p = ramp(t, T_ACT6 + 0.50, NORMAL);
    let url_p = ramp(t, T_ACT6 + 0.64, NORMAL);

    let icon_el = match ctx.get_image("omamic-icon-512.png") {
        Some(icon) => svgr!(
            <image href={icon.href()} x="902" y="114" width="116" height="116" />
        ),
        None => Svgr::empty(),
    };

    svgr!(
        <g>
            {plate}
            <defs>
                <linearGradient id="endcard-top-scrim" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stop-color={BG_CANVAS} stop-opacity="0.92" />
                    <stop offset="68%" stop-color={BG_CANVAS} stop-opacity="0.68" />
                    <stop offset="100%" stop-color={BG_CANVAS} stop-opacity="0" />
                </linearGradient>
                <clipPath id="clip-endcard-icon">
                    <rect x="902" y="114" width="116" height="116" rx="24" ry="24" />
                </clipPath>
            </defs>
            <rect x="0" y="0" width="1920" height="720" fill="url(#endcard-top-scrim)" />

            // Centered icon container
            <g opacity={icon_p} transform={format!("translate(0 {:.2})", lerpf(10.0, 0.0, icon_p))}>
                <rect x="896" y="108" width="128" height="128" rx="28" fill={BG_CANVAS} stroke={BORDER_DEFAULT} stroke-width="1.5" />
                <g clip-path="url(#clip-endcard-icon)">
                    {icon_el}
                </g>
            </g>

            // Wordmark
            <g opacity={word_p} transform={format!("translate(0 {:.2})", lerpf(10.0, 0.0, word_p))}>
                <text x="960" y="316" text-anchor="middle" font-family={FONT_SANS} font-weight="700" font-size="72" letter-spacing="-2" fill={FG_PRIMARY}>
                    "omamic"
                </text>
            </g>

            // Tagline
            <g opacity={tag_p} transform={format!("translate(0 {:.2})", lerpf(8.0, 0.0, tag_p))}>
                <text x="960" y="370" text-anchor="middle" font-family={FONT_SANS} font-weight="500" font-size="32" fill={FG_SECONDARY}>
                    "Mic in. PC audio out. Zero cloud."
                </text>
            </g>

            // 3 restrained OpenMono hairline pills (centered on x=960)
            <g opacity={pills_p} transform={format!("translate(0 {:.2})", lerpf(8.0, 0.0, pills_p))}>
                <rect x="596" y="410" width="276" height="36" rx="18" fill={BG_SURFACE_SUBTLE} stroke={BORDER_DEFAULT} stroke-width="1.2" />
                <text x="734" y="433" text-anchor="middle" font-family={FONT_MONO} font-weight="500" font-size="14" letter-spacing="1.0" fill={FG_PRIMARY}>
                    "LOCAL ENCRYPTED QUIC"
                </text>

                <rect x="890" y="410" width="212" height="36" rx="18" fill={BG_SURFACE_SUBTLE} stroke={BORDER_DEFAULT} stroke-width="1.2" />
                <text x="996" y="433" text-anchor="middle" font-family={FONT_MONO} font-weight="500" font-size="14" letter-spacing="1.0" fill={FG_PRIMARY}>
                    "LINUX & WINDOWS"
                </text>

                <rect x="1120" y="410" width="204" height="36" rx="18" fill={BG_SURFACE_SUBTLE} stroke={BORDER_DEFAULT} stroke-width="1.2" />
                <text x="1222" y="433" text-anchor="middle" font-family={FONT_MONO} font-weight="500" font-size="14" letter-spacing="1.0" fill={FG_PRIMARY}>
                    "ZERO ACCOUNTS"
                </text>
            </g>

            // Repository URL
            <g opacity={url_p}>
                <text x="960" y="494" text-anchor="middle" font-family={FONT_MONO} font-weight="500" font-size="19" letter-spacing="0.6" fill={FG_SECONDARY} opacity="0.88">
                    "github.com/M4Marvin/omamic"
                </text>
            </g>
        </g>
    )
}
