//! Exact hardware plate coordinates from `media/baku/plates/plates.json`.

#[derive(Debug, Clone, Copy)]
pub struct ScreenRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rx: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const DESK_POV_FILE: &str = "plate-desk-pov.png";
pub const PC_AUDIO_IEM_FILE: &str = "plate-pc-audio-iem.png";
pub const LANDSCAPE_STAND_FILE: &str = "plate-landscape-stand.png";
pub const ENDCARD_SILHOUETTE_FILE: &str = "plate-endcard-silhouette.png";

pub const DESK_POV_PHONE: ScreenRect = ScreenRect {
    x: 132.0,
    y: 262.208,
    w: 296.0,
    h: 655.585,
    rx: 13.06,
};

pub const DESK_POV_MONITOR: ScreenRect = ScreenRect {
    x: 675.0,
    y: 81.063,
    w: 1070.0,
    h: 601.875,
    rx: 1.62,
};

pub const DESK_POV_CABLE_ANCHOR: Point = Point {
    x: 284.41,
    y: 925.23,
};

pub const PC_AUDIO_IEM_PHONE: ScreenRect = ScreenRect {
    x: 171.0,
    y: 222.844,
    w: 318.0,
    h: 704.311,
    rx: 14.03,
};

pub const PC_AUDIO_IEM_MONITOR: ScreenRect = ScreenRect {
    x: 770.0,
    y: 97.938,
    w: 1010.0,
    h: 568.125,
    rx: 1.53,
};

pub const PC_AUDIO_IEM_CABLE_ANCHOR: Point = Point {
    x: 334.39,
    y: 935.0,
};

/// Exact 7-point braided IEM cable path from `plates.json`.
pub const PC_AUDIO_IEM_CABLE_PATH: [Point; 7] = [
    Point { x: 334.39, y: 935.0 },
    Point { x: 380.02, y: 984.12 },
    Point { x: 527.67, y: 1021.24 },
    Point { x: 863.11, y: 997.01 },
    Point { x: 1309.69, y: 1005.72 },
    Point { x: 1736.8, y: 1052.94 },
    Point { x: 2357.85, y: 1197.19 },
];

pub const LANDSCAPE_STAND_PHONE: ScreenRect = ScreenRect {
    x: 425.0,
    y: 271.99,
    w: 1010.0,
    h: 456.02,
    rx: 20.12,
};

pub const LANDSCAPE_STAND_CABLE_ANCHOR: Point = Point {
    x: 1444.88,
    y: 493.6,
};

/// Sample an arc-length-parameterized polyline at normalized `u in [0, 1]`.
pub fn sample_polyline(pts: &[Point], u: f32) -> Point {
    if pts.is_empty() {
        return Point { x: 0.0, y: 0.0 };
    }
    if pts.len() == 1 || u <= 0.0 {
        return pts[0];
    }
    if u >= 1.0 {
        return pts[pts.len() - 1];
    }

    let mut total = 0.0_f32;
    for pair in pts.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        total += (dx * dx + dy * dy).sqrt();
    }
    if total <= 1e-4 {
        return pts[0];
    }

    let target = u * total;
    let mut acc = 0.0_f32;
    for pair in pts.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        let seg = (dx * dx + dy * dy).sqrt();
        if acc + seg >= target && seg > 1e-4 {
            let local = (target - acc) / seg;
            return Point {
                x: pair[0].x + dx * local,
                y: pair[0].y + dy * local,
            };
        }
        acc += seg;
    }
    pts[pts.len() - 1]
}
