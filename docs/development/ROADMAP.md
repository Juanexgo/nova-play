# Technical Roadmap — NOVA PLAY

## Phase 0 — Research & Architecture
- [x] Workspace audit
- [x] PRD, architecture, data model, security model
- [x] MVP scope defined
- [x] ADRs for key decisions (IPC transport, storage, AutoLab/Autopilot)
- [ ] License audit for Wine/GPTK/CrossOver integration boundaries (required before any bundling/integration; detection only today)

## Phase 1 — NOVA Foundation
- [x] Monorepo structure
- [x] SwiftUI macOS app shell (buildable)
- [x] Rust core process (buildable)
- [x] JSON stdio IPC (real, protocol 1.0)
- [x] Hardware detection (real)
- [x] SQLite storage + migrations
- [x] Logging/config basics
- [x] End-to-end: app shows real hardware profile

## Phase 2 — Game Intelligence
- [x] Folder scan for `.exe`
- [x] PE header parsing (PE32/PE32+) + import table parsing (bounded)
- [x] Initial Game DNA (hash, arch, imports, engine/API heuristics, launch hints)
- [x] Config file discovery
- [x] Persist games + DNA
- [x] UI: library + game detail

## Phase 3 — Runtime Orchestrator (discovery only)
- [x] Detect Wine/CrossOver/GPTK/Whisky paths
- [x] Version/capability probing (best effort) + declared graphics backends
- [x] UI: runtime manager
- [x] Diagnostics linked to `game_id`, export JSON, prior reports per game
- [ ] Future: prefix/env/launch/process monitoring (requires installed runtime + licenses verified)

## Phase 4 — AutoLab
- [x] Experiment model and storage (experiments, configurations, benchmark results, A/B comparisons)
- [x] Measured-result ingestion (import JSON with snapshots/metrics; rejects results without measured data)
- [x] A/B comparison reports (FPS, frame time, memory deltas, winner, confidence)
- [x] UI: experiments, configurations, imported results, A/B comparison
- [ ] Real benchmark runner (future; requires runnable game + runtime)
- [ ] Frame-time capture integration (future; external measured data only today)

## Phase 5 — Performance Autopilot
- [x] Deterministic bottleneck rules (memory pressure, low FPS, stutter/shader cache, battery, anti-cheat safety guard)
- [x] Optimization proposals with policy validation (applicability + high-risk/low-confidence rejection)
- [x] Apply / validate / revert record loop (DB-backed, audited)
- [x] Validation computes a real FPS delta only against a stored baseline result; never fabricates a delta
- [x] UI: analyze from saved report + stored baseline, apply, validate with imported post-change result, revert
- [ ] Automatic system/game modifications (explicitly out of scope for now; records only)

## Phase 6 — Intelligence Layer
- [x] Rule-based failure classification (`nova-failure-intelligence`: 20 ordered rules, evidence excerpts, one best match per category, `Unknown` when nothing matches; DB-backed `intelligence.classify_failure` / `list_failures`; UI tab)
- [x] Shader issue catalog (`nova-shader-intelligence`: 8 static catalog entries; diagnosis requires ≥1 matched symptom; context-only entries are `context_candidates`; candidate mitigations explicitly unverified and never auto-applied; DB-backed `intelligence.diagnose_shader` / `list_shader_diagnoses`)
- [x] AI provider trait + local provider option (`nova-ai`: `ExplanationProvider` trait, `ProviderRegistry`, request/output validation; only `local-evidence` registered — deterministic templates, no LLM, no network)
- [x] AI explanations with evidence references (every claim cites ≥1 existing evidence ID; `intelligence.explain` gathers evidence from report/failure/shader/benchmark/extra items, applies output policy, persists + audits; UI Explain tab)
- [ ] Remote or LLM-backed providers (not implemented; output policy requires evidence references and `validate_explanation` rejects `uses_network` output in this phase)

## Phase 7 — Compatibility Network
- [ ] Compatibility Passport export/import
- [ ] Optional signed community profiles
- [ ] Local cache and provenance

## Milestones

| Milestone | Definition of done | Status |
|---|---|---|
| M0 Docs | Audit + PRD + architecture + model + security + roadmap + ADRs | Done |
| M1 Core loop | Swift app talks to Rust core; real hardware shown | Done |
| M2 Game analysis | Scan folder, produce Game DNA, persist | Done |
| M3 Diagnostic | Generate compatibility passport draft with evidence | Done |
| M4 Runtime aware | Detect runtimes and include in recommendation | Done |
| M5 AutoLab core | Persisted experiments, measured results, A/B comparisons (verified E2E) | Done |
| M6 Autopilot core | Rule-based proposals, apply/validate/revert records with real baseline delta or honest null | Done |
| M7 Intelligence layer | Rule-based failure classification, shader catalog diagnosis, and local evidence-bound explanations with cited evidence IDs (no LLM/network) | Done |
| M8 Tested launch | Launch one known-simple title with monitoring | Future |
| M9 AutoLab real | Real in-app benchmark runner + frame-time capture for one title | Future |
