# Contributing to `omamic`

Thank you for your interest in contributing to `omamic`. Because `omamic` is engineered as a hardware-grade audio instrument, we hold both the audio engine and the UI to strict, automated quality gates.

Before making UI or design-system changes, please read [`DESIGN_PHILOSOPHY.md`](DESIGN_PHILOSOPHY.md).

---

## Branching and releases

- `dev` is the integration branch. Branch features from it: `feat/<name>`, `fix/<name>`.
- Open pull requests against `dev`, and squash merge them. The PR title must be a Conventional Commit (`feat:`, `fix:`, `perf:`, `docs:`). `packaging/release-notes.sh` builds release notes from commit subjects, and merge commits are invisible to it.
- `main` is the release line. It only receives merges from `dev` (or a hotfix branch) and release tags.
- Release: on `dev`, bump the workspace version in `Cargo.toml` and `versionCode` in `android/app/build.gradle.kts`. `versionName` is read from `Cargo.toml`. Commit, merge `dev` into `main`, tag `vX.Y.Z` on `main`, and push the tag. `.forgejo/workflows/release.yml` builds and publishes it.
- Hotfix: branch `hotfix/<name>` from `main`, fix, tag, then merge back into `dev` so the next release keeps the fix.
- `gh-pages` only feeds GitHub Pages. Do not use it for source.

`packaging/check-version.sh` runs in CI and fails when the workspace version changed without a higher Android `versionCode`.

## 1. Development Environment

The workspace is pinned to Rust 1.99.0 (`rust-toolchain.toml`), edition 2024. The workspace has no optional Cargo features; `--all-features` is used by CI for uniformity.

### Linux

Install the Rust toolchain with `rustfmt` and `clippy`, plus the native libraries and tools used by the desktop build and tests:

- `pkg-config`, `cmake` and the `pipewire` and `libpulse` development packages (the Nix shell also includes `wireplumber`, `pulseaudio` and `cargo-deny`).
- `cargo-deny` 0.22.3 for the dependency-policy gate and `cargo-about` 0.9.3 (installed automatically by `packaging/licenses.sh` into `target/tools` when absent).
- For the live audio route integration tests (`crates/desktop/tests/routes.rs`) the test harness starts `pipewire`, `wireplumber` and `pulseaudio`; these binaries must be on `PATH`. If `CI` is set, or `OMAMIC_REQUIRE_AUDIO_TESTS` is non-empty, missing audio binaries fail the tests instead of skipping them. `pactl` is used by `omamic doctor` and the route tests' environment is otherwise isolated through `PATH`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` and related variables.

The repository includes `flake.nix` with development shells:

```sh
nix develop                 # Linux desktop development shell
nix develop .#android       # Android SDK/NDK + Rust cross-build shell
nix develop .#windows       # Windows cross-linker shell
```

The Linux shell sets `OMAMIC_DATA_DIR` to the DeepFilterNet model directory from `flake.nix`. Outside Nix, fetch the checksum-verified model with `packaging/fetch-model.sh target/model` and point `OMAMIC_DATA_DIR` at `target/model` when running the service.

### Android

Required toolchain versions are defined by `flake.nix` and `android/app/build.gradle.kts`: JDK 17, Android platform 37, build-tools 36.0.0, NDK 28.2.13676358, CMake 3.22.1, `cargo-ndk`, and Rust targets `aarch64-linux-android` and `x86_64-linux-android`. The Gradle build invokes `cargo ndk -p omamic-phone` for the selected ABIs and `cargo run -p uniffi-bindgen` to generate Kotlin bindings.

Use a physical Android device over ADB for UI/audio verification (emulators cannot accurately verify low-latency AAudio/Oboe paths or haptics). Both `foss` (default minimum API 23) and `play` (minimum API 24) product flavors compile from the same codebase with no advertising or telemetry SDKs.

### Fonts (if updating OpenMono)

Python 3 with `fonttools` (`pyftsubset`) for deterministic glyph subsetting via `android/scripts/subset_openmono.py` and `android/scripts/verify_openmono.py`.

---

## 2. Design System & UI Rules (Strictly Enforced)

All production UI lives under `android/app/src/main/java/audio/omamic/ui/` and composes locked primitives from `android/app/src/main/java/audio/omamic/design/components/` and tokens from `android/app/src/main/java/audio/omamic/design/tokens/`.

1. **Zero raw color literals** (`Color(0x...)`, `#RRGGBB`) outside `design/themes/omarchy/*` and `design/tokens/*`.
2. **Zero raw `.dp` or `.sp` magic numbers** inside `design/components/**`, `ui/**`, or `src/debug/**`. Add named constants to `GeometryTokens.kt` or `TypeTokens.kt` instead.
3. **Zero decorative chrome:** No `shadow(`, `shadowElevation`, `Brush.`, `shimmer`, `BlurEffect`, `spring(` overshoot, or emoji used as UI icons.
4. **Zero theme-name branching:** Never write `if (themeId == ...)` or `when (theme)` in UI or component code. Everything must work across all **25 Omarchy themes** (dark, light, and monochrome) purely through `ThemeColors`.
5. **Strict font roles:** Use **Satoshi** for human UI copy and **OpenMono Kinky Nerd** for numeric/system telemetry. Never mix both inside a single button or tab.
6. **Strict engine truth:** Never add unwired controls, mock meters, or fake telemetry. Real-time audio levels must be read in the draw phase (`Canvas` state lambdas) with zero per-frame Compose recomposition.
7. **Unified iconography:** Add new icons exclusively from **Phosphor (`regular` weight)** compiled into `OmamicIcons` (`design/icons/`). Do not import `material-icons-extended`.
8. **Debug harness isolation:** `DesignSystemHarnessActivity` and preview-only components must remain strictly under `src/debug/` with **0 references** in release manifests or DEX.

---

## 3. Build & Verification Gates

Every check below must pass before opening a pull request.

### Rust & Repository CI Gates

CI runs the following checks from the repository root (`.forgejo/workflows/ci.yml`):

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo deny check
packaging/licenses.sh && git diff --exit-code -- licenses/
```

The workspace test run includes the `omamic-state` property tests (`crates/state/tests/model_sim.rs` and per-module `proptest` cases), the core secure-peer tests, desktop device/CLI tests and the Linux live audio route tests. Focused commands:

```sh
cargo test -p omamic-state --locked
cargo test -p omamic-core --locked
cargo test -p omamic --test routes --locked
cargo test -p omamic --test devices --locked
```

Release desktop packaging builds use:

```sh
cargo build --locked --profile dist -p omamic
```

### Android Format, Unit Tests, Lint & Multi-Flavor Builds

Run from `android/`:

```sh
./gradlew formatKotlin
./gradlew checkKotlinFormat :app:testFossDebugUnitTest :app:testPlayDebugUnitTest :app:lintFossDebug :app:lintPlayDebug :app:assembleFossDebug :app:assembleFossRelease :app:assemblePlayRelease --no-daemon --console=plain
```

### Static Anti-Pattern Audit (Must Return 0 Matches)

Run from `android/`:

```bash
grep -RInE 'Color\(0x|#[0-9A-Fa-f]{6,8}|0x[0-9A-Fa-f]{8}' app/src/main/java/audio/omamic/design/components app/src/main/java/audio/omamic/design/icons app/src/main/java/audio/omamic/ui app/src/debug --include='*.kt'
grep -RInE '[0-9]+(\.[0-9]+)?\.(dp|sp)' app/src/main/java/audio/omamic/design/components app/src/main/java/audio/omamic/ui app/src/debug --include='*.kt'
grep -RInE 'shadow\(|shadowElevation|Brush\.|shimmer|BlurEffect' app/src/main/java/audio/omamic/design/components app/src/main/java/audio/omamic/ui app/src/debug --include='*.kt'
grep -RInE 'theme\s*==|themeId\s*==|when\s*\(.*theme|osaka-jade|catppuccin|tokyo-night' app/src/main/java/audio/omamic/design/components app/src/main/java/audio/omamic/ui --include='*.kt'
grep -RIn 'spring(' app/src/main/java/audio/omamic/design/components app/src/main/java/audio/omamic/ui app/src/debug --include='*.kt'
```

Also verify clean whitespace with `git diff --check`.

### Font Subsetting Verification (Only if Modifying Fonts)

Run from `android/`:

```bash
python3 scripts/verify_openmono.py
```

---

## 4. Crate invariants

- **`omamic-state` is sans-IO and deterministic.** It compiles with `#![forbid(unsafe_code)]` and denies clippy `disallowed_types`/`disallowed_methods` configured in `crates/state/clippy.toml`: no `Instant`/`SystemTime`, `Mutex`/`RwLock`/`OnceLock`, threads, sockets, file access, environment access, printing or hash collections. State transitions must be driven by explicit events and injected time, and effects must be returned as data rather than performed inside the crate.
- **Unsafe code is documented.** The workspace denies `clippy::undocumented_unsafe_blocks` and `clippy::multiple_unsafe_ops_per_block`. Every unsafe operation needs a `SAFETY:` justification, one logical unsafe operation per block where practical; do not bypass the lints with allowances unless the reason is documented.
- **Serialized writes.** Desktop trust/settings mutations go through the coordinator and persistence actor; do not write state files directly from UI/audio tasks. Use the existing atomic write helpers and preserve fail-closed handling for trust files.
- **Wire strictness.** Control schemas reject unknown fields and validate bounds at decode time. Do not loosen validation or add a new protocol version field value without updating both Rust and Android owners, tests and the pairing URI version.
- **Model manifest.** Noise-suppression model filenames and SHA-256 hashes live in `packaging/models.json`; `packaging/fetch-model.sh` and `omamic doctor` use it. Keep the model installed by release packaging synchronized with the manifest.
- **Android native bridge.** The C++ Oboe adapter and CMake build are part of the Android build. Keep `crates/phone` UniFFI types and the Kotlin app in step when changing exported records or enums.

---

## 5. Licenses and third-party notices

`licenses/desktop.txt` and `licenses/android.txt` are generated by `cargo-about` from the manifests and `licenses/template.hbs`. After adding, removing or updating a dependency, regenerate them from the repository root:

```sh
packaging/licenses.sh
git diff --exit-code -- licenses/
```

The script uses `cargo-about` 0.9.3 (installing it into `target/tools` if the matching version is absent) and generates notices for the desktop targets (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`) and the Android targets (`aarch64-linux-android`, `x86_64-linux-android`). Commit regenerated files together with dependency changes; do not hand-edit generated license files. `LICENSE`, `LICENSE-EXCEPTION`, `THIRD_PARTY_NOTICES` and `licenses/*` are legal files and should not be modified casually.

---

## 6. Hardware QA Expectations for UI & Audio PRs

If your PR modifies screens, components, permissions, or audio session wiring, verify on a physical Android device and note the device model/Android API in your PR description:

- **Themes:** Spot-check at least one dark (`osaka-jade`), one light (`flexoki-light`), and one monochrome (`vantablack`) theme.
- **Viewport stress:** Verify zero overlap or clipped labels at `360 dp` width with `1.3×` font scale, and in landscape desk-stand mode.
- **Audio lifecycles:** Confirm **Microphone** and **PC Audio** operate independently and simultaneously without dropping AAudio streams or leaking `FLAG_KEEP_SCREEN_ON`.
- **Repo hygiene:** Do not commit temporary QA screenshots, PDFs, or large binary captures to git history.

---

## 7. Pull Request Checklist

- [ ] Rust and repository gates pass (`cargo fmt`, `cargo clippy`, `cargo test`, `cargo deny check`, `licenses/` up to date if dependencies changed).
- [ ] Android code formatted (`./gradlew checkKotlinFormat`), unit tests/lints pass, and both `fossRelease` and `playRelease` compile cleanly when touching Kotlin, Android resources, Gradle, or UniFFI/native code.
- [ ] Static anti-pattern audit returns **0 violations** and `git diff --check` is clean.
- [ ] New UI state, engine, protocol/state-machine, pairing/trust, audio routing, or storage failure behavior includes deterministic tests.
- [ ] Documentation is updated only with behavior that exists in the current code (no removed, parked, or disabled paths).
- [ ] PR description explains *what* changed, *why*, and how it was verified on hardware when applicable.

Security reports should follow [SECURITY.md](SECURITY.md). By participating, follow [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
