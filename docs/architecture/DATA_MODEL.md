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

Every mutating operation in both flows writes to `audit_log` with actor `nova-core`.
