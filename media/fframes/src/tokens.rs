//! Design tokens and strict cubic-decelerate motion grammar (osaka-jade).

/// Osaka-jade palette tokens.
pub const BG_CANVAS: &str = "#111C18";
pub const BG_SURFACE: &str = "#23372B";
pub const BG_SURFACE_ELEVATED: &str = "#304234";
pub const BG_SURFACE_SUBTLE: &str = "#0C1512";

pub const BORDER_SUBTLE: &str = "#263027";
pub const BORDER_DEFAULT: &str = "#384134";
pub const BORDER_STRONG: &str = "#545C48";

pub const FG_PRIMARY: &str = "#C1C497";
pub const FG_SECONDARY: &str = "#81B8A8";
pub const FG_MUTED: &str = "#6D7F74";

pub const ACCENT_PRIMARY: &str = "#509475";
pub const ACCENT_SUBTLE: &str = "#2A4637";
pub const ACCENT_ON_PRIMARY: &str = "#090F0D";

pub const STATUS_POSITIVE: &str = "#80BF92";
pub const STATUS_POSITIVE_SUBTLE: &str = "#304A39";
pub const STATUS_WARNING: &str = "#E5C736";
pub const STATUS_DANGER: &str = "#DCA19E";
pub const STATUS_DANGER_SUBTLE: &str = "#3D463B";

/// Verified font-family names (via `fc-query` on `media/*.ttf|otf`).
pub const FONT_SANS: &str = "Satoshi";
pub const FONT_SANS_SEMIBOLD: &str = "Satoshi SemiBold";
pub const FONT_MONO: &str = "OpenMono Kinky Nerd";

/// Motion grammar timing constants (seconds).
pub const INSTANT: f32 = 0.08;
pub const FAST: f32 = 0.15;
pub const NORMAL: f32 = 0.22;

/// Strict cubic decelerate curve — zero springs, zero overshoot.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    let inv = 1.0 - x;
    1.0 - inv * inv * inv
}

/// Normalized `[0.0, 1.0]` progress starting at `start` over `duration` seconds.
#[inline]
pub fn ramp(time: f32, start: f32, duration: f32) -> f32 {
    if duration <= 0.0 {
        return if time >= start { 1.0 } else { 0.0 };
    }
    ease_out_cubic((time - start) / duration)
}

/// Linear interpolation between two floats.
#[inline]
pub fn lerpf(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Parse `#RRGGBB` into `(r, g, b)`.
#[inline]
fn parse_hex(hex: &str) -> (u8, u8, u8) {
    let s = hex.strip_prefix('#').unwrap_or(hex);
    if s.len() < 6 {
        return (0, 0, 0);
    }
    let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0);
    (r, g, b)
}

/// Smoothly interpolate between two `#RRGGBB` colors at `t in [0, 1]`.
pub fn lerp_hex(a: &str, b: &str, t: f32) -> String {
    let p = t.clamp(0.0, 1.0);
    if p <= 0.0 {
        return a.to_owned();
    }
    if p >= 1.0 {
        return b.to_owned();
    }
    let (ar, ag, ab) = parse_hex(a);
    let (br, bg, bb) = parse_hex(b);
    let r = (f32::from(ar) + (f32::from(br) - f32::from(ar)) * p).round() as u8;
    let g = (f32::from(ag) + (f32::from(bg) - f32::from(ag)) * p).round() as u8;
    let bl = (f32::from(ab) + (f32::from(bb) - f32::from(ab)) * p).round() as u8;
    format!("#{r:02X}{g:02X}{bl:02X}")
}
