# OmamicIcons

Static Compose `ImageVector` icon set for Omamic.

## Source

- **Repository:** `phosphor-icons/core`
- **Weight:** `regular`
- **ViewBox:** `256x256` (`viewportWidth = 256f`, `viewportHeight = 256f`)
- **Upstream path:** `assets/regular/<name>.svg`

## Included Icons (15)

| Kotlin Property | Source SVG |
|---|---|
| `OmamicIcons.SlidersHorizontal` | `sliders-horizontal.svg` |
| `OmamicIcons.CaretDown` | `caret-down.svg` |
| `OmamicIcons.CaretUp` | `caret-up.svg` |
| `OmamicIcons.CaretRight` | `caret-right.svg` |
| `OmamicIcons.Microphone` | `microphone.svg` |
| `OmamicIcons.MicrophoneSlash` | `microphone-slash.svg` |
| `OmamicIcons.Headphones` | `headphones.svg` |
| `OmamicIcons.SpeakerHigh` | `speaker-high.svg` |
| `OmamicIcons.X` | `x.svg` |
| `OmamicIcons.ArrowClockwise` | `arrow-clockwise.svg` |
| `OmamicIcons.Copy` | `copy.svg` |
| `OmamicIcons.Check` | `check.svg` |
| `OmamicIcons.Warning` | `warning.svg` |
| `OmamicIcons.Desktop` | `desktop.svg` |
| `OmamicIcons.Usb` | `usb.svg` |

## Optical Size Ladder

All vectors default to `GeometryTokens.size.iconLg` (`24.dp`) and are tinted via Compose `Icon(..., tint = ...)` or `Modifier.size(...)` using the `GeometryTokens.size` ladder:

- `GeometryTokens.size.iconSm` (`16.dp`) — inline indicators, badges, dense controls
- `GeometryTokens.size.iconMd` (`20.dp`) — list rows, compact buttons, input adornments
- `GeometryTokens.size.iconLg` (`24.dp`) — primary actions, top bar, default `ImageVector` intrinsic size

## Regeneration Notes

1. Download the `regular` weight SVGs from `https://raw.githubusercontent.com/phosphor-icons/core/main/assets/regular/<name>.svg` into a temporary directory outside the repository.
2. Parse every `<path d="..."/>` command (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`, `Q/q`, `T/t`, `A/a`, `Z/z`, including implicit repeated coordinates and compact arc flags) into Compose `PathBuilder` calls inside `ImageVector.Builder(..., defaultWidth = GeometryTokens.size.iconLg, defaultHeight = GeometryTokens.size.iconLg, viewportWidth = 256f, viewportHeight = 256f)`.
3. Keep `path(fill = SolidColor(Color.Black))` and avoid raw hex color literals or raw `.dp`/`.sp` literals.
4. Run `./gradlew checkKotlinFormat testFossDebugUnitTest` (or `:app:testFossDebugUnitTest`) after updating `OmamicIcons.kt`.
