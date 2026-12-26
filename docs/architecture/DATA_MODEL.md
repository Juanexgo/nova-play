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
