#!/usr/bin/env python3
"""Composite crisp Satoshi + OpenMono typography and brand mark onto right-weighted Baku plates."""

from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path("/home/marvin/codes/omamic")
FONT_DIR = ROOT / "android/app/src/main/res/font"
ICON_PATH = ROOT / "docs/brand/omamic-icon-512.png"
PREVIEW_DIR = ROOT / "media/baku/plates/_preview"
OUT_DIR = ROOT / "docs/media"

# Exact osaka-jade & brand tokens
BG_HEX = (0x11, 0x1C, 0x18)       # #111C18 osaka-jade background
ACCENT_HEX = (0x50, 0x94, 0x75)   # #509475 osaka-jade accent
ACCENT_TINT = (0x2A, 0x46, 0x37)  # #2A4637 tinted container
CREAM_HEX = (0xD3, 0xC6, 0xAA)    # #D3C6AA brand mark cream
SUB_HEX = (0xAE, 0xBC, 0xB3)      # high-contrast muted sage-cream
PILL_BG = (0x14, 0x22, 0x1D, 215)
PILL_BORDER = (0x3D, 0x67, 0x54, 210)
PILL_TEXT = (0xCF, 0xDA, 0xD2)


def draw_tracked_text(draw, xy, text, font, fill, tracking=0.0):
    x, y = xy
    for ch in text:
        draw.text((x, y), ch, font=font, fill=fill)
        x += draw.textlength(ch, font=font) + tracking
    return x


def measure_tracked_text(draw, text, font, tracking=0.0):
    if not text:
        return 0.0
    total = 0.0
    for i, ch in enumerate(text):
        total += draw.textlength(ch, font=font)
        if i < len(text) - 1:
            total += tracking
    return total


def make_left_fade_mask(width, height, solid_end_frac=0.38, fade_end_frac=0.66):
    """Smooth cosine falloff overlay in #111C18 so left negative space is deep & clean without touching the phone."""
    overlay = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    pix = overlay.load()
    import math
    for x in range(width):
        t = x / max(1, width - 1)
        if t <= solid_end_frac:
            a = 248
        elif t >= fade_end_frac:
            a = 0
        else:
            u = (t - solid_end_frac) / (fade_end_frac - solid_end_frac)
            # Smooth cosine ease-out
            a = int(round(248 * 0.5 * (1.0 + math.cos(math.pi * u))))
        for y in range(height):
            pix[x, y] = (BG_HEX[0], BG_HEX[1], BG_HEX[2], a)
    return overlay


def composite_banner(plate_path, out_path, width, height, cfg):
    base = Image.open(plate_path).convert("RGBA")
    if base.size != (width, height):
        raise ValueError(f"Expected {width}x{height} plate at {plate_path}, got {base.size}")

    # Blend smooth #111C18 gradient on the left negative space only
    fade = make_left_fade_mask(width, height, cfg["solid_end"], cfg["fade_end"])
    comp = Image.alpha_composite(base, fade)

    # Render crisp vector-grade typography + squircle icon + hairline pills at 2x supersampling
    S = 2
    layer = Image.new("RGBA", (width * S, height * S), (0, 0, 0, 0))
    draw = ImageDraw.Draw(layer)

    satoshi_bold = ImageFont.truetype(str(FONT_DIR / "satoshi_bold.otf"), cfg["title_px"] * S)
    satoshi_med = ImageFont.truetype(str(FONT_DIR / "satoshi_medium.otf"), cfg["sub_px"] * S)
    openmono_med = ImageFont.truetype(str(FONT_DIR / "openmono_medium.ttf"), cfg["pill_px"] * S)
    eyebrow_font = ImageFont.truetype(str(FONT_DIR / "openmono_regular.ttf"), cfg["eyebrow_px"] * S)

    # Verify zero fallback
    assert satoshi_bold.getname()[0] == "Satoshi", satoshi_bold.getname()
    assert satoshi_med.getname()[0] == "Satoshi", satoshi_med.getname()
    assert "OpenMono" in openmono_med.getname()[0], openmono_med.getname()

    left = cfg["left_px"] * S
    top_center_y = int(height * S * cfg["block_center_y"])

    # Compute block height to center vertically
    icon_sz = cfg["icon_px"] * S
    title_gap = cfg["icon_gap"] * S
    rule_h = 2 * S
    row1_h = icon_sz
    eyebrow_gap = cfg["eyebrow_gap"] * S
    sub_h = cfg["sub_line_h"] * S * len(cfg["subtitle_lines"])
    pills_h = cfg["pill_h"] * S
    total_h = (cfg["eyebrow_px"] * S) + eyebrow_gap + row1_h + cfg["after_title_gap"] * S + rule_h + cfg["after_rule_gap"] * S + sub_h + cfg["after_sub_gap"] * S + pills_h
    y = top_center_y - total_h // 2

    # Tiny architectural eyebrow label
    dot_r = int(round(cfg["eyebrow_dot_r"] * S))
    dot_cy = y + (cfg["eyebrow_px"] * S) // 2 + S
    draw.ellipse((left, dot_cy - dot_r, left + 2 * dot_r, dot_cy + dot_r), fill=(*ACCENT_HEX, 255))
    draw_tracked_text(
        draw,
        (left + 2 * dot_r + 8 * S, y),
        cfg["eyebrow"],
        eyebrow_font,
        (*ACCENT_HEX, 255),
        tracking=1.8 * S,
    )
    y += (cfg["eyebrow_px"] * S) + eyebrow_gap

    # Brand icon + 'omamic' Satoshi Bold wordmark
    icon = Image.open(ICON_PATH).convert("RGBA").resize((icon_sz, icon_sz), Image.LANCZOS)
    mask = Image.new("L", (icon_sz, icon_sz), 0)
    mask_draw = ImageDraw.Draw(mask)
    rad = int(round(icon_sz * 0.22))
    mask_draw.rounded_rectangle((0, 0, icon_sz - 1, icon_sz - 1), radius=rad, fill=255)
    layer.paste(icon, (left, y), mask)
    draw.rounded_rectangle(
        (left, y, left + icon_sz - 1, y + icon_sz - 1),
        radius=rad,
        outline=(*PILL_BORDER[:3], 180),
        width=S,
    )

    title_text = "omamic"
    bbox = draw.textbbox((0, 0), title_text, font=satoshi_bold)
    text_h = bbox[3] - bbox[1]
    title_y = y + (icon_sz - text_h) // 2 - bbox[1]
    draw_tracked_text(
        draw,
        (left + icon_sz + title_gap, title_y),
        title_text,
        satoshi_bold,
        (*CREAM_HEX, 255),
        tracking=-1.2 * S,
    )
    y += row1_h + cfg["after_title_gap"] * S

    # Hairline jade rule
    draw.rectangle((left, y, left + cfg["rule_w"] * S, y + rule_h), fill=(*ACCENT_HEX, 210))
    y += rule_h + cfg["after_rule_gap"] * S

    # Subtitle
    for line in cfg["subtitle_lines"]:
        draw.text((left, y), line, font=satoshi_med, fill=(*SUB_HEX, 255))
        y += cfg["sub_line_h"] * S
    y += cfg["after_sub_gap"] * S

    # Hairline OpenMono pills
    pill_tracking = cfg["pill_tracking"] * S
    pill_pad_x = cfg["pill_pad_x"] * S
    pill_gap = cfg["pill_gap"] * S
    px = left
    for label in cfg["pills"]:
        tw = measure_tracked_text(draw, label, openmono_med, pill_tracking)
        pw = int(round(tw + pill_pad_x * 2))
        ph = pills_h
        draw.rounded_rectangle(
            (px, y, px + pw, y + ph),
            radius=cfg["pill_radius"] * S,
            fill=PILL_BG,
            outline=PILL_BORDER,
            width=S,
        )
        pb = draw.textbbox((0, 0), label, font=openmono_med)
        text_y = y + (ph - (pb[3] - pb[1])) // 2 - pb[1]
        draw_tracked_text(
            draw,
            (px + pill_pad_x, text_y),
            label,
            openmono_med,
            (*PILL_TEXT, 255),
            tracking=pill_tracking,
        )
        px += pw + pill_gap

    # Downsample 2x overlay cleanly and composite
    layer_ds = layer.resize((width, height), Image.LANCZOS)
    final = Image.alpha_composite(comp, layer_ds).convert("RGB")
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    final.save(out_path, format="PNG", optimize=False)
    print(f"Saved {out_path} ({final.size[0]}x{final.size[1]})")


def main():
    composite_banner(
        PREVIEW_DIR / "plate-github-social.png",
        OUT_DIR / "github-social-preview.png",
        1280,
        640,
        {
            "solid_end": 0.28,
            "fade_end": 0.68,
            "left_px": 84,
            "block_center_y": 0.50,
            "eyebrow": "WIRELESS AUDIO CONSOLE",
            "eyebrow_px": 13,
            "eyebrow_dot_r": 3.5,
            "eyebrow_gap": 24,
            "icon_px": 74,
            "icon_gap": 22,
            "title_px": 76,
            "after_title_gap": 26,
            "rule_w": 46,
            "after_rule_gap": 26,
            "subtitle_lines": ["Local-only wireless mic & PC audio console"],
            "sub_px": 27,
            "sub_line_h": 38,
            "after_sub_gap": 34,
            "pills": ["ENCRYPTED QUIC", "LINUX & WINDOWS", "ZERO CLOUD"],
            "pill_px": 13,
            "pill_tracking": 1.1,
            "pill_pad_x": 16,
            "pill_h": 36,
            "pill_gap": 12,
            "pill_radius": 6,
        },
    )

    composite_banner(
        PREVIEW_DIR / "plate-play-feature.png",
        OUT_DIR / "play-feature-graphic.png",
        1024,
        500,
        {
            "solid_end": 0.28,
            "fade_end": 0.68,
            "left_px": 66,
            "block_center_y": 0.50,
            "eyebrow": "WIRELESS AUDIO CONSOLE",
            "eyebrow_px": 11,
            "eyebrow_dot_r": 3.0,
            "eyebrow_gap": 18,
            "icon_px": 60,
            "icon_gap": 18,
            "title_px": 60,
            "after_title_gap": 20,
            "rule_w": 38,
            "after_rule_gap": 20,
            "subtitle_lines": ["Local-only wireless mic & PC audio console"],
            "sub_px": 22,
            "sub_line_h": 30,
            "after_sub_gap": 26,
            "pills": ["ENCRYPTED QUIC", "LINUX & WINDOWS", "ZERO CLOUD"],
            "pill_px": 10.5,
            "pill_tracking": 0.9,
            "pill_pad_x": 13,
            "pill_h": 30,
            "pill_gap": 10,
            "pill_radius": 5,
        },
    )


if __name__ == "__main__":
    main()
