# NOVA PLAY

**Intelligent Adaptive Gaming & Compatibility Platform for macOS**

NOVA PLAY is a local-first, evidence-driven platform to analyze Windows games, understand Mac hardware, detect compatibility runtimes, and generate technical compatibility diagnostics.

> Status: early MVP vertical slice (analysis/diagnostics foundation). It does **not** promise universal compatibility and does **not** fabricate benchmarks.

## What the MVP does

- Detects real Mac hardware profile (CPU/GPU/RAM/OS/Metal/power/disk).
- Scans a user-selected folder for Windows `.exe` games.
- Extracts initial Game DNA (PE arch, SHA-256 fingerprint, import/API/engine heuristics).
- Discovers installed compatibility runtimes (Wine/CrossOver/GPTK/Whisky) best-effort.
- Generates a local Compatibility Passport draft with evidence and confidence.
- Stores results locally in SQLite.

## What the MVP does NOT do

- Launch games.
- Install or bundle third-party runtimes.
- Measure FPS/frame time.
- Bypass DRM/anti-cheat.
- Modify macOS system protections.

## Repo structure

See `docs/architecture/ARCHITECTURE.md` and the monorepo layout (`apps/`, `crates/`, `docs/`, ...).

## Prerequisites

- macOS on Apple Silicon (Intel support planned/architected, not primary MVP target)
- Xcode 26+ / Swift 6 toolchain
- Rust toolchain (`cargo`, `rustc`) — install via https://rustup.rs

## Build (core)

```bash
cd nova-play
PATH="$HOME/.cargo/bin:$PATH" cargo test --workspace
PATH="$HOME/.cargo/bin:$PATH" cargo build -p nova-core
```

## Build (macOS app)

Open `apps/macos/NovaPlayApp` in Xcode or build with `swift build`/`xcodebuild` once the app package is generated.

## Docs

- `docs/AUDIT.md`
- `docs/PRD.md`
- `docs/architecture/ARCHITECTURE.md`
- `docs/architecture/DATA_MODEL.md`
- `docs/architecture/SECURITY.md`
- `docs/development/ROADMAP.md`
- `docs/development/MVP.md`

## Principles

Local-first. Privacy-first. Evidence-driven. Hardware-aware. Reversible. Secure-by-design.
