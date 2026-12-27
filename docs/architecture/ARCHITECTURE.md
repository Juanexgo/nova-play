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
- Rule-based classifier over supplied symptom text, report blockers/warnings, and optional exit code / engine / API / backend / runtime context.
- 20 ordered rules across 16 categories; one match per category (best confidence wins); every match records `rule_id`, `reason`, and bounded evidence excerpts with sources (`symptom[i]`, `exit_code`).
- Unmatched input yields `Unknown` with `low` confidence and an explanatory note; anti-cheat matches state that NOVA does not bypass anti-cheat.

### Shader Intelligence (`crates/nova-shader-intelligence`)
- Static catalog of 8 known shader/pipeline issues across DX9/DX11/DX12/Vulkan/MoltenVK/D3DMetal/DXVK/WineD3D/vkd3d.
- Diagnosis requires ≥1 matched symptom for a finding (`medium` if context also matches or ≥2 symptoms, else `low`); context-only entries are returned as `context_candidates`.
- Candidate mitigations are unverified suggestions for controlled experiments (e.g., AutoLab); NOVA never applies them.

### AI Explanations (`crates/nova-ai`)
- `ExplanationProvider` trait (`info`, `explain`) + `ProviderRegistry`. `ProviderRegistry::with_defaults()` registers two local providers:
  - `local-evidence` (always available): deterministic template provider that composes claims strictly from supplied `EvidenceItem`s and cites their IDs. `provider_kind: "local"`, `uses_network: false`, `model: null`.
  - `local-llm` (optional, disabled unless `NOVA_LLM_MODEL` is set): calls a user-run model server on **loopback only** — Ollama `/api/chat` or OpenAI-compatible `/v1/chat/completions` (LM Studio, llama.cpp) — via a small blocking HTTP/1.1 client on std::net. Config from `NOVA_LLM_MODEL`, `NOVA_LLM_API` (`ollama` default | `openai`), `NOVA_LLM_BASE_URL` (defaults `http://127.0.0.1:11434` or `http://127.0.0.1:1234/v1`), `NOVA_LLM_TIMEOUT_SECS` (5–300, default 60), optional `NOVA_LLM_API_KEY`. Only plain `http://` with literal loopback host (`127.0.0.1`, `localhost`, `[::1]`) is accepted; userinfo/query/https/non-loopback are refused and disable the provider. Responses are capped at 512 KiB; provider output is strict JSON, has unknown/unsupported evidence refs rejected, lengths clamped, honest limitations appended, and passes `validate_explanation`; still reported as `provider_kind: "local"`, `uses_network: false`.
  - `ProviderRegistry::deterministic_only()` exists for callers/tests that want no LLM at all.
- `validate_request` enforces 1–64 evidence items with unique IDs and bounded text; `validate_explanation` rejects empty claims, claims without references, unknown references, or network-using output in this phase.
- `nova-core` gathers evidence only from stored/inline artifacts (compatibility report, failure classification, shader diagnosis, stored benchmark result, caller-supplied extra evidence), so explanations cannot invent facts or performance deltas.

### Compatibility Diagnostics (`crates/nova-compatibility`)
- Deterministic rules that turn Game DNA + hardware snapshot + detected runtimes into the stored diagnostic report (`status`, `verdict`, recommendations, blockers/warnings, evidence, `execution_tested: false`); reports are persisted by `nova-core` and are the source for Compatibility Passport export. (`nova-knowledge` remains a placeholder directory, not a workspace member.)
- Compatibility Network (Phase 7) is implemented in `crates/nova-network`; local-first, no sync.

### Compatibility Network (`crates/nova-network`)
- Pure, offline library (no HTTP client, no sync, no browsing) defining the exchange documents and trust math; file access and persistence stay in the app/`nova-core`.
- **Compatibility Passport** (`nova.compatibility_passport`, schema `1.0`): portable JSON exported from a stored report linked to a scanned game (`fingerprint_sha256` required). Contains `provenance` (`origin: local_export`), `game` (name, fingerprint, size, arch, engine, graphics APIs), optional `host` (exporter's Mac: model, CPU arch, GPU, macOS, memory — omitted when the user unchecks host), `diagnostic` (source report id, generated_at, status, verdict, confidence, recommended runtime/backend/profile, blockers/warnings/evidence, `execution_tested`), and `integrity { algorithm: "sha256", digest }`. Digest = SHA-256 of canonical JSON (recursively sorted keys) with `integrity.digest` blanked, so edits, extra fields, or corruption are detected (`INTEGRITY_MISMATCH`). Not a signature.
- **Community Profile** (`nova.community_profile`, schema `1.0`): optional user-submitted report keyed by game fingerprint (`outcome` ∈ `Works|Partial|Broken|Unknown`, `confidence` ∈ `low|medium|high`, runtime/backend/macOS/hardware/notes/evidence/`execution_tested`, self-declared author) with optional `signature { algorithm: "ed25519", key_id, public_key_hex, signature_hex, signed_at }`. Signing bytes = canonical JSON of the profile without `signature`. `key_id` = first 16 hex of SHA-256(public key). Unsigned → `unverified`; valid signature → `signature_verified`; valid signature whose key is in the local `trusted_keys` list → `trusted_key`. Any invalid signature → `INVALID_SIGNATURE`, rejected and never cached. Trust evaluation appends honest notes when unsigned, untrusted key, `execution_tested=false`, or no evidence.
- **Signing CLI** (`nova-network-sign` binary in `nova-network`, developer tooling): `keygen` (32 bytes from `/dev/urandom`), `sign` (seed via `NOVA_PROFILE_SIGNING_KEY` or `--seed-file`), `verify` (with optional `--trusted-key`). Private keys never pass through IPC, the app, or SQLite.
- **Local cache & trust list** in SQLite: `passports` (`origin` export/import, digest, fingerprint, report id, payload), `community_profiles` (hash, signature status, trust level, key id, trust notes, payload), `trusted_keys`. Adding/removing a trusted key re-evaluates every cached profile immediately. No network or sync server exists.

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
11. In the Intelligence page, the user classifies failure text (or a saved report), diagnoses shader symptoms against the static catalog, and generates an evidence-bound explanation citing report/failure/shader/benchmark evidence — all persisted in SQLite and audited; the deterministic local provider adds no facts beyond supplied evidence, and the optional `local-llm` provider (loopback model server) must pass the same evidence/output policy.
12. In the Network page, the user exports a Compatibility Passport from a stored diagnostic report (sealed with a canonical SHA-256 digest, cached with `origin=export`, saved as a JSON file via a macOS save panel) or imports a passport JSON file (digest verified, tampered files rejected, cached with `origin=import`). The app reads/writes files itself; `nova-core` never touches arbitrary paths.
13. The user optionally imports a community profile JSON file (unsigned or Ed25519-signed) and manages a local trusted-key list. Signatures are verified out of band by the `nova-network-sign` CLI; `nova-core` verifies signatures/trust against `trusted_keys`, stores cache rows, and re-evaluates cached profiles when keys are added/removed. Everything is audited (`network.*`).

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

Methods (Phase 6 — Intelligence Layer): `intelligence.providers`, `intelligence.failure_rules`, `intelligence.shader_catalog`, `intelligence.classify_failure`, `intelligence.list_failures`, `intelligence.diagnose_shader`, `intelligence.list_shader_diagnoses`, `intelligence.explain`, `intelligence.list_explanations`. Intelligence errors: `INVALID_PARAMS` (no evidence, bad request, policy-independent input errors), `UNKNOWN_PROVIDER`, `PROVIDER_UNAVAILABLE`, `POLICY_VIOLATION`, `NOT_FOUND`.

Methods (Phase 7 — Compatibility Network): `network.export_passport`, `network.import_passport`, `network.list_passports`, `network.delete_passport`, `network.import_profile`, `network.list_profiles`, `network.delete_profile`, `network.trusted_keys`, `network.add_trusted_key`, `network.remove_trusted_key`. Network errors: `INVALID_PARAMS`, `NOT_FOUND`, `INVALID_STATE` (e.g. report has no linked game fingerprint to export), `INVALID_FORMAT`, `INTEGRITY_MISMATCH` (with `expected_digest` / `computed_digest` details), `INVALID_SIGNATURE`, `INVALID_KEY`.

All state is persisted in SQLite; every `nova-core` invocation is stateless across processes. Mutating methods write `audit_log` entries and return typed error codes (`NOT_FOUND`, `INVALID_PARAMS`, `INVALID_STATE`, `NOT_APPLICABLE`, `UNKNOWN_PROVIDER`, `POLICY_VIOLATION`, ...).

## 5. Storage

SQLite DB at `~/Library/Application Support/NovaPlay/nova-play.db` (override with `NOVA_DB_PATH` for tests).
Migrations versioned in code (current version 4). Tables: `hardware_snapshots`, `games`, `game_dna`, `runtimes`, `reports`, `audit_log`, Phase 4/5 tables `experiments`, `experiment_configurations`, `benchmark_results`, `ab_comparisons`, `optimization_records`, `optimization_proposals`, Phase 6 tables `failure_classifications`, `shader_diagnoses`, `explanations`, and Phase 7 tables `passports`, `community_profiles`, `trusted_keys` (see `DATA_MODEL.md`).

## 6. Security model

- Core runs as normal user process, no elevated privileges.
- Only scans user-selected directories.
- No arbitrary command execution from AI or external input.
- External processes (sysctl/system_profiler/etc.) invoked with fixed arguments.
- No remote network required or used by core flows: the optional `local-llm` provider only connects to a literal loopback host over `http://`; the Compatibility Network is pure offline JSON exchange (imports/exports via user-chosen files in the app).
- Future downloads: HTTPS + checksum + signature required before use.

## 7. Extensibility

- New runtimes/backends implement a `RuntimeProvider` trait.
- New analysis heuristics are additive and confidence-labeled.
- IPC methods versioned; unknown fields ignored.
- AI provider is a trait behind an evidence/output policy (`nova-ai::ExplanationProvider` + `validate_explanation`); only local providers are registered (`local-evidence` deterministic and optional loopback-only `local-llm`), and network-using output is rejected.
- Compatibility Network documents carry `schema_version`/`kind`; new fields are digest-covered, so format changes require a schema version bump. New signature algorithms/runtimes can be added behind validation, but only `sha256` (passport digest) and `ed25519` (profile signature) are accepted today.

## 8. Known limitations

- No actual game launching.
- No built-in FPS/frame-time capture or benchmark runner yet: AutoLab ingests measured results supplied as JSON.
- Performance Autopilot only records proposals/records; it does not modify system or game files, so "revert" restores the record state rather than changing external configuration.
- Optimization validation can only compute a real delta when the baseline benchmark result is stored in SQLite.
- Failure classification is rule-based on supplied text and cannot inspect actual crash dumps or game logs automatically.
- Shader diagnosis is catalog-based; matches depend on symptom wording and context and are not verified fixes.
- Explanations come from a deterministic local template provider by default; the optional local LLM (`local-llm`) requires a loopback model server you run yourself, is disabled unless configured, and its output remains bounded by the evidence policy. No remote/cloud provider exists.
- Compatibility Network has no sync server, discovery, or auto-update; users must exchange JSON files themselves. Passport digests are integrity checks, not signatures. Community profiles are self-asserted claims: signatures authenticate keys, `trusted_key` only means the key is in your local list, and NOVA never verifies claims or applies their suggestions.
- GPU metrics limited to what public APIs expose.
- Game DNA heuristics may miss/misidentify engines; confidence is shown.
- Runtime discovery is best-effort (paths/versions vary).
- Not notarized/distributed; developer build only.

## Phase 8 components
- `nova-runtime/launch`: controlled launch + monitor (process group, stdout/stderr tails, ps-based CPU/RSS sampling, SQLite result persistence by core).
- `nova-benchmark`: deterministic frame-time log parser/stats (PresentMon/NOVA CSV). No capture.
- `nova-ai/llm`: local loopback LLM config (env or stored model), model listing, evidence-bound JSON validation.
- `nova-core`: schema v5 (`settings`, `launches`), IPC handlers for LLM status/model selection, launch lifecycle, and frame-log analysis.
