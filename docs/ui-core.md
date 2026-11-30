# The Compose shell + Rust app core

The Android UI stays Jetpack Compose (App A). All app state, screen logic and
view models move into a Rust core inside `crates/phone/src/ui/`, structured
Elm-style (Event → Model → Effect) the way [Crux](https://github.com/redbadger/crux)
does it. Attempt #1 (a Dioxus UI) is preserved on the `dioxus-attempt-1`
branch; it was dropped because the goal is a native Android app and Android is
the only target.

## Bridge decision (evidence)

- `crux_core` 0.20.0 (stable, crates.io, MSRV 1.90) depends on
  `uniffi_bindgen =0.29.4`: stable Crux generates its shell interface with
  UniFFI. BoltFFI is Crux's unreleased main-branch direction.
- This repo pins `uniffi =0.32.2` with a working Gradle `GenerateBindings`
  task from `libomamic_phone.a`. Adopting Crux would put two uniffi majors
  (0.29 + 0.32) with two JNA generations into one APK.
- Decision: **keep UniFFI, hand-roll the small Elm core** inside the
  `omamic-phone` crate so there is one scaffolding, one bindgen run, one JNA.
  The core's surface (`process(Event) -> [Effect]` + `view(seen)`) is
  bridge-agnostic, so BoltFFI remains a drop-in option later.

## Architecture

- **Core (`crates/phone/src/ui/`, Rust):** the Model (every piece of app
  state), the Event enum (UI actions and platform results), `update()` (the
  port of `SessionViewModel` + `SessionService` decisions), Effects
  (engine ops run in-core on a control thread; platform requests go to the
  shell), and the ViewModel snapshot the shell renders. Decision logic
  (retry cadence, status line kind, direction-error mapping, USB link
  classification, voice draft rebase) is pure functions with unit tests
  ported from the Kotlin app.
- **Shell (Kotlin):** a dumb Material 3 renderer over immutable ViewModel
  snapshots, plus the capability executor: foreground service, permissions,
  DataStore prefs, KeyStore identity storage, NSD/USB discovery results,
  tether settings, clipboard, URI. Words stay in resources: the ViewModel
  carries *typed* state (status-line kind, failure variants), Kotlin maps
  them to strings and colors as `Failures.kt` already does.
- `SessionService` stays the foreground shell (promote, locks, notification)
  but its decisions arrive from the core.
- The old UniFFI engine API is unchanged; the core calls it in-process.

## Progress

- Phase 1 done: core skeleton (`UiCore`, events, effects, view), tested.
- Phase 2 done: pairing, discovery, USB follow, select, voice draft,
  service events, the reconnect cadence (the once-a-second tick) — 52 Rust
  tests green, clippy clean on host and aarch64/x86_64.
- Phase 3 done: the Kotlin shell runs the core — `SessionService` is the
  foreground/notification/locks shell only, `SessionViewModel` forwards
  events and renders `UiView`, the screens read the view, and the
  permission gate meets the core's effects. `assembleFossDebug` builds,
  25/26 Kotlin tests pass.
- Phase 4 open: device verification (pair, stream, mute, USB tether,
  permission flows, backgrounding, notification actions).

## Known issues (this machine)

- `IdentityStoreTest.concurrent_registry_operations` fails on this Windows
  box identically at `d0ece3d`, before any of this work — a host-JNA
  concurrency quirk; CI runs the suite on Linux where it passes.
- `opusic-sys` CMake caches flip generators when the Android SDK's cmake is
  on PATH for host builds; clear `target/*/build/opusic-sys-*` and keep the
  SDK cmake off PATH for host cargo commands.
