# Font subsetting and checks

`openmono_regular.ttf`, `openmono_medium.ttf`, and `openmono_bold.ttf` are
deterministic subsets of the untouched OpenMono Kinky Nerd masters at
`/home/marvin/codes/fonts/OpenMonoKinkyNerd/`. The Satoshi fonts are not touched.

## Coverage

The subset keeps:

- Basic Latin: `U+0020-007E`
- Latin-1 Supplement: `U+00A0-00FF` (non-breaking space, `·`, `°`, accented LAN hostnames)
- General Punctuation: `U+2010-2027` (`–`, `—`, `•`, `…`, curly quotes)
- Directional arrows: `U+2190-2193`
- Mathematical minus: `U+2212`
- Every printable character found in `app/src/main/**` and `app/src/debug/**`
  Kotlin, XML, or TXT files, including `\uXXXX` escapes.

## Reproduce

From `android/`:

```bash
python3 -m venv /tmp/omamic-fonttools
/tmp/omamic-fonttools/bin/pip install fonttools==4.69.1
/tmp/omamic-fonttools/bin/python scripts/subset_openmono.py
```

`subset_openmono.py` verifies the masters' SHA-256 values, runs `pyftsubset`
with `--layout-features=* --glyph-names --name-IDs=*`, writes the three font
files, then runs `verify_openmono.py`.

Run the verification alone:

```bash
/tmp/omamic-fonttools/bin/python scripts/verify_openmono.py
```

`verify_openmono.py` asserts:

- 0 required codepoints map to `.notdef` in all three subsets.
- `OS/2.usWeightClass` stays exactly `400`, `500`, `700`.
- `head`, `hhea`, and `OS/2` vertical metrics match the masters.
- Monospace advance widths for `0-9`, `-`, `−`, `+`, `.`, `:`, `·`, `%`,
  `A-Z`, and `a-z` match the masters and each other.
- Required target ranges and all scanned source characters are present.

Master SHA-256 values:

```text
OpenMonoKinkyNerd-Regular.ttf 1de6a10b72a33200e4fc9119996a931742a107a1895b0e1a3d1e1add16149c15
OpenMonoKinkyNerd-Medium.ttf  b4f6105876f4d19ca278394d010a295a8956acc2bf30102bb91e2721fe343733
OpenMonoKinkyNerd-Bold.ttf    6c8d6685f385895f5566898167df389e12498c0c8fa7cfbc09385787c014a71f
```
