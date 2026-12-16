#!/usr/bin/env python3
"""Generate the omamic launch video voiceover with OmniVoice voice design."""
import sys
from pathlib import Path

import soundfile as sf
import torch

from omnivoice import OmniVoice

OUT = Path(__file__).resolve().parent.parent / "media"
INSTRUCT = "male, low pitch, american accent"

# (file, start_second_in_video, text)
LINES = [
    ("vo1.wav", 0.4, "Everyone's talking to their computer now."),
    ("vo2.wav", 2.5, "But your laptop mic is a mess."),
    ("vo3.wav", 5.9, "So use the best mic you already own. Your phone."),
    ("vo4.wav", 10.8, "Real-time noise suppression."),
    ("vo5.wav", 14.4, "Just your voice. Nothing else."),
    ("vo6.wav", 16.8, "All local. Zero cloud. Zero accounts."),
    ("vo7.wav", 20.1, "One line installs it on Arch or [OW1 M AA0 CH IY1]."),
    ("vo8.wav", 23.55, "[OW1 M AA0 M AY1 K]. Your phone is your best mic."),
]


def main():
    only = sys.argv[1:] or None
    model = OmniVoice.from_pretrained(
        "k2-fsa/OmniVoice", device_map="cuda:0", dtype=torch.float16
    )
    for name, start, text in LINES:
        if only and name not in only:
            continue
        speed = 1.3 if name == "vo7.wav" else 1.45 if name == "vo8.wav" else 1.0
        audio = model.generate(text=text, instruct=INSTRUCT, speed=speed)[0]
        sf.write(OUT / name, audio, 24000)
        print(f"{name} start={start} dur={len(audio) / 24000:.2f}s  {text}")


if __name__ == "__main__":
    main()
