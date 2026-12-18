#!/usr/bin/env python3
"""Verify OpenMono subset coverage, metrics, and monospace invariants.

Run after scripts/subset_openmono.py. Exits non-zero on any failure.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[1]
MASTERS = Path("/home/marvin/codes/fonts/OpenMonoKinkyNerd")
OUT_DIR = ROOT / "app" / "src" / "main" / "res" / "font"
SOURCE_DIRS = [ROOT / "app" / "src" / "main", ROOT / "app" / "src" / "debug"]
TEXT_SUFFIXES = {".kt", ".xml", ".txt"}

TARGET_RANGES = [
    (0x0020, 0x007E),
    (0x00A0, 0x00FF),
    (0x2010, 0x2027),
    (0x2190, 0x2193),
    (0x2212, 0x2212),
]

FONT_JOBS = [
    ("OpenMonoKinkyNerd-Regular.ttf", "openmono_regular.ttf", 400),
    ("OpenMonoKinkyNerd-Medium.ttf", "openmono_medium.ttf", 500),
    ("OpenMonoKinkyNerd-Bold.ttf", "openmono_bold.ttf", 700),
]

HEAD_FIELDS = ["unitsPerEm", "xMin", "yMin", "xMax", "yMax", "fontRevision", "macStyle"]
HHEA_FIELDS = [
    "ascent",
    "descent",
    "lineGap",
    "advanceWidthMax",
    "minLeftSideBearing",
    "minRightSideBearing",
    "xMaxExtent",
]
OS2_FIELDS = [
    "usWeightClass",
    "usWidthClass",
    "sTypoAscender",
    "sTypoDescender",
    "sTypoLineGap",
    "usWinAscent",
    "usWinDescent",
    "fsSelection",
    "sxHeight",
    "sCapHeight",
]

MONO_CHARS = "0123456789-−+.:·%ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"


def base_codepoints() -> set[int]:
    return {
        cp
        for start, end in TARGET_RANGES
        for cp in range(start, end + 1)
    }


def scan_codepoints() -> set[int]:
    found: set[int] = set()
    escape = re.compile(r"\\u([0-9A-Fa-f]{4})")
    for directory in SOURCE_DIRS:
        for path in directory.rglob("*"):
            if not path.is_file() or path.suffix not in TEXT_SUFFIXES:
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            for match in escape.finditer(text):
                found.add(int(match.group(1), 16))
            for ch in text:
                found.add(ord(ch))
    return {
        cp
        for cp in found
        if cp >= 0x20 and cp != 0x7F and not (0x80 <= cp <= 0x9F)
    }


def glyph_for(cmap: dict[int, str], codepoint: int) -> str | None:
    return cmap.get(codepoint)


def check_font(master_name: str, output_name: str, weight: int, required: set[int]) -> list[str]:
    errors: list[str] = []
    master = TTFont(MASTERS / master_name)
    subset = TTFont(OUT_DIR / output_name)
    try:
        master_cmap = master.getBestCmap()
        subset_cmap = subset.getBestCmap()
        missing_master = [cp for cp in required if cp not in master_cmap]
        missing_subset = [
            cp
            for cp in required
            if cp not in subset_cmap or subset_cmap[cp] == ".notdef"
        ]
        if missing_master:
            errors.append(
                f"{output_name}: master lacks required codepoints: "
                + ",".join(f"U+{cp:04X}" for cp in sorted(missing_master)[:20])
            )
        if missing_subset:
            errors.append(
                f"{output_name}: {len(missing_subset)} required chars map to .notdef: "
                + ",".join(f"U+{cp:04X}" for cp in sorted(missing_subset)[:20])
            )

        os2 = subset["OS/2"]
        if os2.usWeightClass != weight:
            errors.append(
                f"{output_name}: usWeightClass {os2.usWeightClass} != {weight}"
            )
        for tag, fields in [("head", HEAD_FIELDS), ("hhea", HHEA_FIELDS), ("OS/2", OS2_FIELDS)]:
            for field in fields:
                actual = getattr(subset[tag], field)
                expected = getattr(master[tag], field)
                if actual != expected:
                    errors.append(
                        f"{output_name}: {tag}.{field} changed {expected} -> {actual}"
                    )

        master_hmtx = master["hmtx"]
        subset_hmtx = subset["hmtx"]
        advances: list[int] = []
        for ch in MONO_CHARS:
            cp = ord(ch)
            if cp not in subset_cmap:
                errors.append(f"{output_name}: missing monospace char U+{cp:04X} {ch!r}")
                continue
            subset_width = subset_hmtx[subset_cmap[cp]][0]
            master_width = master_hmtx[master_cmap[cp]][0]
            advances.append(subset_width)
            if subset_width != master_width:
                errors.append(
                    f"{output_name}: advance width for U+{cp:04X} {ch!r} "
                    f"{subset_width} != master {master_width}"
                )
        if advances and len(set(advances)) != 1:
            errors.append(
                f"{output_name}: monospace advances differ across required chars: "
                + ",".join(str(w) for w in sorted(set(advances)))
            )
        if subset["post"].isFixedPitch != master["post"].isFixedPitch:
            errors.append(f"{output_name}: post.isFixedPitch changed")

        print(
            f"{output_name}: weight={os2.usWeightClass} glyphs={len(subset.getGlyphOrder())} "
            f"bytes={OUT_DIR.joinpath(output_name).stat().st_size} "
            f"required={len(required)} missing={len(missing_subset)} "
            f"advance={advances[0] if advances else '?'}"
        )
    finally:
        master.close()
        subset.close()
    return errors


def main() -> int:
    scanned = scan_codepoints()
    required = base_codepoints() | scanned
    errors: list[str] = []
    for master_name, output_name, weight in FONT_JOBS:
        if not (OUT_DIR / output_name).is_file():
            errors.append(f"missing subset: {output_name}")
            continue
        errors.extend(check_font(master_name, output_name, weight, required))
    if errors:
        print("FAIL:")
        for error in errors:
            print(" -", error)
        return 1
    print(f"PASS: {len(required)} codepoints covered; metrics and advances unchanged")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
