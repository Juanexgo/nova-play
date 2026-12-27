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
Request validation: 1–64 evidence items, unique non-empty IDs, non-empty source and text, text ≤ 2000 chars. Output validation: ≥1 claim, every claim cites ≥1 existing evidence ID, all cited IDs exist, `uses_network` must be false in this phase. The local provider composes claims strictly from evidence (ordered blocker → warning → measurement → classification → shader → fact) and is deterministic in wording for identical evidence.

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

Migration `INSERT OR IGNORE` statements make re-running schema init idempotent. Every mutating operation in all flows writes to `audit_log` with actor `nova-core`.
