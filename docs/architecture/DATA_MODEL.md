# Data Model — NOVA PLAY (MVP)

## Core entities

### HardwareProfile
```json
{
  "id": "uuid",
  "captured_at": "ISO-8601",
  "model_name": "MacBook Pro",
  "model_identifier": "Mac16,1",
  "cpu": { "brand": "Apple M4 Pro", "cores_physical": 14, "cores_logical": 14, "arch": "arm64" },
  "gpu": { "name": "Apple M4 Pro", "cores": 20, "metal_family": "apple9", "source": "system_profiler" },
  "memory": { "total_bytes": 25769803776, "available_bytes": 0, "unified": true },
  "os": { "name": "macOS", "version": "26.3", "build": "25D125" },
  "display": { "width_px": 3024, "height_px": 1964, "scale": 2.0 },
  "disk": { "total_bytes": 0, "free_bytes": 0 },
  "power": { "on_ac": true, "battery_percent": null },
  "thermal": { "state": "nominal", "source": "unavailable_public_api", "confidence": "low" },
  "capabilities": { "rosetta2": true, "metal": true, "game_porting_toolkit_supported": "unknown" },
  "evidence": [{"field":"cpu.brand","source":"sysctl","confidence":"high"}]
}
```

### Game
```json
{
  "id": "uuid",
  "display_name": "ExampleGame.exe",
  "path": "/Users/.../ExampleGame.exe",
  "size_bytes": 123456,
  "last_seen_at": "ISO-8601",
  "fingerprint_sha256": "hex",
  "source_root": "/Users/.../Games"
}
```

### GameDNA
```json
{
  "id": "uuid",
  "game_id": "uuid",
  "schema_version": "1.0",
  "executable": { "path": "...", "sha256": "...", "size_bytes": 0 },
  "binary": { "format": "PE32+", "arch": "x86_64", "subsystem": "windows_gui" },
  "engine": { "name": "Unity", "confidence": "medium", "evidence": ["UnityPlayer.dll"] },
  "graphics_apis": [
    {"api":"DirectX","version":"11","confidence":"medium","evidence":["d3d11.dll import"]}
  ],
  "dependencies": [{"name":"d3d11.dll","type":"import","critical":true}],
  "runtimes_required": [{"name":".NET","version":"unknown","confidence":"low"}],
  "config_files": [{"path":".../settings.ini","type":"ini"}],
  "known_issues": [],
  "performance_observations": [],
  "recommended_profile": null,
  "confidence_overall": "medium",
  "analyzed_at": "ISO-8601"
}
```

### RuntimeInstallation
```json
{
  "id": "uuid",
  "kind": "wine|crossover|gptk|whisky|proton|other",
  "name": "Wine Stable",
  "path": "/opt/homebrew/bin/wine64",
  "version": "9.0",
  "arch_support": ["x86_64"],
  "graphics_backends": ["wined3d"],
  "detected_at": "ISO-8601",
  "source": "path_scan",
  "confidence": "high"
}
```

### CompatibilityPassport / DiagnosticReport
```json
{
  "id": "uuid",
  "game_id": "uuid",
  "game_dna_id": "uuid",
  "hardware_snapshot_id": "uuid",
  "status": "Unknown|Experimental|Partially Verified|Verified|Not Working",
  "verdict": "Potentially runnable with Wine + DXVK (not verified by execution)",
  "confidence": "low",
  "recommended_runtime": {"kind":"wine","reason":"..."},
  "recommended_graphics_backend": {"name":"DXVK","reason":"..."},
  "recommended_profile": "Balanced",
  "blockers": [],
  "warnings": ["No runtime execution test performed"],
  "evidence": [],
  "test_environment": {"execution_tested": false},
  "created_at": "ISO-8601"
}
```

## SQLite schema (MVP)

- `schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT)`
- `hardware_snapshots(id TEXT PK, captured_at TEXT, payload_json TEXT)`
- `games(id TEXT PK, fingerprint_sha256 TEXT, path TEXT, display_name TEXT, size_bytes INTEGER, source_root TEXT, last_seen_at TEXT, payload_json TEXT)`
- `game_dna(id TEXT PK, game_id TEXT FK, analyzed_at TEXT, confidence_overall TEXT, payload_json TEXT)`
- `runtimes(id TEXT PK, kind TEXT, name TEXT, path TEXT, version TEXT, detected_at TEXT, payload_json TEXT)`
- `reports(id TEXT PK, game_id TEXT, game_dna_id TEXT, hardware_snapshot_id TEXT, status TEXT, confidence TEXT, created_at TEXT, payload_json TEXT)`
- `audit_log(id TEXT PK, created_at TEXT, actor TEXT, action TEXT, target TEXT, details_json TEXT)`

JSON payloads keep the model extensible without destructive migrations for early MVP; key query fields are also denormalized as columns.

## Phase 4/5 entities (AutoLab + Performance Autopilot)

### Experiment
```json
{
  "id": "uuid",
  "name": "DXVK vs D3DMetal",
  "description": "",
  "experiment_type": "ABTest | SingleRun | StabilityTest",
  "status": "Draft | Running | Completed | Failed | Cancelled",
  "game_id": "uuid-or-empty",
  "hardware_snapshot_id": "uuid-or-empty",
  "configurations": [],
  "results": ["benchmark-result-id"],
  "created_at": "ISO-8601",
  "updated_at": "ISO-8601",
  "completed_at": null,
  "notes": ""
}
```
State machine (enforced by `nova-core`): `Draft` (configurations can be added) → `Running` (results can be added) → `Completed` (requires at least one result). Unknown or skipped transitions return `INVALID_STATE`.

### ExperimentConfiguration
```json
{
  "id": "uuid",
  "name": "Wine + DXVK",
  "runtime_id": null,
  "graphics_backend": "dxvk",
  "environment_variables": {},
  "launch_arguments": [],
  "resolution_width": null,
  "resolution_height": null,
  "quality_preset": "Balanced",
  "notes": ""
}
```

### BenchmarkResult (measured data only)
```json
{
  "id": "uuid",
  "experiment_id": "uuid",
  "game_id": "uuid",
  "hardware_snapshot_id": "uuid",
  "runtime_id": "uuid-or-null",
  "graphics_backend": "dxvk",
  "configuration": {"quality": "Balanced"},
  "duration_seconds": 300,
  "snapshots": [
    {"id": "s1", "captured_at": "ISO-8601", "fps_average": 46.5,
     "frame_time_avg_ms": 21.5, "cpu_utilization_percent": 55.0,
     "memory_used_bytes": 6442450944, "source": "frame_time_capture", "confidence": "low"}
  ],
  "fps_average": 46.5,
  "fps_1pct_lows": 45.0,
  "fps_0p1pct_lows": 45.0,
  "frame_time_avg_ms": 21.5,
  "frame_time_p99_ms": 21.9,
  "max_memory_bytes": 6442450944,
  "avg_cpu_percent": 55.0,
  "crashes": 0,
  "stutters_detected": 0,
  "completed": true,
  "measurement_methodology": "frame_time_capture",
  "created_at": "ISO-8601",
  "source": "imported_json | manual | future-runner",
  "confidence": "low | medium | high"
}
```
Aggregation from snapshots computes averages, percentiles, max memory, stutters (frame_time_avg_ms > 50). `add_result` rejects payloads with neither `fps_average` nor `frame_time_avg_ms` after aggregation: NOVA never invents benchmark numbers.

### ABComparison
```json
{
  "id": "uuid",
  "experiment_id": "uuid",
  "config_a_id": "uuid",
  "config_b_id": "uuid",
  "result_a_id": "uuid",
  "result_b_id": "uuid",
  "fps_delta_percent": 15.1,
  "frame_time_delta_percent": -13.1,
  "memory_delta_percent": 0.0,
  "winner": "A | B | tie",
  "confidence": "low | medium",
  "created_at": "ISO-8601"
}
```
Both result IDs must be completed and both configuration IDs must belong to the experiment. Deltas are `(B - A) / A * 100`.

### OptimizationProposal (rule-based suggestion, not applied to the system)
```json
{
  "id": "uuid",
  "category": "MemoryManagement | GraphicsConfiguration | ShaderCacheManagement | PowerAwareProfile | ...",
  "profile": "Quality | Balanced | Performance | Battery | Custom",
  "title": "Reduce memory pressure",
  "description": "...",
  "rationale": "...",
  "expected_impact": "...",
  "confidence": "low | medium | high",
  "risk_level": "low | medium | high",
  "applicable": true,
  "applicability_notes": ["..."],
  "changes": [{"key": "graphics.texture_quality", "current_value": "High",
               "proposed_value": "Medium", "reversible": true, "rollback_value": "High"}],
  "created_at": "ISO-8601"
}
```
The latest `analyze_and_propose` call replaces the pending proposal batch. Applying a proposal (policy-checked: must be applicable, high-risk + low-confidence rejected) creates an `OptimizationRecord`; proposals with an existing record are excluded from `pending_proposals`.

### OptimizationRecord
```json
{
  "id": "uuid",
  "proposal_id": "uuid",
  "status": "Proposed | Applied | Validated | Reverted | Rejected",
  "baseline_result_id": "benchmark-result-id-or-null",
  "post_change_result_id": "benchmark-result-id-or-null",
  "improvement_delta_percent": 20.0,
  "applied_at": "ISO-8601",
  "reverted_at": null,
  "notes": "..."
}
```
`validate_optimization` requires a completed post-change result. It computes `(post_fps - baseline_fps) / baseline_fps * 100` only when the baseline result is stored in `benchmark_results`; otherwise `improvement_delta_percent` stays `null` (no fabricated delta). `revert_optimization` is allowed from `Applied` or `Validated` only.

## Phase 6 entities (Intelligence Layer)

### FailureAnalysis (rule-based classification; static text only)
```json
{
  "id": "uuid",
  "analyzed_at": "ISO-8601",
  "classifications": [
    {
      "rule_id": "anticheat-named",
      "category": "AntiCheatBlocked",
      "confidence": "high",
      "reason": "...",
      "evidence": [{"source": "symptom[0]", "excerpt": "Easy Anti-Cheat initialization error"}]
    }
  ],
  "primary_category": "AntiCheatBlocked",
  "confidence": "high",
  "notes": ["Static text-only classification from supplied symptoms/report text. ..."]
}
```
Categories: `MissingRuntime`, `AntiCheatBlocked`, `UnsupportedArchitecture`, `MissingDependency`, `GraphicsBackendUnsupported`, `ShaderCompilation`, `CrashAtLaunch`, `CrashInGame`, `MemoryExhaustion`, `DiskSpace`, `PermissionDenied`, `NetworkRequired`, `LauncherFailure`, `ConfigurationError`, `PerformanceStutter`, `Unknown`. At most one match per category (highest confidence, rule order breaks ties), ordered by confidence then rule order. Confidence is `high` (explicit error phrase + named component/engine/signal), `medium` (explicit phrase), or `low` (`Unknown` when nothing matched). Evidence excerpts are capped at 200 chars; long symptom lists are bounded (200 items, 4000 chars each).

### ShaderDiagnosis (catalog matching; static text + context)
```json
{
  "id": "uuid",
  "diagnosed_at": "ISO-8601",
  "engine": "Unity",
  "graphics_api": "DirectX 11",
  "backend": "dxvk",
  "matches": [
    {
      "issue_id": "shader-compile-dx11",
      "title": "...",
      "summary": "...",
      "confidence": "low | medium",
      "matched_symptoms": [{"source": "symptom[0]", "excerpt": "Failed to compile shader: ps_5_0"}],
      "context_matched": ["graphics_api=dx11", "backend=dxvk"],
      "likely_causes": ["..."],
      "diagnostic_steps": ["..."],
      "candidate_mitigations": ["..."],
      "evidence_basis": ["..."]
    }
  ],
  "context_candidates": ["shader-compile-dx11"],
  "notes": ["..."]
}
```
A match requires at least one matched symptom; confidence is `medium` when context (engine/API/backend) also matches or ≥2 symptoms matched, otherwise `low`. Entries that fit the supplied context but lack symptom evidence are listed only in `context_candidates` (not findings). Explicit context that contradicts a catalog entry discards that entry. Candidate mitigations are unverified suggestions for controlled experiments and are never applied automatically.

### ShaderIssue (static catalog entry)
```json
{
  "id": "shader-compile-dx11",
  "title": "D3D11 shader compilation failure under translation",
  "summary": "...",
  "engines": ["any"],
  "graphics_apis": ["dx11"],
  "backends": ["dxvk", "d3dmetal", "wined3d", "any"],
  "symptom_patterns": ["failed to compile shader", "..."],
  "likely_causes": ["..."],
  "diagnostic_steps": ["..."],
  "candidate_mitigations": ["..."],
  "evidence_basis": ["Catalog rule keyed by ..."]
}
```
Eight catalog entries: `shader-compile-dx11`, `shader-compile-dx12`, `shader-cache-stutter`, `shader-moltenvk-spirv`, `shader-dx9-legacy`, `shader-cache-write-failure`, `shader-metal-validation-d3dmetal`, `shader-memory-spike`. API strings normalise (`DirectX 11`/`D3D11`/`DX11` → `dx11`, `Vulkan`, `OpenGL`, ...).

### EvidenceItem / Explanation (provider output bound to evidence)
```json
{
  "id": "report-blocker-1",
  "source": "compatibility_report | failure_classification | shader_catalog | benchmark_result | game_dna | ...",
  "kind": "blocker | warning | fact | measurement | classification | shader",
  "text": "Possible anti-cheat signal detected. ...",
  "confidence": "high | medium | low | very_low | null"
}
```
```json
{
  "id": "uuid",
  "subject": "Game.exe — compatibility explanation",
  "provider_id": "local-evidence",
  "provider_name": "Local evidence-bound explainer",
  "provider_kind": "local",
  "uses_network": false,
  "summary": "The supplied evidence records ...",
  "claims": [{"text": "Blocker: ...", "evidence_refs": ["report-blocker-1"], "confidence": "low"}],
  "cited_evidence_ids": ["report-blocker-1", "..."],
  "supporting_evidence": [{"id": "report-blocker-1", "..."}],
  "constraints": ["..."],
  "limitations": ["Local deterministic provider: ..."],
  "generated_at": "ISO-8601"
}
```
Request validation: 1–64 evidence items, unique non-empty IDs, non-empty source and text, text ≤ 2000 chars. Output validation: ≥1 claim, every claim cites ≥1 existing evidence ID, all cited IDs exist, `uses_network` must be false. The local provider composes claims strictly from evidence (ordered blocker → warning → measurement → classification → shader → fact) and is deterministic in wording for identical evidence.

The optional `local-llm` provider (same output shape, `provider_id: "local-llm"`, `provider_kind: "local"`, `uses_network: false`) sends only the request's evidence items and constraints to a **loopback-only** Ollama/OpenAI-compatible server (`NOVA_LLM_MODEL` required; `NOVA_LLM_API=ollama|openai`, `NOVA_LLM_BASE_URL`, `NOVA_LLM_TIMEOUT_SECS` 5–300 default 60, optional `NOVA_LLM_API_KEY`). It expects strict JSON (`summary`, `claims[{text, evidence_refs, confidence}]`, optional `limitations`), rejects outputs citing unknown evidence (`POLICY_VIOLATION`), clamps lengths, and appends limitations stating that a local loopback model produced the explanation and may be wrong. Provider availability/description is exposed by `intelligence.providers` (`available: false` when unset or misconfigured).

## Phase 7 entities (Compatibility Network)

### CompatibilityPassport (exchange document, sealed with SHA-256 integrity)
Distinct from the stored diagnostic report (`CompatibilityPassport / DiagnosticReport` above): this is the portable JSON file built from a stored report, game, Game DNA and host snapshot.
```json
{
  "schema_version": "1.0",
  "kind": "nova.compatibility_passport",
  "id": "uuid",
  "created_at": "ISO-8601",
  "provenance": {
    "origin": "local_export",
    "created_by": "NOVA PLAY",
    "note": "Static compatibility diagnostic exported locally. Not an execution test; the host section describes the machine that produced the report, not necessarily your Mac."
  },
  "game": {
    "name": "Game.exe",
    "fingerprint_sha256": "<64 hex>",
    "size_bytes": 1234,
    "arch": "x86_64",
    "engine": "Unity",
    "engine_confidence": "high",
    "graphics_apis": ["Direct3D 11"]
  },
  "host": {
    "model_name": "Mac16,1",
    "cpu_arch": "arm64",
    "gpu_name": "Apple M4",
    "macos_version": "26.3",
    "memory_gb": 16
  },
  "diagnostic": {
    "source_report_id": "report-uuid",
    "generated_at": "ISO-8601",
    "status": "Experimental",
    "verdict": "Potentially runnable... Execution was not tested.",
    "confidence": "low",
    "recommended_runtime": {"value": "Wine", "reason": "...", "confidence": "low"},
    "recommended_graphics_backend": {"value": "DXVK", "reason": "...", "confidence": "low"},
    "recommended_profile": "Balanced",
    "blockers": [],
    "warnings": ["No execution test performed."],
    "evidence": ["Binary: PE32+ x86_64"],
    "execution_tested": false
  },
  "integrity": { "algorithm": "sha256", "digest": "<64 hex>" }
}
```
- `integrity.digest` = SHA-256 (lowercase hex) of canonical JSON (object keys recursively sorted, no whitespace, arrays in order) of the entire passport with `integrity.digest` set to `""`. Any field edit, added unknown field, or key-value change alters the digest; invalid → `INTEGRITY_MISMATCH` with `expected_digest`/`computed_digest` details. Missing/wrong algorithm or malformed digest → `INVALID_FORMAT`.
- Limits: `id` ≤100, `created_at` ≤60, short strings ≤500, text ≤4000, `blockers`/`warnings` ≤100, `evidence` ≤200, `graphics_apis` ≤50. Export clamps stored report fields into these limits; an empty game name or missing valid 64-hex fingerprint → `INVALID_STATE`.
- `host` fields are optional; `network.export_passport` with `include_host: false` exports an empty host section. Missing host snapshot yields empty fields.
- Exchange only: `network.import_passport` caches the verified document with `origin: "import"`; import verification notes explicitly say `signed: false` and that a passport is not signed and the diagnostic is the exporter's stored report, not a new evaluation of the importer's Mac.

### CommunityProfile (optional, user-submitted, optionally Ed25519-signed)
```json
{
  "schema_version": "1.0",
  "kind": "nova.community_profile",
  "id": "profile-id",
  "created_at": "ISO-8601",
  "game": { "name": "Game.exe", "fingerprint_sha256": "<64 hex>" },
  "author": "tester",
  "outcome": "Works | Partial | Broken | Unknown",
  "runtime": "Wine 9.0 (community)",
  "graphics_backend": "dxvk",
  "macos_version": "26.3",
  "hardware": "Apple M2, 16 GB",
  "execution_tested": true,
  "confidence": "low | medium | high",
  "notes": "...",
  "evidence": ["..."],
  "signature": {
    "algorithm": "ed25519",
    "key_id": "<first 16 hex of SHA-256(public_key)>",
    "public_key_hex": "<64 hex / 32 bytes>",
    "signature_hex": "<128 hex / 64 bytes>",
    "signed_at": "ISO-8601"
  }
}
```
- `signature` may be `null`/omitted (unsigned). Signed bytes = canonical JSON of the profile **without** the `signature` key. Ed25519 verification uses `verify_strict`; `key_id` must equal the derived fingerprint of `public_key_hex`. Any mismatch, bad algorithm, bad key, bad hex, or content edited after signing → `INVALID_SIGNATURE` (rejected, never cached). `validate_profile` enforces kind/schema/limits/outcome/confidence → failures are `INVALID_FORMAT`.
- Limits: `id` ≤100, `created_at` ≤60, `author` ≤200, `game.name` ≤500, `runtime` ≤2000, `graphics_backend` ≤200, `macos_version` ≤200, `hardware` ≤500, `notes` ≤8000, `evidence` ≤50 items × ≤4000 chars.
- Trust levels (`ProfileTrust`): `signature_status` is `unsigned` or `valid`; `trust_level` is `unverified` (unsigned), `signature_verified` (valid signature from a key not in the local trusted list), or `trusted_key` (valid signature from a key in `trusted_keys`). Notes always state it is a self-reported community profile, not a verified result for your Mac; extra notes flag `execution_tested=false`, empty evidence, an untrusted key, and that a trusted key authenticates the signer, not the truth of the claims.
- Re-importing the same profile id + identical canonical hash is idempotent (`already_cached: true`, original `imported_at` kept). Same id with different valid content replaces the cached row and is reported (`replaced_different_content: true`) with a note.

### TrustedKeyRecord
```json
{
  "key_id": "<16 hex>",
  "public_key_hex": "<64 hex normalized lowercase>",
  "label": "NOVA community key",
  "added_at": "ISO-8601"
}
```
`network.add_trusted_key` validates the Ed25519 public key (`INVALID_KEY` otherwise; uppercase/whitespace normalized), stores it, and re-evaluates all cached profiles (`profiles_updated`). Adding an existing key is idempotent (`already_present: true`, keeps existing label if no new label given). `network.remove_trusted_key` removes it (`NOT_FOUND` if absent) and re-evaluates cached profiles, downgrading `trusted_key` → `signature_verified`. Private keys are never stored or accepted by `nova-core`; signing is done out-of-band by `nova-network-sign`.

### Network IPC request/response notes
- `network.export_passport {report_id, include_host?=true}` → `{passport, digest, suggested_filename, origin: "export", notes}`; writes cache row `origin=export` and audit `network.export_passport`.
- `network.import_passport {passport}` → `{passport, digest, cached, already_cached, replaced_different_content, verification: {integrity: "verified", algorithm: "sha256", signed: false, notes}}`; writes cache row `origin=import` and audit `network.import_passport` (only after verification succeeds).
- `network.list_passports {}` → `{passports: [{id, created_at, cached_at, origin, game_fingerprint, game_name, report_id, digest, passport}], count}` (most recently cached first, limit 100).
- `network.delete_passport {id}` → `{deleted: true, id}`; missing → `NOT_FOUND`.
- `network.import_profile {profile}` → `{profile, trust, cached, already_cached, replaced_different_content, profile_hash}` (profile hash = SHA-256 of canonical profile JSON including signature if present).
- `network.list_profiles {game_fingerprint?}` → `{profiles: [{id, imported_at, game_fingerprint, game_name, outcome, execution_tested, signature_status, trust_level, key_id, profile_hash, trust, profile}], count}` (limit 200; optional 64-hex filter, case-insensitive, invalid → `INVALID_PARAMS`).
- `network.delete_profile {id}` → `{deleted: true, id}`; missing → `NOT_FOUND`.
- `network.trusted_keys {}` → `{keys: [TrustedKeyRecord], count}`.
- `network.add_trusted_key {public_key_hex, label?}` → `{key, already_present, profiles_updated}`.
- `network.remove_trusted_key {key_id}` → `{removed: true, key_id, profiles_updated}`.
- All mutating calls write `audit_log` rows with action `network.*` and bounded details (ids/digests/hashes, never private keys).

## SQLite schema (current)

MVP tables:
- `schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT)`
- `hardware_snapshots(id TEXT PK, captured_at TEXT, payload_json TEXT)`
- `games(id TEXT PK, fingerprint_sha256 TEXT, path TEXT, display_name TEXT, size_bytes INTEGER, source_root TEXT, last_seen_at TEXT, payload_json TEXT)`
- `game_dna(id TEXT PK, game_id TEXT, analyzed_at TEXT, confidence_overall TEXT, payload_json TEXT)`
- `runtimes(id TEXT PK, kind TEXT, name TEXT, path TEXT, version TEXT, detected_at TEXT, payload_json TEXT)`
- `reports(id TEXT PK, game_id TEXT, game_dna_id TEXT, hardware_snapshot_id TEXT, status TEXT, confidence TEXT, created_at TEXT, payload_json TEXT)`
- `audit_log(id TEXT PK, created_at TEXT, actor TEXT, action TEXT, target TEXT, details_json TEXT)`

Phase 4/5 tables (migration version 2):
- `experiments(id TEXT PK, name TEXT, description TEXT, status TEXT, game_id TEXT, hardware_snapshot_id TEXT, created_at TEXT, updated_at TEXT, completed_at TEXT, payload_json TEXT)`
- `experiment_configurations(id TEXT PK, experiment_id TEXT, name TEXT, runtime_id TEXT, graphics_backend TEXT, environment_variables TEXT, launch_arguments TEXT, resolution_width INTEGER, resolution_height INTEGER, quality_preset TEXT, notes TEXT, payload_json TEXT)`
- `benchmark_results(id TEXT PK, experiment_id TEXT, game_id TEXT, hardware_snapshot_id TEXT, runtime_id TEXT, graphics_backend TEXT, configuration TEXT, duration_seconds INTEGER, fps_average REAL, fps_1pct_lows REAL, fps_0p1pct_lows REAL, frame_time_avg_ms REAL, frame_time_p99_ms REAL, max_memory_bytes INTEGER, avg_cpu_percent REAL, crashes INTEGER, stutters_detected INTEGER, completed INTEGER, methodology TEXT, created_at TEXT, source TEXT, confidence TEXT, payload_json TEXT)`
- `ab_comparisons(id TEXT PK, experiment_id TEXT, config_a_id TEXT, config_b_id TEXT, result_a_id TEXT, result_b_id TEXT, fps_delta_percent REAL, frame_time_delta_percent REAL, memory_delta_percent REAL, winner TEXT, confidence TEXT, created_at TEXT, payload_json TEXT)`
- `optimization_records(id TEXT PK, proposal_id TEXT, status TEXT, baseline_result_id TEXT, post_change_result_id TEXT, improvement_delta_percent REAL, applied_at TEXT, reverted_at TEXT, notes TEXT, payload_json TEXT)`
- `optimization_proposals(id TEXT PK, created_at TEXT, payload_json TEXT)` — latest analysis batch only; cleared on each `analyze_and_propose`.

Phase 6 tables (migration version 3):
- `failure_classifications(id TEXT PK, created_at TEXT, primary_category TEXT, confidence TEXT, game_id TEXT, report_id TEXT, payload_json TEXT)` — `intelligence.classify_failure` history.
- `shader_diagnoses(id TEXT PK, created_at TEXT, engine TEXT, graphics_api TEXT, backend TEXT, match_count INTEGER, payload_json TEXT)` — `intelligence.diagnose_shader` history.
- `explanations(id TEXT PK, created_at TEXT, provider_id TEXT, subject TEXT, payload_json TEXT)` — `intelligence.explain` history.

Phase 7 tables (migration version 4):
- `passports(id TEXT PK, created_at TEXT, cached_at TEXT, origin TEXT, game_fingerprint TEXT, game_name TEXT, report_id TEXT, digest TEXT, payload_json TEXT)` — local Compatibility Passport cache; `origin` is `export` or `import`.
- `community_profiles(id TEXT PK, imported_at TEXT, game_fingerprint TEXT, game_name TEXT, outcome TEXT, execution_tested INTEGER, signature_status TEXT, trust_level TEXT, key_id TEXT, profile_hash TEXT, trust_json TEXT, payload_json TEXT)` — local cached community profiles with current trust evaluation.
- `trusted_keys(key_id TEXT PK, public_key_hex TEXT, label TEXT, added_at TEXT)` — user-local trusted Ed25519 public keys.

Migration `INSERT OR IGNORE` statements make re-running schema init idempotent. Every mutating operation in all flows writes to `audit_log` with actor `nova-core` (Phase 7 actions: `network.export_passport`, `network.import_passport`, `network.delete_passport`, `network.import_profile`, `network.delete_profile`, `network.add_trusted_key`, `network.remove_trusted_key`).

## Phase 8 additions (schema v5)
- `settings(key TEXT PRIMARY KEY, value TEXT, updated_at TEXT)`: local settings. Current key: `llm.model` (selected Ollama model; `NOVA_LLM_MODEL` env overrides).
- `launches`: controlled launch records (`id`, `game_id`, `game_name`, `game_path`, `runtime_executable`, `runtime_kind`, `prefix_dir`, `extra_args_json`, `status` running|exited|failed|cancelled|timed_out, `pid`, `started_at/ended_at/duration_ms`, `exit_code/signal`, `stdout_tail/stderr_tail`, `peak_rss_bytes/peak_cpu_percent/avg_cpu_percent/samples`, `error`).
- IPC additions: `intelligence.llm_status`, `intelligence.set_llm_model`, `launch.start|stop|status|list`, `benchmark.analyze_frame_log`.
