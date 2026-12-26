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
- MVP: rule-based recommendation engine (deterministic).
- Input: GameDNA + HardwareProfile + available runtimes.
- Output: recommended runtime/backend/profile + rationale + confidence + risks.
- No automatic system changes.

### AutoLab (`crates/nova-autolab`) / Benchmark (`crates/nova-benchmark`)
- MVP: schema + report storage only; no fake benchmarks.
- Future: controlled test runs with real measurement.

### Performance (`crates/nova-performance`)
- MVP: session/report model. Real-time metrics only when a measured source exists.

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

Methods (MVP): `core.ping`, `core.getInfo`, `hardware.getProfile`, `runtimes.discover`, `games.scanFolder`, `games.getDNA`, `diagnostics.generate`, `reports.list`, `reports.get`.

## 5. Storage

SQLite DB at `~/Library/Application Support/NovaPlay/nova-play.db`.
Migrations versioned in code. Tables: `hardware_snapshots`, `games`, `game_dna`, `runtimes`, `compatibility_reports`, `audit_log`.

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

## 8. Known limitations (MVP)

- No actual game launching.
- No real FPS measurement.
- GPU metrics limited to what public APIs expose.
- Game DNA heuristics may miss/ misidentify engines; confidence is shown.
- Runtime discovery is best-effort (paths/versions vary).
- Not notarized/distributed; developer build only.
