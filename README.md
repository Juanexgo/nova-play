# NOVA PLAY

**Intelligent Adaptive Gaming & Compatibility Platform for macOS**

[Guía de instalación y uso en español](docs/GUIA_DE_USO.md) · [Licencia MIT](LICENSE)

Author: JuanCanul

NOVA PLAY is a local-first, evidence-driven platform to analyze Windows games, understand Mac hardware, detect compatibility runtimes, generate technical compatibility diagnostics, classify failures and shader issues with rule-based intelligence, compare measured benchmark configurations (AutoLab), record reversible rule-based optimization proposals (Performance Autopilot), produce local evidence-bound explanations that cite their sources, and exchange sealed compatibility passports and optional signed community profiles by file (Compatibility Network).

> Status: early alpha (vertical slice + AutoLab + Performance Autopilot core + Intelligence Layer + Compatibility Network). It does **not** promise universal compatibility, supports controlled launches with a user-installed runtime, does **not** include a cloud/remote AI provider (an optional free local LLM can be enabled against a loopback model server you run), and does **not** fabricate benchmarks, diagnoses, or performance deltas.

## What it does today

- Detects real Mac hardware profile (CPU/GPU/RAM/OS/Metal/power/disk).
- Scans a user-selected folder for Windows `.exe` games.
- Extracts Game DNA: PE arch/subsystem, SHA-256 fingerprint, bounded PE import table parsing, engine heuristics (Unity/Unreal/Godot/GameMaker/Source/Ren'Py/Construct/RPG Maker), INI launch hints, config files.
- Discovers installed compatibility runtimes (Wine/CrossOver/GPTK/Whisky) and probes their declared graphics backends.
- Generates a local Compatibility Passport draft with evidence, confidence, and linked `game_id`; exports JSON.
- **AutoLab**: persisted experiments and configurations (`Draft → Running → Completed`), imported measured benchmark results with snapshot aggregation (avg/1% lows/frame time/memory/stutters), and A/B comparisons with FPS/frame-time/memory deltas and winner.
- **Performance Autopilot**: deterministic rule-based proposals (low memory, low FPS, stutter/shader cache, battery, anti-cheat guard) with policy validation, apply/validate/revert records, and measured FPS delta only against a stored baseline result.
- **Intelligence Layer**: rule-based failure classification (20 ordered rules, 16 categories, evidence excerpts, best match per category, `Unknown` when nothing matches), shader issue catalog (8 known issues; symptom-backed matches vs context-only candidates; unverified mitigations never auto-applied), and evidence-bound explanations from a deterministic local provider (`local-evidence`) where every claim cites at least one evidence ID from a stored report, failure classification, shader diagnosis, benchmark result, or bounded extra evidence. An optional free `local-llm` provider can be enabled against Ollama / LM Studio / llama.cpp on **loopback only** (see below); its output passes the same evidence-reference policy and never runs actions.
- **Compatibility Network**: portable **Compatibility Passport** export/import (`nova.compatibility_passport`, sealed with a canonical SHA-256 digest; tampering or extra fields rejected with `INTEGRITY_MISMATCH`), optional **community profiles** (`nova.community_profile`, unsigned or Ed25519-signed; trust levels `unverified` / `signature_verified` / `trusted_key`; invalid signatures rejected), local trusted-key list (add/remove re-evaluates cached profiles), local cache with provenance (`export` / `import`), and audit trail. Everything is exchanged as JSON files you import/export yourself — no sync server, no account, no telemetry.
- Stores everything locally in SQLite and writes an audit log for mutating operations.
- macOS SwiftUI app with pages: Home, Game Library, Runtimes, Reports, AutoLab, Autopilot, Intelligence, Network, Settings.

## What it does NOT do (yet)

- Install runtimes or capture GPU frames in-app. Controlled launches require a user-installed runtime.
- Capture FPS/frame time itself: import measured JSON or frame-time CSV logs from an external measurement source.
- Fabricate benchmark numbers or optimization improvements: missing baselines produce `null` deltas.
- Apply changes to macOS, game files, or runtime settings: Autopilot records proposals/records only; shader candidate mitigations are suggestions only.
- Run an LLM or contact a remote/cloud AI provider: only the deterministic `local-evidence` provider is active by default. The optional `local-llm` provider talks exclusively to a model server you run on this Mac at a loopback address (`127.0.0.1` / `localhost` / `::1` over `http://`); non-loopback endpoints are refused, and `validate_explanation` rejects any network-using output.
- Add facts, causes, or performance predictions in explanations beyond the supplied evidence; empty evidence is rejected rather than filled in. LLM claims that cite unknown evidence, malformed JSON, and outputs without valid references are rejected with `POLICY_VIOLATION` and never persisted.
- Sync passports/profiles automatically, download community content, or create accounts: the Compatibility Network is file-based, offline, and local-cache only. A passport digest detects edits but is **not** a signature; a valid profile signature authenticates the signing key (and only `trusted_key` means the key is in *your* local list), never the truth of the claims.
- Bypass DRM/anti-cheat or modify macOS security protections.

## Repo structure

See `docs/architecture/ARCHITECTURE.md` for the full architecture and `docs/architecture/DATA_MODEL.md` for entities and SQLite tables.

- `crates/nova-benchmark` — frame-time CSV analysis
- `crates/nova-core` — Rust core binary, IPC routing and SQLite persistence. Domain handlers live in `src/autolab.rs`, `src/adaptive.rs`, `src/launch_handlers.rs` and `src/benchmark_handlers.rs`.
- `crates/nova-hardware`, `nova-game-dna`, `nova-game-intelligence`, `nova-runtime`, `nova-compatibility`, `nova-security`, `nova-ipc`
- `crates/nova-performance`, `nova-autolab`, `nova-adaptive` — Phase 4/5 models, aggregation, experiments, autopilot
- `crates/nova-failure-intelligence`, `nova-shader-intelligence`, `nova-ai` — Phase 6 rule catalogs, diagnosis, provider trait + deterministic explainer + optional loopback-only local LLM provider
- `crates/nova-network` — Phase 7 pure offline library: sealed passports, Ed25519 community profiles, trust evaluation; plus `nova-network-sign` developer signing/verification CLI
- `apps/macos/NovaPlayApp` — SwiftUI macOS app (SwiftPM)
- `scripts/verify_autolab_e2e.py` — isolated-DB end-to-end verification for AutoLab + Autopilot
- `scripts/verify_intelligence_e2e.py` — isolated-DB end-to-end verification for the Intelligence Layer (including a loopback mock local LLM)
- `scripts/verify_network_e2e.py` — isolated-DB end-to-end verification for the Compatibility Network (passports, profiles, signatures, trust list)
- `docs/` — audit, PRD, architecture, data model, security, roadmap, ADRs

## Prerequisites

- macOS 14+ on Apple Silicon (Intel support planned/architected, not primary target)
- Xcode 26+ / Swift 6 toolchain
- Rust toolchain (`cargo`, `rustc`) — install via https://rustup.rs

## Build & test (core)

```bash
cd nova-play
PATH="$HOME/.cargo/bin:$PATH" cargo test --workspace
PATH="$HOME/.cargo/bin:$PATH" cargo build -p nova-core -p nova-network
python3 scripts/verify_autolab_e2e.py
python3 scripts/verify_intelligence_e2e.py
python3 scripts/verify_network_e2e.py
```

The E2E scripts use an isolated temporary SQLite DB (`NOVA_E2E_DB` to override) and run each IPC call in a separate `nova-core` process, matching how the app uses the core. `verify_intelligence_e2e.py` also starts a mock loopback LLM server (in-process, random local port) to test the optional local LLM path end to end without any external model or network.

## Build & run (macOS app)

```bash
cd apps/macos/NovaPlayApp
swift build
swift test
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

### Optional local LLM (free, private, disabled by default)

The default Intelligence provider is deterministic (`local-evidence`) and needs nothing. If you want an LLM, run a free open-weight model **on this Mac** with e.g. [Ollama](https://ollama.com), LM Studio, or `llama.cpp` server (`llama-server`) and point NOVA at it with environment variables — no cloud account, API key, or internet access is needed:

```bash
# Example: Ollama with a small open model
ollama pull llama3.2:3b
export NOVA_LLM_MODEL=llama3.2:3b
# Optional: NOVA_LLM_API=ollama (default) | openai (LM Studio / llama.cpp /v1)
# Optional: NOVA_LLM_BASE_URL=http://127.0.0.1:11434  (default for ollama)
#           http://127.0.0.1:1234/v1 (default for openai-compatible)
# Optional: NOVA_LLM_API_KEY=...   (only if your local server requires one)
# Optional: NOVA_LLM_TIMEOUT_SECS=60 (clamped to 5–300)

cd apps/macos/NovaPlayApp && NOVA_CORE_PATH=../../../target/debug/nova-core swift run
```

The app passes its environment to `nova-core`. Policy for `local-llm`:

- The base URL must be plain `http://` with an explicit loopback host (`127.0.0.1`, `localhost`, or `[::1]`). No userinfo, query, `https`, or non-loopback host — invalid config disables the provider and explains why in `intelligence.providers`.
- Only the already-gathered evidence items (bounded text, framed as untrusted data) are sent to the local server, with a strict "JSON only, cite evidence IDs" prompt.
- Response size (512 KiB) and timeout are bounded; providers do one request, non-streaming.
- The model's output must parse as JSON, every claim must cite an existing evidence ID, lengths are clamped, honest limitations are appended (local loopback model, can be wrong, not an execution test), and the result passes the same `validate_explanation` policy as the deterministic provider. Failures map to `PROVIDER_UNAVAILABLE` / `POLICY_VIOLATION`; invalid explanations are never persisted.

Remote/cloud LLM providers are not implemented and are refused by design.

### Compatibility Network: passports and signing

In the app's **Network** page you can:

- **Export Passport** from a stored diagnostic report that is linked to a scanned game (the game fingerprint is required). The JSON file carries the game identity, optional exporter-host summary, the stored diagnostic (status/verdict/confidence/recommendations/blockers/warnings/evidence/`execution_tested`), provenance, and a canonical SHA-256 `integrity.digest`. The export is cached locally with `origin=export`.
- **Import Passport** from a JSON file. The digest is verified first (any edit or extra field → `INTEGRITY_MISMATCH`; invalid shape → `INVALID_FORMAT`), then the passport is cached with `origin=import`. Passports are integrity-sealed, **not signed**.
- **Import Community Profile** (`nova.community_profile`). Unsigned → `unverified`. Signed with Ed25519 → `signature_verified`; if its key is in your **Trusted Keys** list → `trusted_key`. Tampered/invalid signatures → `INVALID_SIGNATURE` and are not cached. Signatures authenticate the key, not the truth of the claims.
- **Trusted Keys**: paste a 64-hex Ed25519 public key (optional label). Adding/removing a key immediately re-evaluates cached profiles. Keys are stored only in your local SQLite DB.

Community profiles are signed **out of band** with the developer CLI; the app and `nova-core` never see private keys:

```bash
# Create a signing key (keep private_key_seed_hex secret; share only public_key_hex)
./target/debug/nova-network-sign keygen

# Sign a profile JSON (input must be a valid unsigned nova.community_profile)
NOVA_PROFILE_SIGNING_KEY=<private_key_seed_hex> \
  ./target/debug/nova-network-sign sign profile.json profile.signed.json

# Verify locally (prints signature_status / trust_level)
./target/debug/nova-network-sign verify profile.signed.json --trusted-key <public_key_hex>
```

Schema and trust model are documented in `docs/architecture/DATA_MODEL.md`, `docs/architecture/SECURITY.md`, and `docs/adr/0006-compatibility-network.md`.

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
- `docs/adr/0005-optional-local-llm.md`
- `docs/adr/0006-compatibility-network.md`

## Principles

Local-first. Privacy-first. Evidence-driven. Hardware-aware. Reversible. Secure-by-design. Observable. Reproducible.

## License

MIT. See [LICENSE](LICENSE).
