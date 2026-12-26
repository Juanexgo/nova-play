# Repository Audit — NOVA PLAY

Date: 2026-12-25
Auditor: Automated engineering pass (initial)

## Scope

Audit of the target workspace before implementation, per the NOVA PLAY master prompt.

## Environment (real, measured)

- Host: macOS 26.3 (Build 25D125)
- Arch: arm64 (Apple Silicon)
- Xcode: 26.6 (Build 17F113) — `swift`, `xcodebuild` available
- Rust: toolchain present at `~/.cargo/bin` (`cargo`, `rustc`, `rust-analyzer`) but not on default PATH in this shell
- Homebrew: present (`/opt/homebrew/bin/brew`)
- Workspace root: `/Users/juancanul/Portfolio` (not a git repo)
- Target folder: `/Users/juancanul/Portfolio/nova-play` — **empty at audit time** (greenfield)

## Existing code / assets

- No existing NOVA PLAY source code.
- No existing Rust workspace, Swift package, or Xcode project.
- No existing database, runtime bundles, or game fixtures.
- Sibling folders in workspace (`chronos`, `juan-canul-portfolio`, `wasmlab`) are unrelated portfolio projects; they must not be modified.

## What is implemented

- Nothing. Greenfield.

## What is missing (everything required by the master prompt)

- Product/architecture docs (this pass creates the initial set).
- Rust core workspace and crates.
- macOS SwiftUI application.
- IPC bridge between Swift app and Rust core.
- Real hardware detection.
- SQLite persistence.
- Game discovery and Game DNA analysis.
- Runtime discovery.
- Diagnostic/report generation.
- Tests, benchmarks, CI, signing/notarization, distribution.

## Risks / constraints discovered now

1. **Rust not on PATH**: build scripts must use `~/.cargo/bin/cargo` or document PATH setup. Not a blocker.
2. **No Wine/CrossOver/GPTK runtimes detected by default** (to be confirmed by runtime discovery module). MVP must report "not found" honestly, not fake availability.
3. **No real Windows game fixtures in repo**: Game DNA/discovery needs a safe test strategy (synthetic PE fixture + user-provided path). We must not download copyrighted games.
4. **Hardware metrics limits on macOS**: GPU utilization/temperature/power are partially available only via public/supported APIs; some metrics will be unavailable or approximate. Must be labeled by confidence/source.
5. **Game launching / real compatibility** depends on external runtimes (Wine/GPTK/CrossOver) and licenses. MVP will not claim to run AAA games.
6. **macOS 26.3 is a very new/forward build**: APIs and runtime behavior should be verified against supported public APIs; avoid private frameworks.
7. **No git repo**: we should initialize git for the nova-play project itself (isolated) so changes are trackable/reversible.

## Decisions from audit

- Create `nova-play` as a self-contained monorepo with its own git repo.
- Build the first vertical slice around **real analysis + real hardware + real persistence + real UI**, not game launching.
- Use Rust for core/analysis/hardware/runtime discovery; SwiftUI for the macOS app.
- Use JSON-over-stdio as MVP IPC (simple, auditable, no privileged daemon). Document upgrade path to XPC/unix socket.
- Use SQLite (via `rusqlite`) for local persistence.
- Do not integrate Wine/GPTK binaries; only detect and report them.
- Do not fabricate benchmarks or compatibility claims.

## Audit verdict

Greenfield project with good host tooling for a Swift+Rust vertical slice. The main constraint is absence of runtimes/games for end-to-end launch testing; the MVP will target **analysis and diagnostic reporting**, which is verifiable now.
