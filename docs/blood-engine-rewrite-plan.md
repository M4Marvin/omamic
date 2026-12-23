# `omamic` Full Rust-to-Blood Engine Rewrite Plan, Audit Findings & Open Questions

> **Document Status:** Proposal & Technical Blueprint (Pre-Phase 0)
> **Audited Snapshots (2026-12-23):**
> - **`omamic`:** `dev @ ad4f3bc` (`v0.9.0`) — **69,953 LOC Rust** across 4 crates (`crates/state`, `crates/core`, `crates/desktop`, `crates/phone`) + **20,445 LOC Kotlin** (`android/app`, UniFFI 0.32.2 + Oboe C++).
> - **`anomalyco/blood`:** `HEAD @ 724f2119` (`v0.0.19`) — self-hosted definition-addressed systems language (4,646 `.blood` files, 70 packages, 35 apps).
> - **Design Rule:** Every wire field, constant, DSP equation, Blood effect signature, `pkg/verify` driver, FFI boundary, and Rust-to-Blood trap in this document is verified directly against upstream source so implementation waves have zero ambiguity.

---

## Table of Contents

1. [Executive Summary & Capability Realism Matrix](#1-executive-summary--capability-realism-matrix)
2. [Target Workspace Layout & Capability Firewall (`workspace.blood`)](#2-target-workspace-layout--capability-firewall-workspaceblood)
3. [Proper Design of Blood's Inbuilt Effect System (`service`, `layer`, `bundle`, `provide`, `fails`)](#3-proper-design-of-bloods-inbuilt-effect-system-service-layer-bundle-provide-fails)
4. [Proper Design of Blood's Inbuilt Verification System (`pkg/verify` + Built-in Runner)](#4-proper-design-of-bloods-inbuilt-verification-system-pkgverify--built-in-runner)
5. [Exact Verbatim `omamic` Contracts (Zero-Drift Reference)](#5-exact-verbatim-omamic-contracts-zero-drift-reference)
6. [Rust-to-Blood Pitfall Guardrails (18 Verified Traps)](#6-rust-to-blood-pitfall-guardrails-18-verified-traps)
7. [Complete 1:1 Rust → Blood File & Module Migration Map](#7-complete-11-rust--blood-file--module-migration-map)
8. [Hard-Edge Engineering Specifications (RT Audio, Android JNI, `ffi_quic`)](#8-hard-edge-engineering-specifications-rt-audio-android-jni-ffi_quic)
9. [Phased Strangler-Fig Rollout & Objective Exit Gates](#9-phased-strangler-fig-rollout--objective-exit-gates)
10. [Open Questions & Architectural Decisions Sign-Off Checklist](#10-open-questions--architectural-decisions-sign-off-checklist)
11. [Appendix A — Blood Language (`anomalyco/blood` `v0.0.19`) Audit Findings](#11-appendix-a--blood-language-anomalycoblood-v0019-audit-findings)
12. [Appendix B — `omamic` (`v0.9.0`) Codebase, `unsafe`, Test & Android UniFFI Audit Findings](#12-appendix-b--omamic-v090-codebase-unsafe-test--android-uniffi-audit-findings)

---

## 1. Executive Summary & Capability Realism Matrix

`omamic` already has the ideal architecture for Blood: pure deterministic state machines (`crates/state`), zero-allocation real-time audio DSP (`crates/core`), and an effectful OS/hardware shell (`crates/desktop`, `crates/phone`). Rewriting in Blood replaces `clippy.toml` bans, manual trait-mocking boilerplate, `'static` lifetime `transmute`s, 159 Win32 GDI `unsafe` ops, and random-walk `proptest`s with **compiler-checked purity, typed effects, linear handles, `@budget(0 alloc)` RT proofs, and formal finite-state + liveness + DPOR verification**.

| Subsystem | Current Rust LOC | Target Blood Ring | Headline Blood Features Used | Verified Upstream Gaps & Exact Mitigation |
| :--- | ---: | :--- | :--- | :--- |
| **`crates/state`** + `model_sim.rs` | 19,643 | **Ring 0 (`caps: []`)** | Compiler-enforced purity (`caps: []`), refinement types, `@std.Json(deny_unknown_fields: true)`, `pkg/verify` (BFS, liveness, `conform`/`refine`, `linearizable`, `ReachTracker`, `verify.breaks`, `@derive(verify.Statechart)`) | None — 100% pure Blood today |
| **`crates/core` DSP & Protocol** (`receiver`, `clock_skew`, `limiter`, `protocol`, `pcm`) | 3,522 | **Ring 0 (`caps: []`)** + `ffi_opus` | `@budget(max_heap_allocs: 0, max_buffer_copies: 0)` test wrappers, BIR bounds/overflow proofs, `std.simd` (`f32x4`/`f32x8`), formally verified lock-free `omamic_spsc` | `std.sync.Channel` uses a `Mutex`; no lock-free SPSC in `std` → build `omamic_spsc` on `CachePadded<Atomic<u64>>` + prove with `explore_dpor` + `WeakMem` + `linearizable`; keep `libopus` via `ffi_opus` |
| **`crates/core` Transport** (`transport.rs`, `wake.rs`) | 773 | **Ring 1 service + Ring 2 FFI** | `service QuicTransport`, `QuicTransport.Sim` over `std.sim.NetEnv`, linear `QuicConn` handles, composable `..` fault-injection layers | **Gap #1:** `pkg/quic` lacks mTLS, custom verifier/pinning, and Windows; `pkg/tls` is unaudited & lacks mTLS → wrap `libngtcp2` + OpenSSL 3.x in `packages/ffi_quic` behind `service QuicTransport` |
| **`crates/desktop` Engine, CLI, IPC, Discovery, Doctor** | ~18,000 | **Ring 1 (`needs` only)** + tiny `ffi_sys_*` | `service`/`layer`/`provide` DI, `scope`/`race`/`with_timeout`, `@derive(cli.Command, std.Json)`, pure-Blood mDNS (`join_multicast_v4`), zero-C `pkg/tui` live dashboard, `std.sim.SimHost` tests | `std.sys.Unix` is stream-only (no `SOCK_DGRAM` for `sd_notify`, no `SO_PEERCRED`/`flock`/`eventfd`) → tiny `packages/ffi_sys_{linux,win}`; D-Bus over `std.sys.Unix` or `sd-bus` shim |
| **`crates/desktop` Audio Backends & Voice DSP** | ~14,000 | **Ring 0 DSP + Ring 2 FFI** | Zero-alloc SIMD HPF/EQ/AGC/Expander/Limiter + Kaiser resampler, linear hardware handles, zero PipeWire `'static` `transmute`s | PipeWire/Pulse/WASAPI need local FFI shims; **DeepFilterNet3/DPDFNet** binds `libonnxruntime` C API via `packages/ffi_onnx` (replaces `tract-onnx`, faster & smaller) |
| **`crates/desktop` Windows Tray & Pairing UI** | ~2,000 (159 `unsafe` ops) | **Ring 1 (`pkg/ui`) + tiny Win32 tray FFI** | Replace 1,746 LOC of raw `unsafe` Win32 GDI with safe declarative `pkg/ui` GPU UI (and ship on Linux/macOS too!) | Blood `windows-x64` is experimental in `0.x`; validate with an early smoke gate in Phase 5 |
| **`crates/phone` + Android Bridge** | 6,171 | **Ring 1 + Ring 2 (`cdylib` + `pkg/jni` + Oboe)** | Shared `omamic_state`/`omamic_dsp`, `std.hot.box_new_shared` cross-thread handles, Blood's first-party `pkg/jni`, `@export` + `--emit-header` | **Gap #2:** Blood supports `android-arm64` `cdylib` only (**NDK API 28+**, **no `x86_64-linux-android`**, **no Android `staticlib`**) → invert CMake link & gate Phase 6 cutover on ABI strategy |

> **Pre-Alpha Honesty Gate (`anomalyco/blood` v0.0.19):**
> Blood's own `.github/SECURITY.md` explicitly states that the ownership checker *"still accepts some unsafe programs"*, Windows is experimental, and syntax/APIs may break before 1.0. Therefore, this plan enforces a **Strangler-Fig + Differential-Oracle** rollout: Rust remains intact and tested in parallel until Blood passes bit-for-bit oracle parity, live cross-language wire interop, 24h `BLOOD_RT_SCRUB=1` / `BLOOD_RT_GUARD=1` soak tests, and upstream stability checks.

---

## 2. Target Workspace Layout & Capability Firewall (`workspace.blood`)

Blood enforces security boundaries **at the package manifest level** — impossible in Cargo. Only Ring 2 leaf packages may declare `ffi: Ffi { ... }` or touch `std.Unsafe`.

```mermaid
flowchart TD
    subgraph Ring0["Ring 0 — 100% Pure Blood (caps: [], no ffi, zero std.Unsafe, verdict-cached)"]
        STATE["packages/omamic_state\nDesktopCore, PhoneCore, wire v3,\nTrustStore, PhoneRegistry, SAS, PairingUri"]
        DSP["packages/omamic_dsp\nReceiver, SincASRC, ClockSkew, Limiter,\nVoicePipeline (HPF/EQ/AGC/Expander), Kaiser"]
        SPSC["packages/omamic_spsc\nLock-free CachePadded Atomic SPSC\n(DPOR + WeakMem + Linearizable proved)"]
        VERIFY["packages/omamic_verify\nExact + Folded BFS, Liveness, Conform/Refine,\nWing-Gong, ReachTracker, verify.breaks"]
    end

    subgraph Ring1["Ring 1 — Effectful Services & Apps (zero std.Unsafe, explicit needs/fails)"]
        MDNS["packages/omamic_mdns\ncaps: [.Net, .Clock]\nPure IPv4 mDNS (_omamic._udp.local.)"]
        ENGINE["packages/omamic_engine\nServices + Coordinator, MediaPump,\nAudioSupervisor, Persistence, IPC, Doctor"]
        APP_CLI["apps/omamic\n@derive(cli.Command), pkg/tui dashboard,\nRoot main() provide wiring"]
        APP_UI["packages/omamic_ui\npkg/ui GPU pairing & readiness window\n(Windows + Linux + macOS)"]
        PHONE["packages/omamic_phone\nPhoneEngine actor, OboeActor,\nstd.hot handles, @export + pkg/jni"]
    end

    subgraph Ring2["Ring 2 — Audited Local-FFI Perimeter (allow_ffi, explicit symbols & allow_callbacks)"]
        FFI_QUIC["packages/ffi_quic\nlibngtcp2 + OpenSSL 3.x mTLS,\nexact-DER pin, clock clamp, DSCP EF"]
        FFI_CODEC["packages/ffi_opus, ffi_rnnoise, ffi_onnx\nlibopus (DRED+PLC), librnnoise,\nlibonnxruntime (DeepFilterNet3/DPDFNet)"]
        FFI_AUDIO["packages/ffi_pipewire, ffi_pulse,\nffi_wasapi, ffi_oboe\nLinear streams + zero-alloc RT trampolines"]
        FFI_SYS["packages/ffi_sys_linux, ffi_sys_win\neventfd, sd_notify, flock, SO_PEERCRED,\nDPAPI, MMCSS, Win32 tray, IPolicyConfig"]
    end

    VERIFY --> STATE
    VERIFY --> DSP
    VERIFY --> SPSC
    ENGINE --> STATE
    ENGINE --> DSP
    ENGINE --> SPSC
    ENGINE --> MDNS
    APP_CLI --> ENGINE
    APP_UI --> ENGINE
    PHONE --> STATE
    PHONE --> DSP
    PHONE --> SPSC
    ENGINE -. "needs { QuicTransport, AudioHost, VoiceEngine, PersistStore, SysHost }" .-> Ring2
    PHONE -. "needs { QuicTransport, AudioHost, Codec, RegistryPersist }" .-> Ring2
```

### Exact `workspace.blood` & `package.blood` Manifest Templates (Verified Blood Syntax)

```blood
// blood/workspace.blood
Workspace {
    toolchain: "0.0.19"
    members: [
        "packages/omamic_state",
        "packages/omamic_dsp",
        "packages/omamic_spsc",
        "packages/omamic_mdns",
        "packages/omamic_engine",
        "packages/omamic_ui",
        "packages/omamic_phone",
        "packages/omamic_verify",
        "packages/ffi_quic",
        "packages/ffi_opus",
        "packages/ffi_rnnoise",
        "packages/ffi_onnx",
        "packages/ffi_pipewire",
        "packages/ffi_pulse",
        "packages/ffi_wasapi",
        "packages/ffi_sys_linux",
        "packages/ffi_sys_win",
        "apps/omamic",
    ]
}
```

```blood
// blood/packages/omamic_state/package.blood — Ring 0: mechanically pure
Package {
    name: "omamic.state"
    caps: []
    test_deps: [
        Dep { name: "verify", source: .Blood }
    ]
}
```

```blood
// blood/packages/ffi_quic/package.blood — Ring 2: explicit symbol & link firewall
Package {
    name: "omamic.ffi.quic"
    caps: [.Net, .Clock, .Random]
    ffi: Ffi {
        symbols: ["omamic_quic_*"]
        common: Link {
            c_sources: ["csrc/quic_shim.c"]
            include_dirs: ["csrc"]
            c_flags: ["-std=c11", "-O2", "-Wall", "-Wextra"]
            libs: ["ngtcp2", "ngtcp2_crypto_ossl", "ssl", "crypto"]
        }
        windows: Link {
            libs: ["ws2_32", "crypt32", "bcrypt"]
        }
    }
}
```

**Critical Manifest Rules (from `docs/guide/packages.md` & `docs/guide/ffi.md`):**
1. Workspace deps must cover every capability in **both** the package's own `caps` and the parent's `Dep.caps` (including `test_caps`).
2. External/fetched packages start with `caps: []` and zero FFI — transitive permissions require root `Grant { via, caps }` in `workspace.blood`.
3. Every `@export` / `@c_fn` callback inside an external package must be explicitly named in `allow_callbacks`; `std.Unsafe` is **only** permitted in local packages declaring `ffi: Ffi { ... }`.
4. `packages/omamic_state`, `omamic_dsp`, `omamic_spsc`, and `omamic_verify` declare `caps: []` and **no `ffi`** — the compiler itself makes ambient IO, system clocks, randomness, or `std.Unsafe` a hard compile error (replacing `crates/state/clippy.toml`).

---

## 3. Proper Design of Blood's Inbuilt Effect System (`service`, `layer`, `bundle`, `provide`, `fails`)

This is a core architectural pillar — **do not recreate Rust's `Arc<dyn Trait>` or manual mock structs.** Use Blood's native algebraic-effect / static-DI system properly, obeying every compiler wiring rule.

### 3.1 The 7 Architectural Rules for Using Blood Effects Properly
1. **Functions declare `needs { ... }` and `fails { ... }`; ONLY roots (`main`, `test`, or needs-free local-FFI `@export` entries) call `provide { ... }`.** Helpers never call `provide` for host services (`service_wiring` error otherwise).
2. **State machines (`omamic_state`) stay `needs {}` pure** — time (`MonoMs`, `UnixSecs`) and randomness (`nonce`, `jitter_sample`) are explicit inputs/values, keeping every state test in Blood's **pure verdict cache** (`needs {}`, fiber-free).
3. **Engine orchestration (`omamic_engine`) consumes Blood `service`s, never raw `extern service`s:**
   - Every hardware/OS/network dependency is a Blood `pub service` with typed `fails { ... }` rows.
   - Local-FFI packages implement `pub layer <Service>.Live: <Service> needs { ... }` bridging to their private `extern service`.
   - Layer ops may **narrow or omit** a service op's `fails` row, never widen it (e.g., an in-memory fake layer can be infallible!).
4. **Stateful layers own lifecycle & LIFO teardown automatically:**
   - Constructor params MUST be `view` or `move` (**never `mut`** — compiler refuses with `layer_captures_borrow`).
   - Bind resources via ordered `let` steps inside the `layer`, and register cleanup with `defer` / `errdefer` (each a single direct, non-generic call; `errdefer` cannot fail!).
   - `provide { L1, L2, ... }` topologically sorts distinct-service dependencies and tears down stateful layers in exact **LIFO** order.
   - Linear `Shared`/`Mutex` fields auto-release on `provide` exit; linear `Channel`/`Sink`/hardware handles MUST have an explicit `defer close(move h)`.
5. **Use trailing `..` forwarding layers for cross-cutting fault injection, logging, and telemetry!**
   - Same-service wrapping layers (`layer S.Wrap: S needs { S } { fn op(...) { ... } .. }`) delegate every omitted non-`priv` op automatically and stack **left-to-right above the base** (last wrapper in `provide { Base, W1, W2 }` sits closest to the body!).
   - **Zero test hooks in production code:** Instead of polluting `Coordinator` or `PersistenceHandle` with `#[cfg(test)]` fault flags, tests compose `provide { PersistStore.Mem, PersistStore.SyncUncertainOnNext }` or `provide { AudioHost.Fake, AudioHost.DropOnRebind }`!
6. **Narrow `fails` rows & structured error handling:**
   - Never collapse everything into `String` errors! Use typed `Discard` error enums (`TransportError`, `AudioError`, `PersistError`, `IpcError`, `Code`) with `fail .Variant`, `?`, right-associative `??`, and exhaustive `try { ... } catch { ... }` (avoiding `SilentCatch`/`EmptyCatchSwallow` warnings; keep catch guards pure read-only).
   - Remember: **`defer` does NOT run on runtime traps** — only on fallthrough, `return`, `?`, `fail`, `break`, `continue`. Handle fallible linear cleanup locally before returning a linear value (`linear_not_consumed`).
7. **Bundle layers cleanly — and never confuse Blood's three simulated clocks!**
   - `std.sim.SimHost` = full deterministic host bundle (`SimClock, SimRandom, std.sys.SimFs, SimNet, SimPoll, SimSysEnv, std.sys.Stdio.Null, std.sys.Process.Test`), provided alongside its 5 stateful stores: `std.sim.SimTapeStore, std.sim.SimClockStore, std.sim.SimNetStore, std.sim.SimDisk, std.sim.SimEnvStore`.
   - `std.sim.NetEnv` = focused network bundle (`SimClock, SimNet, SimPoll`), provided alongside `SimTapeStore, SimClockStore, SimNetStore` (add `std.sys.Dns.Memory` + `std.sys.DnsTable` if DNS is needed).
   - **Clock distinction (do NOT mix!):**
     - `std.sim.SimClock` (`needs { ClockCtrl }`) → pairs with `NetEnv` / `SimHost`.
     - `std.tasks.SimClock` (no `needs`) → VM virtual fiber clock, pairs with `std.tasks.Tasks.Deterministic` under `blood test --engine vm`.
     - `std.sys.Clock.Test` (provides both `Clock` + `Clock.TestControl`) → standalone unit tests (`provide { std.sys.Clock.Test }` alone, never separately).
   - `std.sys.MemFs` = standalone fresh in-memory `Fs` per `provide` (zero constructor params).
   - `std.sys.Stdio.Capture` = fresh captured `Stdio` + `Stdio.CaptureControl` per `provide`; put wrappers inside it.

### 3.2 Concrete `omamic` Service & Layer Hierarchy (Idiomatic Blood)

```blood
namespace omamic.engine.services

// 1. QUIC v1 + mTLS Transport
pub service QuicTransport {
    fn open_server(bind: IpV4, port: u16, id: Identity) -> QuicListener fails { TransportError };
    fn connect_pinned(target: SocketAddr, pin: CertDer, id: Identity) -> QuicConn fails { TransportError };
    fn connect_provisional(target: SocketAddr, id: Identity) -> QuicConn fails { TransportError };
}

// 2. Hardware Audio Host (PipeWire / Pulse / WASAPI / Oboe / Fake)
pub service AudioHost {
    fn open_mic(cfg: MicConfig) -> MicHandle fails { AudioError };
    fn open_capture(route: Route) -> CaptureHandle fails { AudioError };
    fn list_outputs() -> Vec<Endpoint> fails { AudioError };
    fn default_output() -> Option<EndpointText> fails { AudioError };
}

// 3. Persistence & Identity Protection (atomic write + parent fsync + DPAPI/0600)
pub service PersistStore {
    fn load_identity() -> Option<Identity> fails { PersistError };
    fn save_identity(id: Identity) -> () fails { PersistError };
    fn load_settings() -> PersistedSettings fails { PersistError };
    fn save_settings(s: PersistedSettings) -> () fails { PersistError };
    fn load_trust() -> TrustStore fails { PersistError };
    fn save_trust(t: TrustStore) -> () fails { PersistError };
}

// 4. Voice Neural Suppression Host (Inline RNNoise / Background ONNX / Fake)
pub service VoiceEngine {
    fn spawn_worker(cfg: VoiceSettings) -> VoiceWorkerHandle fails { VoiceError };
    fn available_algorithms() -> SuppressionList;
}

// 5. OS Integration (Power Sleep, Approval UI, Systemd Notify, Thread Priority)
pub service OsHooks {
    fn notify_ready() -> ();
    fn notify_stopping() -> ();
    fn request_approval(code: str, peer: DisplayName) -> ApprovalHandle fails { ApprovalError };
    fn raise_audio_priority() -> ();
}

// Composable fault-injection wrapper using `..` forwarding (tests only!)
pub layer PersistStore.SyncUncertainOnNext: PersistStore needs { PersistStore } {
    fn save_settings(s: PersistedSettings) -> () fails { PersistError } {
        PersistStore.save_settings(s)?
        fail PersistError.SyncUncertain { detail: "injected fsync failure" }
    }
    ..
}
```

**Production root wiring (`apps/omamic/main.blood`):**
```blood
pub bundle DesktopLive = {
    QuicTransport.Ngtcp2,
    AudioHost.LinuxAuto,      // selects PipeWire vs PulseAudio
    PersistStore.Disk,
    VoiceEngine.Live,
    OsHooks.Linux,
    std.tasks.PoolTasks,
}

pub fn main() -> u8 needs { std.sys.Stdio } {
    provide { std.sys.Host, DesktopLive } {
        try { run_cli()? } catch {
            e => { std.sys.Stdio.eprintln("omamic: $e"); 1u8 }
        }
    }
}
```

**Deterministic full-stack integration test (zero OS audio, zero sockets, zero sleeps!):**
```blood
test "handover under storage sync-uncertain fault" (seed: u64, mut t: std.Tape) {
    provide {
        std.sys.MemFs,
        std.tasks.Tasks.Deterministic,
        std.tasks.SimClock,
        std.sys.Stdio.Capture,
        QuicTransport.InMemory,
        AudioHost.Fake,
        PersistStore.Mem,
        PersistStore.SyncUncertainOnNext,
        VoiceEngine.Fake,
        OsHooks.Noop,
    } {
        run_handover_scenario(mut t)?
    }
}
```

---

## 4. Proper Design of Blood's Inbuilt Verification System (`pkg/verify` + Built-in Runner)

We will use **every layer** of Blood's verification stack for what it is mathematically designed for — never confusing sampled evidence (`.Sampled`) or bounded searches (`.Bounded`) with formal proofs (`.Proved`).

### 4.1 The 7-Tier Verification Architecture for `omamic`

| Tier | Blood Primitive | Target in `omamic` | What It Proves (Exact Verdict) |
| :--- | :--- | :--- | :--- |
| **V1. Exhaustive Safety & Deadlock** | `Spec.fold().explore(.{ deadlock: true })` (`Symmetric<S>`) | Coupled `DesktopCore` + 3 symmetric `PhoneCore`s + bounded wire queues | Concrete safety + deadlock freedom across isomorphic phone permutations (up to `SYM_CONCRETE_LIMIT = 32,768`) → **`.Proved`** |
| **V2. Temporal Liveness** | `Spec.explore(...)` + `Spec.liveness(...)` on **`Exact<M, S>`** (never folded!) | Coupled `DesktopCore` + 2 `PhoneCore`s with `Temporal<S, A, P, K>` (`Weak`/`Strong` fairness) | Proves via Tarjan SCCs: (1) `LeadsTo(PairingStarted, PairingTerminal)`, (2) `LeadsTo(HandoverStarted, LeaseResolved)`, (3) `LeadsTo(SettingsOpPending, SettingsOpSettled)`, (4) `AlwaysEventually(NoOrphanWorkers)` → **`.Proved`** |
| **V3. Implementation Conformance & Refinement** | `Spec.conform(...)` & `Spec.refine(..., max_stutter: 1)` on **`Exact<M, S>`** | Concrete `DesktopCore` + `PhoneCore` + `Wire` codec implementing `Sut<I, A>` + `Snapshot<Snap>` | Proves every reachable edge AND every illegal action (`Refused`) of the real Blood implementation refines the abstract model → **`.Proved`** |
| **V4. Concurrent Linearizability** | `Spec.linearizable(...)` (Wing–Gong + Lowe memo + `Call.indeterminate`) | `StreamSession` epoch CAS, `ActiveGate` monotonic command tickets, `TrustStore` concurrent touch/evict | Proves real-time + per-client program-order linearizability even under crashed/indeterminate (`return_t: .None`) calls → **`.Proved`** |
| **V5. Lock-Free Memory-Model DPOR** | `verify.explore_dpor(ConcConfig, ...)` + `verify.WeakMem.new(2, 4)` | `packages/omamic_spsc` (`Acquire`/`Release` head/tail ring) + `WakeFd` gap flag | Exhaustive DPOR with sleep sets under weak memory visibility — proves zero lost samples, zero torn reads, zero lost wakeups under `Acquire`/`Release` |
| **V6. Antithesis Reachability + Fail-First Planted-Bug Gates** | `verify.ReachTracker` + `SwarmMask` + `verify.breaks(..., op:, kind:).assert_caught()` | All campaigns + ported PR #8 planted-bug suite (`mutants_tests.blood`) | (1) Predeclared `rt.expect(.Sometimes, ...)` / `.Always` / `.Reachable` prevents vacuous passes; (2) Every planted bug mutant MUST return `.Violated` with the exact pinned `FailureId` (`.Proved`/`.Bounded`/`.Sampled`/`.Unknown` fails CI as `Survived`!) |
| **V7. Differential Oracle & Zero-Alloc RT Budgets** | `verify.compare` + `std.Tape` shrinking (`bt1_...`) + `@budget(max_heap_allocs: 0, max_buffer_copies: 0)` | Rust `omamic` oracle vs Blood `omamic_state`/`omamic_dsp` + every RT hot path | Bit-for-bit behavioral equivalence with Rust `v0.9.0` (ShortLex-shrunk minimal counterexamples + `bt1_` regression tokens) AND zero heap allocation / zero copy guarantee on all RT audio paths |

### 4.2 Concrete Verbatim Verification Blueprints (Verified `pkg/verify` Signatures)

#### A. Statechart Auto-Generation (`@derive(verify.Statechart)`)
Annotate every core state enum (`LeaseState`, `MicSessionState`, `PlaybackSessionState`, `PendingSettingsOp`, `PairingSlot`, `ConnLifecycle`, `HardwareAudioState`, `PairingClientState`, `StreamSignalState`, `PlayoutState`) so Mermaid `stateDiagram-v2` diagrams stay mechanically synchronized with code:
```blood
@derive(Copy, Eq, Hash, verify.Statechart)
pub enum LeaseState {
    @verify.Statechart(initial: true, to: "Owned", via: "acquire")
    Free,
    @verify.Statechart(to: "Free, HandingOver, Resetting", via: "release / takeover / fault")
    Owned { owner: ConnId },
    @verify.Statechart(to: "Owned, Free", via: "handover_done / handover_timeout")
    HandingOver { from: ConnId, to: ConnId },
    @verify.Statechart(to: "Free", via: "reset_done")
    Resetting,
}
```

#### B. Exact Model + Liveness + Conformance + Refinement Pipeline
```blood
test "cluster exact safety, liveness, and concrete refinement" {
    let sp = verify.spec<ClusterModel, ClusterState, ClusterAct>(ClusterModel.two_phones())
    let space = sp.explore(.{ name: "omamic_cluster_exact", deadlock: true })
    sp.liveness(space, .{ name: "omamic_cluster_liveness" })

    let sut = ConcreteClusterSut.new()
    sp.refine(space, mut sut, .{ name: "omamic_cluster_refine", max_stutter: 1 }) { impl_s: ConcreteSnap =>
        impl_s.project_abstract()
    }
}
```

#### C. Fail-First Planted-Bug Mutation Gates (`verify.breaks`)
Port and expand `omamic`'s PR #8 planted-bug suite into first-class `verify.breaks` gates (skipping epoch monotonicity check, allowing muted owner to start desktop mic, dropping trust eviction tie-breaker, forgetting to clear pairing slot on timeout, weakening `Acquire`/`Release` to `Relaxed` in `omamic_spsc`):
```blood
test "planted bugs must all be caught" {
    let m1 = verify.spec<ClusterModel, ClusterState, ClusterAct>(ClusterModel.with_mutant(.AllowMutedMic))
        .try_explore(.{ name: "mutant_muted_mic", deadlock: true }).verdict
    let m2 = verify.spec<ClusterModel, ClusterState, ClusterAct>(ClusterModel.with_mutant(.SkipPairingTimeout))
        .try_liveness(space_m2, .{ name: "mutant_pairing_liveness" })

    verify.assert_all_break([
        verify.breaks("muted_owner_streams_mic", m1, op: .Some("muted_mic_invariant"), kind: .Some(.Invariant)),
        verify.breaks("pairing_never_terminates", m2, op: .Some("pairing_terminates"), kind: .Some(.Liveness)),
    ])
}
```

#### D. Zero-Allocation Budget Gate (Correct Wrapper Placement!)
> **Verified Blood Trap (`skills/blood/references/traps.md:92-98`):** NEVER put `@budget(max_heap_allocs: 0)` directly on a hot leaf function — it blocks automatic inlining and adds TLS budget-frame overhead. Always place `@budget` on a **private test wrapper** that warms up outside the budget and then invokes the hot loop!

```blood
@budget(max_heap_allocs: 0, max_buffer_copies: 0)
priv fn run_receiver_hot_loop(mut rx: Receiver, mut out: [f32; 240], pkt: [u8]) -> () {
    rx.push(pkt, 10_000u64)
    rx.render(mut out, 10_002_500u64)
}

test "receiver push and render perform zero heap allocations" {
    let mut rx = Receiver.new(Stream.Playback, Epoch.check(1u32).unwrap())
    let mut out: [f32; 240] = [0.0f32; 240]
    run_receiver_hot_loop(mut rx, mut out, fixture_packet())
}
```

#### E. Verdict Caching & CLI Discipline
- Keep all Ring 0 tests `needs {}` and fiber-free (and **never call `str.clear()`** inside them, which taints `Pure` → `HostEffectful`!) so unchanged definition cones cache at `0.02s`.
- Run `blood test --engine vm --seeds 0:64` + `--fuzz 30s` in nightly CI, `--engine native --guard` for bounds/ownership/alloc checks, and `--replay bt1_...` for pinned regressions (`regress: ["bt1_..."]`).

---

## 5. Exact Verbatim `omamic` Contracts (Zero-Drift Reference)

Every constant, schema, formula, and error rule below was extracted verbatim from `omamic` and **MUST be preserved 100% identically** for wire/storage/CLI compatibility.

### 5.1 Wire Protocol v3 (`crates/state/src/wire.rs` & `crates/core/src/protocol.rs`)
- **Constants:** `VERSION = 3u8`, `ALPN = "omamic/3"`, `DEFAULT_PORT = 47165u16`, `MAX_CONTROL = 65536`, `HEADER = 20`, `MAX_DATAGRAM = 1100`, `FRAME = 480`, `APPROVAL_WINDOW_MS = 60_000`.
- **Control Stream Framing (QUIC Bidi Stream #1 only; max 1 bidi, 0 uni):**
  - Wire format: `u32` big-endian payload length + UTF-8 JSON bytes (`<= 65536` bytes; exact length match; trailing bytes rejected; first-record deadline `5s`, write timeout `5s`, rate limit `32 records / 1s` anchored at record start; poison stream on any error).
  - Envelope: `{"version":3,"record":...}` with `@std.Json(deny_unknown_fields: true)`. Wrong `version` rejected.
  - **`ClientRecord`** (`@std.Json(deny_unknown_fields: true)`): `{ "id": <ReqId != 0>, "message": <ClientMessage> }`.
  - **`ServerRecord`** (externally tagged, `@std.Json(deny_unknown_fields: true)`): `{"Reply":{"id":<ReqId>,"message":<ServerReply>}}` or `{"Push":{"message":<ServerPush>}}`.
  - **`ClientMessage` / `ServerReply` / `ServerPush`** (adjacently tagged `@std.Json(tag: "type", content: "payload", deny_unknown_fields: true)`):
    - **Client (13 variants):** `GetState {}`, `GetOwnership {}`, `Capabilities {}`, `Acquire { expected_generation }`, `Release {}`, `Start { stream, epoch }`, `Stop { stream }`, `ApplyRoute { expected_revision, route }`, `ApplyVoice { expected_revision, voice }`, `Unpair {}`, `PairRequest { id, name, commitment, token }`, `PairReveal { nonce }`, `PairConfirm { id, accepted }`. Empty-struct variants MUST serialize/deserialize `payload: {}` strictly!
    - **ServerReply (7 variants):** `PairNonce { nonce }`, `PairAwaitingConfirm { id }`, `PairFinal { id, outcome }`, `Capabilities { desktop }`, `Status { revision, running }`, `Ownership(Ownership)` (tuple payload directly!), `Error { code }`.
    - **ServerPush (5 variants):** `DesktopRoutes(DesktopRoutes)` (tuple payload directly!), `Ownership(Ownership)`, `Status { revision, running }`, `Error { code }`, `PairFinal { id, outcome }`.
  - **Enum exact wire spellings:**
    - `Stream`: `"mic" | "playback"`
    - `Code`: `"Busy" | "Unauthorized" | "Unsupported" | "Invalid" | "RevisionConflict" | "RouteConflict"` (PascalCase!)
    - `CloseCode` (QUIC application close integer): `Ended=0, Failed=1, Moved=0x20, Forgotten=0x21, Storage=0x22`
    - `OwnershipState`: `"free" | "owned_by_self" | {"owned_by_other":{"owner":"..."}}`
    - `PairFinalOutcome`: `"committed" | "declined" | "busy" | "full" | "expired" | "cancelled"`
    - `VoiceRuntime`: `"off" | "active" | "bypassed" | "recovering"`
    - `Suppression` (state wire enum!): **ONLY** `"none" | "rnnoise" | "deep_filternet"` — **`"dpdf_net"` MUST be rejected on wire!**
    - `SuppressionLevel`: `"light" | "balanced" | "max" | {"custom_db": N}` (`3..=100`; attenuation dB: `9.0 / 18.0 / 100.0 / N`)
    - `Route`: `{"Mirror":{"name": <EndpointText | null>}}`
  - **Domain bounds (`types.rs`):** `MAX_DISPLAY_NAME=64`, `MAX_ENDPOINT_TEXT=256`, `MAX_ENDPOINTS=32`, `MAX_PLATFORM_TEXT=32`, `MAX_SUPPRESSION_ALGORITHMS=8`, `MAX_CERT_DER=4096` (`1..=4096`), `MAX_PAIR_TOKEN=64`; text must be non-empty, `chars <= max`, **no Unicode control chars**; `GainDb` `-12..=12`; `CustomSuppressionDb` `3..=100`; `DeviceId` `[u8; 16]` JSON int array; `Fingerprint` `[u8; 32]` JSON int array (hex parser requires exact 64 lowercase hex).
- **Media Datagram Framing (QUIC Unreliable Datagrams RFC 9221):**
  - 20-byte big-endian header: `[version: u8 = 3][flags: u8 (bit 0 = FLAG_REDUNDANT)][stream: u16 BE (Mic=1, Playback=2)][epoch: u32 BE != 0][sequence: u32 BE][timestamp: u64 BE]`.
  - Payload: Opus 10ms frame (480 samples @ 48 kHz; Mic 1ch 40k..80k bps, Playback 2ch 96k..192k bps). When `FLAG_REDUNDANT` is set: `[primary_opus][prev_opus_tail][tail_len: u16 BE]`.
- **TLS 1.3 mTLS & SAS (`transport.rs`, `sas.rs`, `pairing_uri.rs`):**
  - TLS 1.3 only, ALPN `"omamic/3"`, 0-RTT disabled, single leaf cert `1..=4096` bytes, empty intermediate chain.
  - Clock-skew tolerance: on `Expired`/`NotYetValid` ONLY, clamp verification time to `[not_before, not_after]` and re-verify signature/SAN.
  - `PinnedDesktopVerifier`: exact byte equality with saved `CertDer`, empty chain, no SAN/time check.
  - SAS commitment: `SHA256("omamic pairing commitment" || nonce)`.
  - SAS 6-digit code: length-prefixed certs + nonces → **65,536 rounds of SHA-256** → 6 decimal digits formatted `"ddd ddd"`; constant-time comparison.
  - Pairing URI: `https://omamic.m4marvin.com/pair#...`, max 1024 chars, port `>= 1024`, 16-byte lowercase hex token, strict canonical parser rejecting non-canonical encodings.

### 5.2 State Machine Timeouts, Limits & Backoff Formulas
- **Desktop (`crates/state/src/desktop.rs:18-35`):**
  `MAX_CONNECTIONS=16`, `PAIRING_GLOBAL_LIMIT=5 / 30_000ms`, `PAIRING_SOURCE_LIMIT=3 / 60_000ms`, `MAX_RATE_SOURCES=256`, `REVEAL_WINDOW_MS=10_000`, `HANDOVER_TIMEOUT_MS=3_000`, `PERSIST_TIMEOUT_MS=5_000`, `WORKER_START_TIMEOUT_MS=15_000`, `STREAM_START_TIMEOUT_MS=5_000`, `SETTINGS_OP_TIMEOUT_MS=10_000`, `QR_TTL_MS=300_000`.
- **Phone (`crates/state/src/phone.rs:14-29`):**
  `RPC_TIMEOUT_MS=5_000`, `PAIR_NONCE_TIMEOUT_MS=10_000`, `AUDIO_OPEN_TIMEOUT_MS=2_000`, `CONNECT_DEADLINE_MS=5_000`, `RECONNECT_CAP_MS=15_000`, `START_RETRY_CAP_MS=2_000`, `DISCOVERY_REDIAL_COOLDOWN_MS=2_000`.
  - Exact backoff formulas:
    - `reconnect_delay(attempt, jitter_sample) = min(500 << min(attempt, 5), 15_000) + (jitter_sample % 250)`
    - `start_retry_delay(attempt) = min(250 << min(attempt, 3), 2_000)`
- **QUIC Transport Limits (`transport.rs:144-160`):**
  `max_bidi=1`, `max_uni=0`, `dgram_recv=32*1100`, `dgram_send=2*1100`, `stream_recv_win=65540`, `conn_recv_win=131072`, `conn_send_win=131072`, `idle_timeout=10s`, `keepalive=3s`.

### 5.3 Persisted Files, Caps & IPC Schema v1
- **Files (in `$XDG_STATE_HOME/omamic` or `%LOCALAPPDATA%\omamic`, dir `0700`, files `0600`, atomic write + `sync_parent`):**
  - `identity.json`: plain `<= 32 KiB`, protected (DPAPI on Win) `<= 64 KiB`; fields `{certificate, private_key, bind}` (`deny_unknown_fields`).
  - `settings.json`: `<= 16 KiB`; on corrupt/invalid → quarantine to `settings.json.corrupt.<unix_nanos>` and fall back to defaults.
  - `trust.json`: `<= 64 KiB`; **fail closed** on corrupt/invalid! Schema `{"phones":[{"certificate":[..],"name":"..","last_seen":N}]}` max 16 phones, unique cert & fingerprint, `TOUCH_INTERVAL_SECS = 86400`, deterministic eviction victim `min by (last_seen, fingerprint)`.
  - `PhoneRegistry`: max 16 saved desktops, private key `1..=4096` bytes, reachable endpoint filter, `selected` must exist in `saved`.
  - `agent.lock`: advisory lock (`flock` / Win32 mutex `"Local\\omamic_desktop_singleton"` + dir hash), body `"pid={pid}\nexe={exe}\n"` written *after* lock acquisition (never `.truncate(true)` before lock!).
  - `packaging/models.json`: DeepFilterNet3 SHA-256 `c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616`.
- **Desktop Control IPC v1 (`devices.rs`):**
  - Transport: Unix stream `$XDG_RUNTIME_DIR/omamic/omamic.sock` (`0600` + `SO_PEERCRED` UID check) / Windows `\\.\pipe\omamic-<SID>` (owner SID check).
  - Framing: single newline-delimited JSON line (`<= 4096` bytes, 5s read & handler timeout); `Watch` streams NDJSON `DaemonStatus` lines.
  - `DaemonStatus` (`v=1`): `{v, running, state, mic_live, mic_muted, pc_listening, rtt_ms, drops, overruns, underruns, peer, endpoint, audio_state, skew_ppm, version}` with state precedence: `"duplex" > "mic_muted" > "mic_live" > "pc_listening" > "idle"` (or `"offline"`).
  - Requests (externally tagged): `"Devices"`, `{"Forget":"<query>"}`, `"ForgetAll"`, `"Status"`, `"Watch"`, `"PairStart"`, `"PairStop"`, `"Stop"`, `"Reload"`, `"DaemonInfo"`.

### 5.4 Real-Time Audio & Voice DSP Mathematical Spec (48 kHz)
- **Receiver (`receiver.rs`):** `CHUNK=120` (2.5ms), `SLOTS=32`, initial delay `12ms`, margin `3ms`, rescue headroom `10ms`, eval window `2s`, max stretch `0.5%`, skip surplus `40ms`, stall `250ms`, fade after `30ms` (length `40ms`), max delay `120ms`, burst growth `15ms`, shrink `10ms`, headroom cap `100ms`; sinc ASRC 128-tap Blackman-Harris2 (`256×` oversample, ratio clamped `0.991..=1.01`); sender clock anchor clamped `0.998..=1.002`; soft tanh limiter (`KNEE=0.95`, `CEILING=1.0`, `PRE_ASRC_CLAMP=4.0`).
- **Capture Clock Skew (`clock_skew.rs` + `media_pump.rs`):** EMA `tau=0.200s`, PI `kp=1e-5`, `ki=1.2e-6`, max `±1500ppm`, slew `20ppm/s`, conditional anti-windup, cubic Hermite 4-frame `FractionalResampler`, 240-frame (`5ms`) raised-cosine `SoftCrossfade`; capture pump target `320` frames, deadband `256`, stall `120ms`, ppm publish `250ms`.
- **Voice Chain (`audio/voice/worker.rs` + `suppression.rs`):**
  - Input guard: non-finite or `|x| > 16.0` → reject `"Invalid microphone PCM"`; final clamp `[-1.0, 1.0]`.
  - **HPF:** 80 Hz biquad (`Q = 1/sqrt(2)`).
  - **3-Band EQ:** Low shelf 200 Hz, peak 1200 Hz, high shelf 5000 Hz (`Q = 1/sqrt(2)`), 2400-sample coefficient settling, `TOGGLE_MIX_STEP = 1/240`.
  - **Expander (VAD gate):** open at `vad >= 0.55` (`hold = 12` frames), decrement when `vad <= 0.30`, floor `0.1259`, attack `1/240`, release `0.1259^(1/9600)`.
  - **AGC:** target `-16.0 dBFS`, clamp `[0.0, 18.0]` dB, slew `[-0.12, +0.03]` dB/frame while voiced (`rms > 0.001`), release after `200ms` (`LEVEL_RELEASE_FRAMES = 20`) at `±0.06` dB/frame, bypass ramp `±0.3` dB/frame.
  - **Compressor + Limiter:** threshold `-10 dB`, ratio `2.5:1`, knee `6.0 dB`, window `1/480`, attack `1/720`, release `1/7200`; peak limiter ceiling `0.891`, release `0.0002`.
  - **DeepFilterNet3:** `atten_lim` `{9, 18, 100, N}` dB, thresholds `(-15.0, 35.0, 35.0)`, `hop_size == 480`, `delay = 3 * FRAME`, background thread over `VOICE_RING = 8`, `FRAME_DEADLINE = 20ms`, `RETRY_BASE = 2s`.
  - **DPDFNet Kaiser Resampler:** 96-tap downsample `sinc(0.30*(k-47.5)) * kaiser((k-47.5)/47.5, 9.0)` + 3-phase 17-tap upsample `sinc(0.92*(t+p/3-8.0)) * kaiser((t+p/3-8.0)/8.0, 9.0)` (`bessel_i0` `k=1..23`).
- **CLI & Doctor (`cli.rs`, `doctor/`):**
  - Exact subcommands: `[daemon|tray]` (`--mirror NAME|default`, `--trusted|--untrusted`, `--bind IPv4`, `--default-priority INT`, `--first-run`), `status [--json] [--watch]`, `pair [--timeout SECS=120]`, `stop`, `reload`, `devices`, `forget NAME|ID | --all`, `doctor [--json] [--soak] [--fix] [--pause]`, `internal {audio-snapshot, audio-restore, setup-vbcable}`, `--help`, `--version`.
  - Doctor soak: `2000ms` RT stream, stall threshold `150ms`, 2ch; exit code non-zero iff `fail_count > 0`; honor `NO_COLOR`.

---

## 6. Rust-to-Blood Pitfall Guardrails (18 Verified Traps)

Every developer and worker touching Blood code **MUST** obey this checklist (sourced verbatim from `anomalyco/blood`'s `docs/guide/traps.md` & `skills/blood/references/traps.md`):

| # | Rust Habit (WRONG in Blood) | Correct Blood Idiom | Why It Matters |
| :---: | :--- | :--- | :--- |
| 1 | `@derive(std.Json)` expecting unknown fields rejected | Add header **`@std.Json(deny_unknown_fields: true)`** (never with `flatten`) | Blood `std.Json` **skips unknown fields by default** — omitting this breaks `omamic/3` wire security! |
| 2 | `let mut x = 0;` | `let x: u64 = 0` | `let` is mutable by default (`let mut` is `old_syntax`); bare integer literals often need explicit type/suffix (`0u64`). |
| 3 | `Some(v)`, `None`, `Foo::Bar`, `use a::b;` | `.Some(v)`, `.None`, `Foo.Bar`, `namespace a.b` | No `import`/`::`; bare `Some(v)` fails `unbound_name`. |
| 4 | `x as u64`, `s1 + s2`, `/* block comment */` | `x.to_u64()`, `s1.push(s2)`, `//` or `///` | No `as` casts, no `str` `+`, no `/* */` comments. |
| 5 | `v.get(i)` or `map.get(k)` expecting a zero-copy borrow | `v.get_view(i)` / `v[i]` / `map.get_view(k)` / `val.at_view(i)` | **`Vec.get`, `Map.get`, and `json.Value.get` CLONE!** Silent perf/alloc killer on hot paths. |
| 6 | `let tail = s[a..b]` | `let tail: view str = s[a..b]` | Unannotated string slices may allocate when `> 23` bytes (SSO limit). |
| 7 | `move v[i]` or `v.remove(0)` FIFO | `std.Vec.take(mut v, i)` / `std.mem.replace(mut v[i], move x)` / `v.reverse(); v.pop()` | `move v[i]` is forbidden; `Vec.pop` fails `std.NotFound` (not `Option`). |
| 8 | `v.iter()` / `m.iter()` / `v.first()` / `v.last()` | `for x in v`, `for_each`, `get_view(0)` | `.iter()`, `.first()`, `.last()`, `for x in map` do not exist. |
| 9 | Storing capturing closure in a struct/field or inline inside `fork { ... }` | Pass closures inline at call sites; factor `fork` closures into named `fn`s | Closures are second-class (`second_class_closure` / `unsupported:closure`). Parenthesize trailing-brace closures in `if`/`while`/`for` headers! |
| 10 | `std.Map` for untrusted peer/network/rate-limit keys | **`std.SecureMap<K, V>`** (e.g., `MAX_RATE_SOURCES=256` pairing rate limiter!) | `std.Map`/`Set`/`OrderedMap` are **unseeded** and vulnerable to HashDoS! |
| 11 | `str.clear()` inside pure tests | Fresh `let s: str = ""` (SSO) or `std.bytes.Bytes` (`clear` sets `len=0`) | `str.clear()` taints `Pure` tests to uncacheable `HostEffectful`! |
| 12 | Putting `@budget(max_heap_allocs: 0)` on a hot leaf DSP fn | Put `@budget(...)` on a **`priv fn` test wrapper** | Putting `@budget` on hot leaves disables inlining and adds TLS overhead. |
| 13 | Calling `std.sys.Net.send` assuming full/counted partial write | Use **`send_from(fd, tx, from) -> u64`** | `Net.send` may partially send then `WouldBlock` without returning byte count. |
| 14 | Expecting `defer` to run on runtime trap / expecting tail-call elimination | Handle errors via `fails`/`?` (not traps); use stateful `loop (a = ..., b = ...) { continue(...) }` | Runtime traps skip `defer`; no guaranteed TCO. |
| 15 | Calling allocating `@export` or `blood_thread_leave()` inside PipeWire/Oboe RT callback | Call `blood_thread_enter()` once on stream thread init; keep RT callback zero-alloc or C atomic trampoline | First allocating `@export` adopts TLS arena + `pthread_key_create`; `blood_thread_leave()` flushes/frees allocator caches (not hard-RT safe). |
| 16 | `match` moving non-`Copy` payload or `for x in vec` inside `defer` | `match move x { ... }`; copy fields before moving struct; index loop in `defer` | Prevents `view_escapes` and `aliased_loop_source`. |
| 17 | Bare `fn helper()` in test files or `region`/`recur` identifiers | Mark test helpers `priv fn` (prefix `assert_`/`check_`/`verify_` for `assertless_test`); escape `r#region`/`r#recur` | Bare `fn` is public (`unwired_export`); `region`/`recur` remain reserved keywords. |
| 18 | Calling `sp.liveness` on `sp.fold()` | Run `liveness`, `conform`, `refine`, `linearizable` ONLY on **`Exact<M, S>`** | Folded spaces can never return `.Proved` for liveness! |

---

## 7. Complete 1:1 Rust → Blood File & Module Migration Map

| Current Rust File(s) | Target Blood Package & Module | Ring / Caps | Strategy & Key Verification Gate |
| :--- | :--- | :--- | :--- |
| `crates/state/src/types.rs` | `packages/omamic_state/types.blood` | Ring 0 (`caps: []`) | Refinement types (`ReqId`, `Epoch`, `GainDb`, `CustomSuppressionDb`, `Port`) + `@std.Json(deny_unknown_fields: true)` |
| `crates/state/src/wire.rs` | `packages/omamic_state/wire.blood` | Ring 0 (`caps: []`) | Exact v3 JSON envelopes & 4B BE framing + differential `verify.compare` vs Rust wire test vectors |
| `crates/state/src/{session,trust,registry,sas,pairing_uri}.rs` | `packages/omamic_state/{session,trust,registry,sas,pairing_uri}.blood` | Ring 0 (`caps: []`) | Pure Blood; `SecureMap` for rate tables; `linearizable` proof on `StreamSession` |
| `crates/state/src/{desktop,phone}.rs` | `packages/omamic_state/{desktop,phone}.blood` | Ring 0 (`caps: []`) | Pure reducers + `@derive(verify.Statechart)` on all 9 state enums |
| `crates/state/tests/model_sim.rs` | `packages/omamic_verify/{cluster_model,liveness,refine,mutants}_tests.blood` | Ring 0 (`caps: []`) | Folded 3-phone BFS + Exact 2-phone Liveness/Refine + `ReachTracker`/`SwarmMask` + `verify.breaks` mutants |
| `crates/core/src/pcm.rs` | `packages/omamic_spsc/ring.blood` | Ring 0 (`caps: []`) | `CachePadded<Atomic<u64>>` SPSC + linear producer/consumer + `explore_dpor` & `WeakMem` proof |
| `crates/core/src/{protocol,media/limiter,media/clock_skew,media/receiver}.rs` | `packages/omamic_dsp/{protocol,limiter,clock_skew,sinc_asrc,receiver}.blood` | Ring 0 (`caps: []`) | Pure SIMD Blood (`f32x4`/`f32x8`), replaces `rubato`, `@budget(max_heap_allocs: 0, max_buffer_copies: 0)` |
| `crates/core/src/media/codec.rs` | `packages/omamic_dsp/codec.blood` + `packages/ffi_opus/` | Ring 0 + Ring 2 | Pure adaptive bitrate + redundancy tail framing; thin `libopus` (DRED+PLC) FFI |
| `crates/core/src/{transport,wake}.rs` | `packages/omamic_engine/transport.blood` + `packages/ffi_quic/` + `packages/ffi_sys_linux/` | Ring 1 + Ring 2 | `service QuicTransport` + `libngtcp2`/OpenSSL mTLS shim + `QuicTransport.Sim` (`NetEnv`) + linear `WakeFd` |
| `crates/desktop/src/{coordinator,server,media_pump,audio/supervisor}.rs` | `packages/omamic_engine/{coordinator,server,media_pump,supervisor}.blood` | Ring 1 (zero unsafe) | Native `service`/`layer`, `scope`/`race`/`with_timeout`, linear `AgentClaim` & hardware handles |
| `crates/desktop/src/{discovery,network_ranker}.rs` | `packages/omamic_mdns/` + `packages/omamic_engine/network_ranker.blood` | Ring 1 (`[.Net, .Clock]`) | Pure-Blood IPv4 mDNS (`join_multicast_v4`) + interface ranking (`getifaddrs`/`GetAdaptersAddresses` in `ffi_sys_*`) |
| `crates/desktop/src/{identity,persistence,devices,cli,doctor/*}.rs` | `packages/omamic_engine/{identity,persistence,ipc,doctor}.blood` + `apps/omamic/` | Ring 1 (`pkg/tui`) | `@derive(cli.Command)`, Unix stream `0600` + Windows named pipe IPC v1, `pkg/tui` live `status`/`doctor` |
| `crates/desktop/src/audio/voice/{worker,suppression}.rs` | `packages/omamic_dsp/voice_pipeline.blood` + `packages/ffi_{onnx,rnnoise}/` | Ring 0 + Ring 2 | Zero-alloc SIMD HPF/EQ/AGC/Expander/Limiter + Kaiser resampler; `libonnxruntime` background thread |
| `crates/desktop/src/audio/{pipewire,pulse,wasapi}/*` | `packages/ffi_{pipewire,pulse,wasapi}/` | Ring 2 (`allow_ffi`) | Minimal C/Blood shims; zero `'static` `transmute`; RT callbacks push straight to `omamic_spsc` |
| `crates/desktop/src/windows/{pairing_window,tray,audio_policy}.rs` | `packages/omamic_ui/` (`pkg/ui`) + `packages/ffi_sys_win/` | Ring 1 + Ring 2 | Safe declarative `pkg/ui` GPU window replaces 83 `unsafe` GDI ops; tiny Win32 tray/COM shim |
| `crates/phone/src/*` + `android/oboe_adapter.cpp` | `packages/omamic_phone/` (`cdylib` + `pkg/jni` + `std.hot`) | Ring 1 + Ring 2 | Inverts CMake to link `libomamic_phone_core.so` (16 KB page-aligned) + JNI adapter keeping Kotlin API 100% intact |

---

## 8. Hard-Edge Engineering Specifications (RT Audio, Android JNI, `ffi_quic`)

### 8.1 Foreign C RT Audio Thread Contract (PipeWire & Oboe)
1. **Never allocate, lock, or call `blood_thread_leave()` inside an RT audio callback.**
2. **Preferred zero-overhead pattern:** The `ffi_pipewire` / `ffi_oboe` C trampoline owns direct pointers to the `omamic_spsc` fixed `f32` ring buffer + `AtomicU64` head/tail + `AtomicBool` gap flag + `eventfd` fd — performing pure C11 `atomic_load_explicit(..., memory_order_acquire)` / `atomic_store_explicit(..., memory_order_release)` + `memcpy` + `write(eventfd)` with **zero** Blood runtime entry overhead on the RT callback thread.
3. **When calling Blood DSP directly on an audio thread (e.g., `omamic_render` in Oboe):** Call `blood_thread_enter()` **once** on stream thread open (`onOpen`), invoke a `@budget(max_heap_allocs: 0)`-verified `@export` entry (checking `blood_last_trap_code() == 0`), and call `blood_thread_leave()` **once** on stream close — never per audio buffer!

### 8.2 Android `PhoneEngine` Opaque Handle & `pkg/jni` Bridge
- Use Blood's built-in **`std.hot.box_new_shared<PhoneEngine>()`** (cross-thread `Portable + Storable`, atomic `IDLE -> BUSY -> TAKEN`, trap-safe `HotLeaseUnwindNode` automatic unwind!) to hold the opaque `PhoneEngine` handle across Kotlin/JNI calls — **zero raw `Box::into_raw`/`from_raw` bugs**.
- Leverage Blood's first-party **`pkg/jni`** (or a ~300-LOC C JNI adapter over `--emit-header omamic_phone.h`) to expose the exact `audio.omamic.native` Kotlin surface (`13` free functions + `PhoneEngine` 21 methods + `RegistryStorage.save` callback) so **0 lines of the 20,445 LOC Android Compose UI change**.
- Preserve Android Play Store 16 KB page alignment (`-Wl,-z,max-page-size=16384,-z,common-page-size=16384`).

### 8.3 `ffi_quic` C11 Shim Contract (`packages/ffi_quic/csrc/quic_shim.c`)
- Single small, auditable C11 file (~450 LOC) on `libngtcp2` + `libngtcp2_crypto_ossl` + OpenSSL 3.x:
  - Exports strictly `omamic_quic_*` symbols (`server_new`, `client_connect`, `accept`, `ctrl_read`, `ctrl_write`, `dgram_send`, `dgram_recv`, `close_app`, `rtt_ms`, `peer_cert_der`, `gen_self_signed_p256`).
  - Implements exact `omamic/3` mTLS verifier modes: `VERIFY_PHONE_LEAF` (server), `VERIFY_DESKTOP_PINNED` (exact DER memcmp), `VERIFY_DESKTOP_PROVISIONAL` (self-signed leaf `<= 4096`, clock-skew clamped on `X509_V_ERR_CERT_NOT_YET_VALID` / `X509_V_ERR_CERT_HAS_EXPIRED` only).
  - Sets DSCP EF (`46 << 2 = 0xB8`) via `IP_TOS` / `IPV6_TCLASS` on Linux/Android.
  - Designed for clean swap to pure-Blood `pkg/quic` once upstream adds mTLS + custom verifier + Windows.

---

## 9. Phased Strangler-Fig Rollout & Objective Exit Gates

```mermaid
flowchart LR
    P0["Phase 0\nToolchain, CI &\nRust Oracle Fixtures"] --> P1["Phase 1\nomamic_state +\npkg/verify Proofs"]
    P1 --> P2["Phase 2\nomamic_spsc +\nomamic_dsp (SIMD)"]
    P2 --> P3["Phase 3\nffi_quic + mDNS +\nCross-Lang Interop"]
    P3 --> P4["Phase 4\nLinux Desktop Daemon\n(PW/Pulse/ONNX/TUI)"]
    P4 --> P5["Phase 5\nWindows Desktop +\npkg/ui Native GUI"]
    P5 --> P6["Phase 6\nAndroid Phone Engine\n(cdylib + pkg/jni)"]
    P6 --> P7["Phase 7\n24h Soak, Benchmarks\n& Rust Retirement"]
```

| Phase | Scope | Mandatory Exit Gate (Must Be 100% Green Before Next Phase) |
| :--- | :--- | :--- |
| **Phase 0** (~1 wk) | Install & pin Blood toolchain (`workspace.blood`, `flake.nix`, Forgejo CI); export Rust golden test vectors (wire v3 JSON, SAS, pairing URIs, `speech.pcm`, 30-min drift traces). | `blood check && blood test` green in Forgejo CI alongside `cargo test`. |
| **Phase 1** (~2–3 wk) | Port `crates/state` → `omamic_state` (`caps: []`); build `omamic_verify` (Folded 3-phone BFS, Exact 2-phone Liveness + Refine, `StreamSession` Linearizable, `ReachTracker`/`SwarmMask`, `verify.breaks` planted-bug mutants, `verify.compare` vs Rust). | 0 safety/liveness/refinement violations (`.Proved`), 100% planted bugs caught by `verify.breaks`, 10,000+ `verify.compare` differential trials match Rust bit-for-bit, pure tests cached. |
| **Phase 2** (~2–3 wk) | Build `omamic_spsc` + `omamic_dsp` (protocol, limiter, clock_skew, SIMD sinc ASRC, receiver, voice DSP chain) + `ffi_opus`. | `explore_dpor` + `WeakMem` + `linearizable` proved on `omamic_spsc`; all `@budget(max_heap_allocs: 0, max_buffer_copies: 0)` wrappers pass; all 23 `receiver` + 30-min ±80ppm + `speech.pcm` quality/RTF gates match/beat Rust. |
| **Phase 3** (~2 wk) | Build `ffi_quic` + `QuicTransport.Sim` (`NetEnv`) + pure-Blood `omamic_mdns` + `network_ranker`. | All 15 `secure_peers` tests pass; **bidirectional live wire interop**: Blood Desktop ↔ Rust Phone AND Rust Desktop ↔ Blood Client pass pairing, SAS, pinned reconnect, and duplex PCM. |
| **Phase 4** (~3–4 wk) | Build `omamic_engine`, `ffi_{pipewire,pulse,onnx,rnnoise,sys_linux}`, D-Bus client, `apps/omamic` (`@derive(cli.Command)` + `pkg/tui` dashboard). | All 12 `tests/routes.rs` PipeWire/Pulse sandbox tests + 3 `tests/devices.rs` tests pass; `omamic doctor --soak` (2s `RT_PROCESS`) = 0 stalls >150ms; live Android phone duplex test green. |
| **Phase 5** (~3–4 wk) | Smoke-test Blood `windows-x64` early; build `ffi_{wasapi,sys_win}` + `packages/omamic_ui` (`pkg/ui` native GPU window for Windows + Linux + macOS); add real mock-WASAPI unit tests. | Windows `omamic.exe` + WiX MSI / WinGet + `doctor --soak` + live VB-CABLE duplex test green; `pkg/ui` renders QR/meter/readiness with zero GDI `unsafe`. |
| **Phase 6** (~2–3 wk) | **Gated on Android `x86_64` / API 28 strategy:** Port `crates/phone` → `omamic_phone` (`cdylib` + `std.hot` + `pkg/jni` + direct `oboe_adapter` link, 16 KB alignment); update Gradle & `flake.nix`. | All Kotlin unit/host tests pass against host Blood `libomamic_phone_core.so`; physical Android device passes Blood Phone ↔ Blood Desktop duplex audio with <= Rust latency/xruns/CPU. |
| **Phase 7** (~1–2 wk) | Comparative benchmark suite (Blood vs Rust `v0.9.0`), 24h soak under `BLOOD_RT_SCRUB=1` + `BLOOD_RT_GUARD=1`, manual audit of every Ring 2 `ffi_*` file, Blood ownership-checker maturity sign-off. | Blood matches/beats Rust on latency, RSS, CPU, binary size, and build time; zero leaks/traps in 24h soak; archive `crates/` and tag `v1.0.0`. |

---

## 10. Open Questions & Architectural Decisions Sign-Off Checklist

### Primary Architectural Decisions (Blocking Phase 0 / Phase 6 Scope)

- [ ] **Q1 — QUIC + mTLS Transport (`ffi_quic`):**
  Blood's `pkg/quic` currently has no mTLS, no custom cert verifier/pinning, and no Windows support; `pkg/tls` is unaudited and lacks mTLS.
  - **Recommended:** Wrap `libngtcp2` + OpenSSL 3.x in a thin ~450-LOC C11 shim (`packages/ffi_quic`) behind Blood's `service QuicTransport`, paired with a pure-Blood `QuicTransport.Sim` (`std.sim.NetEnv`) test layer. Clean 1-line layer swap when upstream `pkg/quic` matures.
  - **Alternative:** Wait for upstream `anomalyco/blood` to add mTLS + Windows to `pkg/quic`.

- [ ] **Q2 — Android Target Gaps (`x86_64-linux-android` & `minSdk 28`):**
  Blood `v0.0.19` builds `android-arm64` (`cdylib`, NDK API 28+) and has no `x86_64-linux-android` target (`omamic` currently ships `arm64-v8a` + `x86_64`, `minSdk 23` / Play `24`).
  - **Option A (Recommended):** Ship Desktop Linux/Windows in Blood first (Phases 0–5); for Phase 6, ship `arm64-v8a` (API 28+) in Blood while keeping Rust `crates/phone` as fallback for `x86_64` emulators until Blood adds `android-x64`.
  - **Option B:** Contribute `LlvmTarget.X86_64Android` upstream to `anomalyco/blood` before Phase 6.
  - **Option C:** Raise Play Store `minSdk` to 28 and drop `x86_64` Play ABI (arm64-v8a only).

- [ ] **Q3 — Neural Noise Suppression (`DeepFilterNet3` / `DPDFNet` Runtime):**
  `crates/desktop` currently pulls `tract-onnx` + `deep_filter` (Rust git dep). Blood has no native ONNX runtime.
  - **Recommended:** Bind **`libonnxruntime` C API** via `packages/ffi_onnx` (keeps exact `packaging/models.json` ONNX models, typically faster & lower RAM than `tract-onnx`, runs on background worker thread over verified `omamic_spsc`).
  - **Alternative:** Keep a tiny Rust `cdylib` solely for `deep_filter` until a pure-Blood ONNX runner exists.

- [ ] **Q4 — Desktop GUI Scope (`pkg/ui` & `pkg/tui`):**
  - **Option A (Recommended):** Ship declarative native GPU `packages/omamic_ui` (`pkg/ui`) on **Windows + Linux + macOS** (replacing 1,746 LOC of `unsafe` Win32 GDI AND giving Linux/macOS a native pairing/console window), plus zero-C `pkg/tui` for terminal `status --watch` / `doctor --soak`.
  - **Option B:** Use `pkg/ui` on Windows only and keep Linux strictly headless + `pkg/tui`.

- [ ] **Q5 — Ownership Checker Maturity Gate for Rust Retirement (Phase 7):**
  Blood `v0.0.19` documents that its ownership checker still accepts some unsafe programs.
  - **Recommended:** Keep dual Rust+Blood CI and do not retire `crates/` until Blood closes its documented ownership-checker soundness gaps AND passes our 24h `BLOOD_RT_SCRUB=1` + `BLOOD_RT_GUARD=1` soak suite.

### Secondary Implementation Questions (Decide Before Phases 2–4)

- [ ] **Q6 — Opus DRED Usage:** `Cargo.toml` enables `opusic-c` feature `dred`, but audit confirmed zero direct DRED API calls exist in `crates/core` (loss recovery is prior-frame redundancy tail + Opus deep PLC complexity 5). Should `ffi_opus` compile `libopus` with `--enable-dred` for future use or only standard `libopus` 1.5+ with deep PLC?
- [ ] **Q7 — `DPDFNet` Status:** `DPDFNet` is present in `crates/core/src/protocol.rs` and `audio/voice/suppression.rs` (`dpdfnet_baseline.onnx`), NOT in `packaging/models.json`, and explicitly rejected on the v3 state wire (`wire.rs:572`). Preserve `DPDFNet` strictly as an internal/offline audit algorithm or drop it in the Blood rewrite?
- [ ] **Q8 — RNNoise Strategy:** Bind tiny C `librnnoise` via `packages/ffi_rnnoise`, or port the ~600-LOC GRU forward pass directly to pure zero-alloc `std.simd` Blood?
- [ ] **Q9 — Linux D-Bus (`logind` Sleep + Desktop Notifications):** Implement a minimal pure-Blood D-Bus wire client over `std.sys.Unix` (only 2 calls needed: `org.freedesktop.login1.Manager.PrepareForSleep` + `org.freedesktop.Notifications.Notify`) or link `libsystemd` (`sd-bus`) in `packages/ffi_sys_linux`?
- [ ] **Q10 — Packaging Native C Deps (`libngtcp2`, `libonnxruntime`, `libopus`):** Static-link vs system-link for Arch AUR (`PKGBUILD`), Nix (`flake.nix`), AppImage, and Windows WiX MSI?

---

## 11. Appendix A — Blood Language (`anomalyco/blood` `v0.0.19`) Audit Findings

*Source: `anomalyco/blood` commits `13b43422` & `724f2119` (2026-12-23).*

### A.1 Architecture, Compiler & Benchmarks
- **Definition-addressed incremental store (`store_v2`, K2 radix tree in `.blood/store`):** Definitions keyed by `DefId`/`Lineage`, EBR-versioned lock-free concurrent query DAG, staged phases (`expand`, `contract`, `check`, `access`, `emit`, `bake`, `instance`, `link`, `tests`), and fine-grained verdict caching for pure (`needs {}`, fiber-free) tests.
- **BIR Abstract-Interpretation Prover (`compiler/prove/`):** Pure Blood, deterministic, no external SMT solver, no `--no-prove` flag — statically proves array bounds, overflow (`NoWrap`), non-zero divisors, and shifts before LLVM emission. Default arithmetic stays checked (`@overflow(trap)`) even in `--release` unless opted out with `@overflow(wrap)`.
- **Published Benchmark Receipts (`bench/receipts/*.json`):**
  - **Incremental Build Times:** 1-line edit in Blood's own 3.6M-line codebase: `~0.2s` check (`README.md:19`); 3,323-file full workspace `blood load .`: `1.63s` (`0.04s` no-op); 41-program warm `blood build`: `0.69s` vs incremental `cargo build --release` `52.27s`.
  - **BVR-41 Runtime (Zen 4, 1 core, `-O3 -march=x86-64-v3`, vs Rust `1.100.1`):** Wall-time geomean `0.412×` vs Rust `std` (36/41 wins), `0.855×` vs Rust crates/glibc (24/41), `0.894×` vs Rust crates+`mimalloc` (26/41); peak RSS `45.4 MiB` vs `70.9–111.9 MiB`.
  - **CSV Parsing (251.7 MB, 0 `unsafe`):** `1,376.2 MB/s` (`1.17×` faster than same-algorithm `unsafe` AVX2 Rust, `2.92×` faster than `BurntSushi/csv`).
  - **WebAssembly Size (`--opt z` + `wasm-opt -Oz`):** `25%–27%` smaller gzipped than Rust across 6 workloads.
  - **Pure-Blood Reference Apps (35 apps total):** `bgrep` (`rg`), `bfd` (`fd`), `bdu` (`du`/`dua`), `bjq` (`jq`), `bawk2` (`awk`).

### A.2 Verified Target Support (`docs/targets.md`, `compiler/codegen/target_profile.blood:342-360`)

| Target | Outputs Supported | Verified Status |
| :--- | :--- | :--- |
| `linux-x64` | `exe`, `cdylib`, `staticlib`, `dylib`, `ir` | CI tested, release binary |
| `linux-arm64` | `exe`, `cdylib`, `staticlib`, `dylib`, `ir` | Release CI cross/QEMU |
| `windows-x64` | `exe`, `cdylib`, `dylib`, `ir` (no `staticlib`) | **Experimental**, CI |
| `windows-arm64` | `exe`, `cdylib`, `dylib`, `ir` (no `staticlib`) | **Experimental**, cross-compile ABI checks only |
| `android-arm64` | `exe`, `cdylib`, `dylib`, `ir` (no `staticlib`) | Cross-compile, **NDK API 28+** |
| `x86_64-linux-android` | **None** | Missing from `TARGET_PROFILES` |

### A.3 Verified Standard Library & Package Inventory
- **Exists & Production-Usable for `omamic`:** `std.sync.Atomic<T>` (`Relaxed`/`Acquire`/`Release`/`AcqRel`/`SeqCst`), `std.sync.CachePadded`, `std.sync.Mutex` (linear, zero-heap), `std.sync.Shared` (linear atomic-RC), `std.sync.Channel`/`Sink` (mutex+futex MPMC), `std.simd` (`simd<T, N>`), `std.sys.Net` (IPv4/IPv6 TCP/UDP + `join_multicast_v4`), `std.sys.Unix` (Unix stream sockets, Linux/macOS), `std.cli` (`@derive(cli.Command)` + bash/fish/zsh completions), `std.json` (RFC 8259, `@std.Json(deny_unknown_fields: true)`), `std.hot` (`box_new_shared` cross-thread C-ABI opaque handle table), `std.sim` (`SimHost`, `NetEnv`, `SimClock`), `pkg/verify` (complete formal verification suite), `pkg/jni`, `pkg/ui` (native GPU GUI: Metal/Vulkan-wgpu/D3D12/Android/Wasm), `pkg/tui` (zero-C terminal UI), `pkg/audio` (zero-alloc offline DSP reference).
- **Verified Gaps / Pre-Alpha Caveats:**
  - `pkg/quic`: Linux/macOS only (no Windows), no mTLS, no custom cert verifier/SPKI pinning, single-threaded server.
  - `pkg/tls`: Explicitly pre-alpha & unaudited, TLS 1.3 only, no mTLS, no custom verifier callback, P-256 cert issuance only.
  - No lock-free SPSC in `std/sync`; `pkg/audio` has no live OS audio device backend; no mDNS/Zeroconf package; no IPv6 multicast; no Unix `SOCK_DGRAM`; no D-Bus package; `Map`/`Set`/`OrderedMap` unseeded (use `std.SecureMap` for untrusted keys); capturing closures are second-class (Rule 15 unbuilt); ownership checker is pre-alpha (`.github/SECURITY.md:28`).

---

## 12. Appendix B — `omamic` (`v0.9.0`) Codebase, `unsafe`, Test & Android UniFFI Audit Findings

### B.1 Workspace Breakdown
- **Rust (`69,953 LOC`):** `crates/desktop` (34,277 L + 1,752 L tests), `crates/state` (13,720 L + 5,923 L tests), `crates/phone` (6,171 L), `crates/core` (4,679 L + 714 L tests).
- **Android Kotlin (`20,445 LOC`):** `android/app` (Jetpack Compose UI, `SessionService` foreground service, `IdentityStore` Android Keystore AES-GCM `identity.gcm`, `SessionController`).

### B.2 Complete `unsafe` Audit
- **`crates/state`:** `0` unsafe (`#![forbid(unsafe_code)]`, ambient std types banned via `clippy.toml`).
- **`crates/core` (6 unsafe blocks total):**
  - `wake.rs` (5): `libc::eventfd`, `File::from_raw_fd`, `libc::write`, `libc::read`, `AsyncFd::register`.
  - `transport.rs` (1): `libc::setsockopt` for DSCP EF (46) on Linux/Android.
- **`crates/desktop` (365 `unsafe` tokens across 85 blocks/impls in 14 files):**
  - `windows/pairing_window.rs` (83) — raw Win32 GDI, `wnd_proc`, DPI dynamic load, `Box::from_raw` (**eliminated by `pkg/ui`!**).
  - `windows/tray.rs` (76) — hidden window, `Shell_NotifyIconW`, HKCU Run, `WM_POWERBROADCAST`.
  - `doctor/windows.rs` (51) — COM (`IMMDeviceEnumerator`, `IAudioEndpointVolume`, `INetFwPolicy2`), registry, `VARIANT`.
  - `windows/audio_policy.rs` (43) — hand-written `IPolicyConfig` COM vtable, WinHTTP, `WinVerifyTrust`.
  - `audio/wasapi/mod.rs` (27) & `capture.rs` (14) — Win32 `HANDLE`, cfgmgr32, `IAudioClient`/`CaptureClient`/`RenderClient`.
  - `devices.rs` (20) — Unix `signal`/`getuid`; Windows SID/token + pipe security descriptor.
  - `network_ranker.rs` (14) — `getifaddrs` / `GetAdaptersAddresses`.
  - `update_check.rs` (10), `platform.rs` (9 — `setpriority`, MMCSS, DPAPI, `MoveFileExW`), `approval.rs` (7 — WinRT toast COM), `identity.rs` (4 — `CreateMutexW`), `audio/pulse/mod.rs` (4 — signal + eventfd).
  - `audio/pipewire/*.rs` (3) — `std::mem::transmute` timer/signal sources to `'static` (**eliminated by Blood's lexical ownership!**).
- **`crates/phone`:** `libc::dlsym(RTLD_DEFAULT, ...)` for `omamic_audio_*` Oboe C ABI, `__android_log_write`, `setpriority(-16)`.

### B.3 Real-Time Audio Threading Constraints (Must Be Preserved)
- **PipeWire `RT_PROCESS` callbacks (`pipewire/capture.rs`, `pipewire/mod.rs`):** Zero allocation, zero mutexes; only `dequeue_buffer`, slice math, `rtrb` SPSC push (`CAPACITY = 2048`), `AtomicBool` gap store, and `eventfd` `Wake::signal()`.
- **Oboe `FullDuplexStream` callbacks (`oboe_adapter.cpp` → `phone/src/audio.rs`):** `LowLatency`, `Exclusive` (fallback `Shared`), `Float`, 1ch in / 2ch out @ 48 kHz; `omamic_capture` pushes to `rtrb` rings (drained on 5ms `OboeActor` tick); `omamic_render` runs `Receiver::render` + `GainLimiter` directly on RT render callback.
- **Voice background worker (`omamic-voice`):** DeepFilterNet3 never runs on the audio callback — communicates over `rtrb` (`VOICE_RING = 8`, `FRAME_DEADLINE = 20ms`).

### B.4 Complete Android Kotlin ↔ Native Export Surface (`audio.omamic.native`)
Must be preserved verbatim by the Phase 6 `pkg/jni` + Kotlin facade so zero Compose UI code breaks:
- **13 Free Functions:** `protocolVersion`, `defaultPort`, `mdnsHost`, `parsePairingUri`, `manualEndpoint`, `isCaptureSource`, `changesAudioPath`, `preferEndpoints`, `classifyLink`, `voiceFromSettings`, `voiceToSettings`, `voiceRebase`, `voiceApplyEdit`.
- **`PhoneEngine` Object (21 methods):** `new(storedRegistry, storage)`, `snapshot`, `nextSnapshot(seenVersion)`, `microphoneLevel`, `captureDrops`, `connect`, `disconnect`, `start(settings)`, `stop`, `setMuted`, `setPlaybackGain`, `selectDesktop`, `forgetDesktop`, `applyRoute`, `applyVoice`, `refreshRoutes`, `pair(target)`, `confirmPair`, `cancelPair`, `discoveryAdvert`, `audioDevicesChanged`, `shutdown`.
- **Callback Interface:** `RegistryStorage.save(blob: ByteArray)`.
- **18 DTO/Enum Types + `Failure` (23 variants):** `PairingTarget`, `Suppression`, `SuppressionLevel`, `VoiceChainConfig`, `VoiceSettings`, `Route`, `PairTrust`, `PairingRequest`, `AudioSettings`, `ConnectionView`, `DirectionView`, `PairingView`, `AudioIntentView`, `SavedDesktopView`, `EndpointView`, `DesktopRoutesView`, `PhoneStateSnapshot`, `AudioInfo`, `ListeningStats`, `Link`, `Subnet`, `VoiceEdit`, `VoiceField`, `VoiceDraft`, `VoiceRebase`, `PairOutcome`, `Code`.

### B.5 Existing Test Coverage & Gaps to Close in Blood
- **`crates/state`:** 50 unit/scenario tests (`desktop.rs` 27, `phone.rs` 23) + 61 coupled scenarios + proptest (`model_sim.rs`, 10 regression seeds) + inline proptests in `types`, `wire`, `session`, `trust`, `registry`, `sas`, `pairing_uri`.
- **`crates/core`:** 15 QUIC/mTLS integration tests (`secure_peers.rs`), 23 `receiver` tests + proptest, 7 `clock_skew` tests (30-min ±80ppm), `codec`/`limiter`/`protocol`/`transport`/`pcm` unit & proptests.
- **`crates/desktop`:** 269 test attributes total, including 12 PipeWire/PulseAudio sandbox integration tests (`tests/routes.rs`) and 3 CLI offline/forget tests (`tests/devices.rs`).
- **Critical Existing Gap:** **0 unit tests** in Windows-only modules (`windows/*.rs`, `doctor/windows.rs`, `audio/wasapi/{mod,capture}.rs`, toast `approval.rs`) — Phase 5 explicitly closes this gap using Blood's `AudioHost` & `OsHooks` effect layers!
