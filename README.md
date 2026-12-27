# NOVA PLAY

**Intelligent Adaptive Gaming & Compatibility Platform for macOS**

NOVA PLAY is a local-first, evidence-driven platform to analyze Windows games, understand Mac hardware, detect compatibility runtimes, generate technical compatibility diagnostics, classify failures and shader issues with rule-based intelligence, compare measured benchmark configurations (AutoLab), record reversible rule-based optimization proposals (Performance Autopilot), and produce local evidence-bound explanations that cite their sources.

> Status: early alpha (vertical slice + AutoLab + Performance Autopilot core + Intelligence Layer). It does **not** promise universal compatibility, does **not** launch games yet, does **not** include an LLM or network AI provider, and does **not** fabricate benchmarks, diagnoses, or performance deltas.

## What it does today

- Detects real Mac hardware profile (CPU/GPU/RAM/OS/Metal/power/disk).
- Scans a user-selected folder for Windows `.exe` games.
- Extracts Game DNA: PE arch/subsystem, SHA-256 fingerprint, bounded PE import table parsing, engine heuristics (Unity/Unreal/Godot/GameMaker/Source/Ren'Py/Construct/RPG Maker), INI launch hints, config files.
- Discovers installed compatibility runtimes (Wine/CrossOver/GPTK/Whisky) and probes their declared graphics backends.
- Generates a local Compatibility Passport draft with evidence, confidence, and linked `game_id`; exports JSON.
- **AutoLab**: persisted experiments and configurations (`Draft → Running → Completed`), imported measured benchmark results with snapshot aggregation (avg/1% lows/frame time/memory/stutters), and A/B comparisons with FPS/frame-time/memory deltas and winner.
- **Performance Autopilot**: deterministic rule-based proposals (low memory, low FPS, stutter/shader cache, battery, anti-cheat guard) with policy validation, apply/validate/revert records, and measured FPS delta only against a stored baseline result.
- **Intelligence Layer**: rule-based failure classification (20 ordered rules, 16 categories, evidence excerpts, best match per category, `Unknown` when nothing matches), shader issue catalog (8 known issues; symptom-backed matches vs context-only candidates; unverified mitigations never auto-applied), and AI-style explanations from a deterministic local provider (`local-evidence`) where every claim cites at least one evidence ID from a stored report, failure classification, shader diagnosis, benchmark result, or bounded extra evidence. No LLM, no network; output policy rejects unsupported claims.
- Stores everything locally in SQLite and writes an audit log for mutating operations.
- macOS SwiftUI app with pages: Home, Game Library, Runtimes, Reports, AutoLab, Autopilot, Intelligence, Settings.

## What it does NOT do (yet)

- Launch games or install runtimes.
- Measure FPS/frame time itself: benchmark results must be imported as measured JSON (from a real measurement source); payloads without measured data are rejected.
- Fabricate benchmark numbers or optimization improvements: missing baselines produce `null` deltas.
- Apply changes to macOS, game files, or runtime settings: Autopilot records proposals/records only; shader candidate mitigations are suggestions only.
- Run an LLM or contact a remote/network AI provider: only the local deterministic evidence-bound explainer is registered; `validate_explanation` rejects network-using output in this phase.
- Add facts, causes, or performance predictions in explanations beyond the supplied evidence; empty evidence is rejected rather than filled in.
- Bypass DRM/anti-cheat or modify macOS security protections.

## Repo structure

See `docs/architecture/ARCHITECTURE.md` for the full architecture and `docs/architecture/DATA_MODEL.md` for entities and SQLite tables.

- `crates/nova-core` — Rust core binary + IPC handlers + SQLite persistence
- `crates/nova-hardware`, `nova-game-dna`, `nova-game-intelligence`, `nova-runtime`, `nova-compatibility`, `nova-security`, `nova-ipc`
- `crates/nova-performance`, `nova-autolab`, `nova-adaptive` — Phase 4/5 models, aggregation, experiments, autopilot
- `crates/nova-failure-intelligence`, `nova-shader-intelligence`, `nova-ai` — Phase 6 rule catalogs, diagnosis, provider trait + local evidence-bound explainer
- `apps/macos/NovaPlayApp` — SwiftUI macOS app (SwiftPM)
- `scripts/verify_autolab_e2e.py` — isolated-DB end-to-end verification for AutoLab + Autopilot
- `scripts/verify_intelligence_e2e.py` — isolated-DB end-to-end verification for the Intelligence Layer
- `docs/` — audit, PRD, architecture, data model, security, roadmap, ADRs

## Prerequisites

- macOS 14+ on Apple Silicon (Intel support planned/architected, not primary target)
- Xcode 26+ / Swift 6 toolchain
- Rust toolchain (`cargo`, `rustc`) — install via https://rustup.rs

## Build & test (core)

```bash
cd nova-play
PATH="$HOME/.cargo/bin:$PATH" cargo test --workspace
PATH="$HOME/.cargo/bin:$PATH" cargo build -p nova-core
python3 scripts/verify_autolab_e2e.py
python3 scripts/verify_intelligence_e2e.py
```

The E2E script uses an isolated temporary SQLite DB (`NOVA_E2E_DB` to override) and runs each IPC call in a separate `nova-core` process, matching how the app uses the core.

## Build & run (macOS app)

```bash
cd apps/macos/NovaPlayApp
swift build
NOVA_CORE_PATH=../../../target/debug/nova-core swift run
```

The app resolves `nova-core` via `NOVA_CORE_PATH`, by searching upward from the working directory for `target/debug/nova-core`, or a known dev fallback.

### Importing benchmark results in AutoLab

Benchmark results are JSON objects with measured data, e.g.:

```json
{
  "graphics_backend": "dxvk",
  "game_id": "your-game-id",
  "hardware_snapshot_id": "your-hardware-id",
  "duration_seconds": 300,
  "snapshots": [
    {"id": "s1", "fps_average": 46.5, "frame_time_avg_ms": 21.5, "cpu_utilization_percent": 55.0, "memory_used_bytes": 6442450944},
    {"id": "s2", "fps_average": 48.0, "frame_time_avg_ms": 20.8, "cpu_utilization_percent": 54.0, "memory_used_bytes": 6442450944}
  ],
  "measurement_methodology": "frame_time_capture",
  "source": "external-measurement",
  "confidence": "low"
}
```

`experiment_id` is filled automatically by the app. NOVA aggregates averages, percentiles, max memory, and stutters from the snapshots.

## Docs

- `docs/AUDIT.md`
- `docs/PRD.md`
- `docs/architecture/ARCHITECTURE.md`
- `docs/architecture/DATA_MODEL.md`
- `docs/architecture/SECURITY.md`
- `docs/development/ROADMAP.md`
- `docs/development/MVP.md`
- `docs/adr/0001-ipc-stdio-json.md`
- `docs/adr/0002-storage-sqlite.md`
- `docs/adr/0003-autolab-autopilot.md`
- `docs/adr/0004-intelligence-layer.md`

## Principles

Local-first. Privacy-first. Evidence-driven. Hardware-aware. Reversible. Secure-by-design. Observable. Reproducible.
