# Product Requirements Document — NOVA PLAY

## Product name
NOVA PLAY — Intelligent Adaptive Gaming & Compatibility Platform (macOS)

## Problem
Running Windows games on macOS requires fragmented tools (Wine/CrossOver/GPTK/community tips) and guesswork. Users lack a trustworthy, local, evidence-based system that explains *why* a game may or may not work on *their* Mac and tracks what was actually tested.

## Product goal
Provide a local-first macOS platform that analyzes Windows games, understands host hardware, detects available compatibility runtimes, and produces reproducible technical compatibility diagnostics — with a foundation for adaptive execution, benchmarking, and learning.

## Non-goals (explicit)
- Not a game store/launcher clone.
- Not a Wine fork or binary redistributor in MVP.
- No promise of universal compatibility.
- No fake FPS/benchmark numbers.
- No DRM/anti-cheat bypass.
- No unsupported macOS system modifications (no SIP/Gatekeeper disablement).
- No cloud dependency for core local functions.

## Target users
- macOS gamers wanting to know if/how a Windows game can run on their Mac.
- Technical users/tinkerers who want evidence, logs, and reproducible configs.
- Developers/contributors building compatibility knowledge.

## Core principles
Local-first, privacy-first, evidence-driven, hardware-aware, reversible, modular, extensible, secure-by-design, observable, reproducible.

## Functional requirements (product-level)

### P0 — MVP (vertical slice)
1. macOS app launches and shows real system hardware summary.
2. Rust core runs locally and responds over IPC.
3. Hardware detection: model, CPU, GPU, arch, RAM/unified memory, macOS version, Metal family (when available via public API), display resolution, disk space, power/battery state.
4. SQLite initialized locally; stores scans, hardware snapshots, games, reports.
5. Game discovery: user selects folder; app scans for Windows executables (`.exe`) and records metadata.
6. Game DNA (initial): executable fingerprint (hash/size), PE architecture (x86/x64), detected imports/strings hints (DirectX/DXGI/D3D/Vulkan/OpenGL/.NET), config files nearby, size/timestamps, confidence-labeled findings.
7. Runtime discovery: detect installed Wine/CrossOver/Game Porting Toolkit/Whisky/Proton-like paths where discoverable; report version/path/capabilities known; no installation.
8. Basic diagnostic: combine Game DNA + hardware + runtimes into a Compatibility Passport draft with confidence and evidence.
9. UI connected to real data (no mock data presented as real).
10. All operations local; no personal data collection.

### P1
- Runtime environment/prefix management.
- Game launch orchestration with process monitoring.
- Session logs and crash capture.
- Compatibility Passport persistence and comparison.

### P2
- AutoLab benchmarks (real measurements only), A/B config experiments.
- Performance Autopilot with rollback.
- Shader/stutter observation.

### P3
- Failure Intelligence (rule-based + optional AI explanations).
- Optional local/remote AI providers behind policy engine.
- Optional community compatibility sync.

## Non-functional requirements
- **Security**: least privilege, no shelling out with untrusted input unsafely, path validation, signed manifest/checksum verification for future downloads, audit log.
- **Privacy**: no telemetry by default; all data local; exports user-initiated.
- **Performance**: scanning/analysis runs off UI thread; incremental results; memory-bounded file reads.
- **Reliability**: errors surfaced with actionable messages; DB migrations versioned; reversible config changes (future).
- **Testability**: deterministic fixtures for PE parsing; unit tests in Rust; integration tests for IPC/DB.
- **Accessibility**: SwiftUI native controls, VoiceOver labels, readable contrast.

## Success metrics (MVP)
- App starts and displays real hardware data on the host Mac.
- User can scan a folder and see detected `.exe` files.
- Selecting a game produces a Game DNA report with evidence fields.
- Runtime discovery reports found/not-found states accurately.
- A diagnostic report can be exported as JSON/Markdown.
- All Rust tests pass; Swift app builds.

## Risks
- Runtime diversity and licensing constraints.
- Limited public APIs for some GPU/thermal metrics.
- PE/game analysis heuristics can be wrong — must show confidence.
- Anti-cheat/DRM can block real execution (outside MVP scope; must be reported).

## Open questions
- Distribution model (direct notarized app vs. App Store) — affects sandboxing/entitlements.
- Which runtime backends to support first for real launching (Phase 3 decision).
- Local model runtime choice for AI layer (Phase 6).
