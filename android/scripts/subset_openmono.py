#!/usr/bin/env python3
"""Subset OpenMono Kinky Nerd for the omamic Android app.

Masters are read-only and must live untouched at the path below. The subset
keeps the exact target coverage described in Phase 4 plus any extra printable
codepoints found in main/debug Kotlin/XML/TXT sources.

Usage (from android/):
    python scripts/subset_openmono.py
Requires fonttools (pyftsubset) in the Python environment.
"""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MASTERS = Path("/home/marvin/codes/fonts/OpenMonoKinkyNerd")
OUT_DIR = ROOT / "app" / "src" / "main" / "res" / "font"
SOURCE_DIRS = [ROOT / "app" / "src" / "main", ROOT / "app" / "src" / "debug"]
TEXT_SUFFIXES = {".kt", ".xml", ".txt"}

TARGET_RANGES = [
    (0x0020, 0x007E),  # Basic Latin
    (0x00A0, 0x00FF),  # Latin-1 Supplement
    (0x2010, 0x2027),  # General Punctuation
    (0x2190, 0x2193),  # directional arrows
    (0x2212, 0x2212),  # mathematical minus
]

MASTER_SHA256 = {
    "OpenMonoKinkyNerd-Regular.ttf": "1de6a10b72a33200e4fc9119996a931742a107a1895b0e1a3d1e1add16149c15",
    "OpenMonoKinkyNerd-Medium.ttf": "b4f6105876f4d19ca278394d010a295a8956acc2bf30102bb91e2721fe343733",
    "OpenMonoKinkyNerd-Bold.ttf": "6c8d6685f385895f5566898167df389e12498c0c8fa7cfbc09385787c014a71f",
}

FONT_JOBS = [
    ("OpenMonoKinkyNerd-Regular.ttf", "openmono_regular.ttf", 400),
    ("OpenMonoKinkyNerd-Medium.ttf", "openmono_medium.ttf", 500),
    ("OpenMonoKinkyNerd-Bold.ttf", "openmono_bold.ttf", 700),
]


def base_codepoints() -> set[int]:
    return {
        cp
        for start, end in TARGET_RANGES
        for cp in range(start, end + 1)
    }


def scan_extra_codepoints() -> set[int]:
    """Printable codepoints in main/debug Kotlin, XML, and TXT sources."""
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


def unicode_arg(codepoints: set[int]) -> str:
    extras = sorted(codepoints - base_codepoints())
    parts = [
        "U+0020-007E",
        "U+00A0-00FF",
        "U+2010-2027",
        "U+2190-2193",
        "U+2212",
    ]
    parts.extend(f"U+{cp:04X}" for cp in extras)
    return ",".join(parts)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    scanned = scan_extra_codepoints()
    extra = sorted(scanned - base_codepoints())
    codepoints = base_codepoints() | scanned
    unicodes = unicode_arg(codepoints)

    print(f"master_dir={MASTERS}")
    print(f"target_codepoints={len(codepoints)} (extra={len(extra)})")
    if extra:
        print("extra_codepoints=" + ",".join(f"U+{cp:04X}" for cp in extra))

    for master_name, _, _ in FONT_JOBS:
        master = MASTERS / master_name
        if not master.is_file():
            raise SystemExit(f"missing master: {master}")
        actual = sha256(master)
        expected = MASTER_SHA256[master_name]
        if actual != expected:
            raise SystemExit(
                f"master mismatch for {master_name}: expected {expected}, got {actual}"
            )

    for master_name, output_name, weight in FONT_JOBS:
        master = MASTERS / master_name
        output = OUT_DIR / output_name
        tmp = OUT_DIR / (output_name + ".tmp")
        before = output.stat().st_size if output.exists() else 0
        command = [
            sys.executable,
            "-m",
            "fontTools.subset",
            str(master),
            f"--unicodes={unicodes}",
            f"--output-file={tmp}",
            "--layout-features=*",
            "--glyph-names",
            "--name-IDs=*",
        ]
        print(f"subset {master_name} (weight {weight}) -> {output_name}")
        subprocess.run(command, check=True)
        os.replace(tmp, output)
        after = output.stat().st_size
        print(f"  bytes: {before} -> {after}")

    verify = ROOT / "scripts" / "verify_openmono.py"
    print(f"running {verify}")
    subprocess.run([sys.executable, str(verify)], check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
