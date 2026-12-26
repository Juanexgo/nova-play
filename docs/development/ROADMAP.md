# Technical Roadmap — NOVA PLAY

## Phase 0 — Research & Architecture (this pass)
- [x] Workspace audit
- [x] PRD, architecture, data model, security model
- [x] MVP scope defined
- [ ] ADRs for key decisions (IPC transport, storage, PE parsing strategy)
- [ ] License audit for Wine/GPTK/CrossOver integration boundaries

## Phase 1 — NOVA Foundation (MVP target)
- [x] Monorepo structure
- [ ] SwiftUI macOS app shell (buildable)
- [ ] Rust core process (buildable)
- [ ] JSON stdio IPC (real)
- [ ] Hardware detection (real)
- [ ] SQLite storage + migrations
- [ ] Logging/config basics
- [ ] End-to-end: app shows real hardware profile

## Phase 2 — Game Intelligence (MVP target)
- [ ] Folder scan for `.exe`
- [ ] PE header parsing (PE32/PE32+)
- [ ] Initial Game DNA (hash, arch, imports, heuristics)
- [ ] Config file discovery
- [ ] Persist games + DNA
- [ ] UI: library + game detail

## Phase 3 — Runtime Orchestrator (discovery only in MVP)
- [ ] Detect Wine/CrossOver/GPTK/Whisky paths
- [ ] Version/capability probing (best effort)
- [ ] UI: runtime manager
- [ ] Future: prefix/env/launch/process monitoring

## Phase 4 — AutoLab
- [ ] Experiment model and storage
- [ ] Real benchmark runner (future; requires runnable game)
- [ ] Frame-time capture integration
- [ ] A/B comparison reports

## Phase 5 — Performance Autopilot
- [ ] Bottleneck rules
- [ ] Optimization proposals with policy validation
- [ ] Apply/measure/rollback loop

## Phase 6 — Intelligence Layer
- [ ] Rule-based failure classification
- [ ] Shader issue catalog
- [ ] AI provider trait + local provider option
- [ ] AI explanations with evidence references

## Phase 7 — Compatibility Network
- [ ] Compatibility Passport export/import
- [ ] Optional signed community profiles
- [ ] Local cache and provenance

## Milestones

| Milestone | Definition of done | Status |
|---|---|---|
| M0 Docs | Audit + PRD + architecture + model + security + roadmap | In progress |
| M1 Core loop | Swift app talks to Rust core; real hardware shown | Planned |
| M2 Game analysis | Scan folder, produce Game DNA, persist | Planned |
| M3 Diagnostic | Generate compatibility passport draft with evidence | Planned |
| M4 Runtime aware | Detect runtimes and include in recommendation | Planned |
| M5 Tested launch | Launch one known-simple title with monitoring (post-MVP) | Future |
| M6 AutoLab real | Real benchmark comparison for one title | Future |
