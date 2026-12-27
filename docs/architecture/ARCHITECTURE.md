# System Architecture — NOVA PLAY

## 1. Architectural style

Modular, local-first, evidence-driven system with a **SwiftUI macOS app** (presentation + OS integration) and a **Rust core engine** (analysis, detection, persistence, orchestration). Components communicate via a versioned IPC protocol.

```
┌─────────────────────────────────────────────────────────────┐
│                    NOVA PLAY macOS App (SwiftUI)            │
│  Home | Library | Game Intelligence | AutoLab | Performance │
│  Compatibility | Runtime Manager | Settings                 │
│  ─────────────── Swift ViewModels / Services ───────────────│
│                    NovaCoreClient (IPC)                     │
└───────────────────────────┬─────────────────────────────────┘
                            │ JSON-RPC-like over stdio (MVP)
                            │ (upgrade: Unix socket / XPC)
┌───────────────────────────▼─────────────────────────────────┐
│                      NOVA Core (Rust)                       │
│  IPC Router · Command Handlers · Event Bus · Config · Log   │
├──────────┬──────────┬──────────┬──────────┬─────────────────┤
│ Hardware │ Game DNA │ Runtime  │ AutoLab  │ Compatibility   │
│ Intel    │ /Analysis│ Orchestr.│/Benchmark│ / Knowledge     │
├──────────┴──────────┴──────────┴──────────┴─────────────────┤
│  Security Policy · Storage (SQLite) · Observability         │
└─────────────────────────────────────────────────────────────┘
                            │
              ┌─────────────┼─────────────┐
              ▼             ▼             ▼
        macOS APIs     Filesystem     External runtimes
      (system_profiler  (read-only    (detected only;
       sysctl, ioreg,    scan/inspect)  never bundled
       diskutil, etc.)                 without license)
```

## 2. Component responsibilities

### SwiftUI App (`apps/macos`)
- Native macOS UI, navigation, accessibility.
- Displays only data returned by core or clearly-labeled local UI state.
- Starts/manages the `nova-core` process.
- Sends commands, receives responses/events.
- File/folder picking via macOS dialogs (user consent).

### NOVA Core (`crates/nova-core`)
- Process entrypoint, lifecycle, config loading, logging init.
- Owns IPC router and dispatch.
- Coordinates subsystems.

### IPC (`crates/nova-ipc`)
- Versioned request/response/event envelope.
- JSON serialization (serde). Schema-versioned.
- MVP transport: newline-delimited JSON over stdio.
- Upgrade path: Unix domain socket / XPC for isolation & multi-client.

### Hardware Intelligence (`crates/nova-hardware`)
- Collects real host facts via supported macOS commands/APIs:
  - `sysctl` (CPU, memory, arch)
  - `system_profiler` (GPU, model, Metal) — parsed
  - `sw_vers` (macOS version)
  - `df`/statfs (disk)
  - `pmset` / IOKit battery queries (power source/battery)
  - display via CoreGraphics through a small helper or system_profiler
- Returns `HardwareProfile` with per-field source and confidence.
- No private APIs, no hardware control.

### Game Intelligence (`crates/nova-game-intelligence`)
- Folder scanning for `.exe` files (bounded, user-selected root only).
- Metadata extraction (size, timestamps, path).
- Calls Game DNA analyzer.

### Game DNA (`crates/nova-game-dna`)
- Reads PE headers (PE32/PE32+) safely with bounded reads.
- Extracts: arch, imports, sections, version info when present.
- Heuristic signal detection (strings/imports): DirectX 9/10/11/12, DXGI, Vulkan, OpenGL, D3DMetal hints, .NET, common engines (Unity/Unreal/Godot/Source) based on known file/import patterns.
- Computes executable fingerprint (SHA-256, size).
- Emits `GameDNA` with evidence + confidence per claim.
- Never modifies game files.

### Runtime Orchestrator/Discovery (`crates/nova-runtime`)
- Discovers known runtime locations (read-only):
  - Wine (`wine`, `wine64`) in PATH/common locations
  - CrossOver (`/Applications/CrossOver.app`, bottles paths)
  - Apple Game Porting Toolkit (known paths)
  - Whisky / Heroic / PlayOnMac prefixes (metadata only)
- Reports name, path, version (if detectable), type, capabilities (declared/observed).
- No install, no launch in MVP.

### Adaptive Runtime (`crates/nova-adaptive`)
- Rule-based, deterministic recommendation engine.
- Input: CompatibilityReport (warnings/blockers) + baseline `BenchmarkResult`.
- Output: `OptimizationProposal`s with category, profile, rationale, expected impact, confidence, risk, applicability notes, and reversible `ProposedChange`s.
- Policy validation rejects non-applicable proposals and high-risk/low-confidence proposals.
- Records only: applying creates an `OptimizationRecord`; NOVA does not modify system or game settings in this phase.
- Validation computes a real FPS delta only when the baseline result is stored; otherwise the delta stays `null`.

### AutoLab (`crates/nova-autolab`)
- Persisted experiments (`Draft → Running → Completed`), configurations, benchmark results, and A/B comparisons in SQLite via `nova-core`.
- `nova-performance` holds `PerformanceSnapshot` / `BenchmarkResult` models and snapshot aggregation (averages, percentiles, max memory, stutter threshold).
- Benchmark data is measured input only: imported JSON with snapshots/metrics; payloads without measured data are rejected. A real in-app runner remains future work and requires a runnable runtime/game.
- A/B comparisons require completed results and configurations belonging to the experiment; deltas are `(B - A) / A * 100` for FPS, frame time, and memory.

### Performance (`crates/nova-performance`)
- Benchmark snapshot/result model and aggregation. Real-time metrics only when a measured source exists.

### Failure Intelligence (`crates/nova-failure-intelligence`)
- MVP: rule-based classification from known error strings/log patterns.

### Shader Intelligence (`crates/nova-shader-intelligence`)
- MVP: data model and known-issue catalog hooks.

### Compatibility / Knowledge (`crates/nova-compatibility`, `nova-knowledge`)
- Compatibility Passport model and SQLite persistence.
- Local-first; sync interface defined but disabled.

### Security (`crates/nova-security`)
- Path allowlist validation (user-selected roots).
- Command execution policy (no arbitrary shell; fixed arg vectors).
- Download verification primitives (checksums/signatures) for future use.
- Audit log events.

## 3. Data flow (MVP)

1. User opens app → Swift starts `nova-core` process.
2. App calls `system.getHardwareProfile`.
3. Core collects hardware facts → stores snapshot in SQLite → returns profile.
4. User selects game folder → app calls `games.scanFolder`.
5. Core scans `.exe` files, extracts metadata, computes Game DNA → stores in SQLite → returns results.
6. User selects a game → app calls `diagnostics.generate`.
7. Core loads Game DNA + hardware + runtime discovery → deterministic rules produce Compatibility Passport draft → stores report → returns it.
8. UI renders report with evidence/confidence labels.
9. User creates an AutoLab experiment, adds configurations, imports measured benchmark results (JSON), and compares two results (A/B deltas + winner stored in SQLite).
10. User selects a saved report + stored baseline result in Performance Autopilot → proposals persisted as the latest pending batch → apply creates a reversible record → validate against an imported post-change result (real delta only if baseline stored) → revert restores the record state.

## 4. IPC design (MVP)

Transport: newline-delimited JSON over stdio.
Request:
```json
{"id":"uuid","version":"1.0","method":"hardware.getProfile","params":{}}
```
Response:
```json
{"id":"uuid","ok":true,"result":{...}}
```
Error:
```json
{"id":"uuid","ok":false,"error":{"code":"SCAN_FAILED","message":"...","details":{}}}
```
Event (core -> app):
```json
{"event":"scan.progress","version":"1.0","payload":{"scanned":12,"found":3}}
```

Methods (MVP): `core.ping`, `core.getInfo`, `hardware.getProfile`, `runtimes.discover`, `runtimes.probe_backends`, `games.scanFolder`, `diagnostics.generate`, `reports.list`, `reports.get`.

Methods (Phase 4 — AutoLab): `autolab.create_experiment`, `autolab.add_configuration`, `autolab.start_experiment`, `autolab.add_result`, `autolab.complete_experiment`, `autolab.list_experiments`, `autolab.get_experiment`, `autolab.compare_ab`.

Methods (Phase 5 — Performance Autopilot): `adaptive.analyze_and_propose`, `adaptive.apply_proposal`, `adaptive.validate_optimization`, `adaptive.revert_optimization`, `adaptive.get_records`, `adaptive.pending_proposals`.

All state is persisted in SQLite; every `nova-core` invocation is stateless across processes. Mutating methods write `audit_log` entries and return typed error codes (`NOT_FOUND`, `INVALID_PARAMS`, `INVALID_STATE`, `NOT_APPLICABLE`, ...).

## 5. Storage

SQLite DB at `~/Library/Application Support/NovaPlay/nova-play.db` (override with `NOVA_DB_PATH` for tests).
Migrations versioned in code. Tables: `hardware_snapshots`, `games`, `game_dna`, `runtimes`, `reports`, `audit_log`, plus Phase 4/5 tables `experiments`, `experiment_configurations`, `benchmark_results`, `ab_comparisons`, `optimization_records`, `optimization_proposals` (see `DATA_MODEL.md`).

## 6. Security model

- Core runs as normal user process, no elevated privileges.
- Only scans user-selected directories.
- No arbitrary command execution from AI or external input.
- External processes (sysctl/system_profiler/etc.) invoked with fixed arguments.
- No network required for MVP.
- Future downloads: HTTPS + checksum + signature required before use.

## 7. Extensibility

- New runtimes/backends implement a `RuntimeProvider` trait.
- New analysis heuristics are additive and confidence-labeled.
- IPC methods versioned; unknown fields ignored.
- AI provider is a trait behind policy engine (Phase 6).

## 8. Known limitations

- No actual game launching.
- No built-in FPS/frame-time capture or benchmark runner yet: AutoLab ingests measured results supplied as JSON.
- Performance Autopilot only records proposals/records; it does not modify system or game files, so "revert" restores the record state rather than changing external configuration.
- Optimization validation can only compute a real delta when the baseline benchmark result is stored in SQLite.
- GPU metrics limited to what public APIs expose.
- Game DNA heuristics may miss/misidentify engines; confidence is shown.
- Runtime discovery is best-effort (paths/versions vary).
- Not notarized/distributed; developer build only.
