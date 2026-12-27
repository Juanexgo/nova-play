# ADR 0003 — AutoLab and Performance Autopilot: evidence-only data, DB-backed state, reversible records

- Status: Accepted
- Date: 2026-12-26
- Context: Phase 4 (AutoLab) and Phase 5 (Performance Autopilot)

## Context

NOVA PLAY needs benchmark experiments (A/B comparisons across runtime/graphics configurations) and adaptive optimization proposals without violating its principles: no fabricated measurements, local-first persistence, reversibility, observability, and security-by-design. Each `nova-core` IPC call is a separate process invocation, so no state can live in memory between requests. This machine currently has zero compatible runtimes installed, so NOVA cannot execute games or capture FPS itself.

## Decisions

1. **All AutoLab/Autopilot state lives in SQLite**, not in process memory. Tables added in migration version 2: `experiments`, `experiment_configurations`, `benchmark_results`, `ab_comparisons`, `optimization_records`, `optimization_proposals`. JSON payload columns keep models extensible; key fields are denormalized for queries. Denormalized status columns store the enum variant name without JSON quotes (`Draft`, `Running`, `Completed`, `Applied`, `Validated`, `Reverted`).

2. **Experiments enforce an explicit state machine** in `nova-core`: configurations can only be added in `Draft`; results can only be added in `Running`; `Completed` requires at least one stored result. Starting without configurations is rejected. Unknown IDs return `NOT_FOUND`; invalid transitions return `INVALID_STATE`.

3. **Benchmark results must contain measured data.** `add_result` aggregates snapshots (average FPS, 1% / 0.1% lows as snapshot percentiles, avg frame time, P99, max memory, avg CPU, stutters where avg frame time > 50 ms) and rejects payloads with neither `fps_average` nor `frame_time_avg_ms`. In this phase measurements are supplied as imported JSON from external tools; the import UI is explicit and does not generate data. A built-in runner/frame-time capture is future work and requires a runnable game/runtime.

4. **A/B comparison logic lives in `nova-autolab::ExperimentEngine`** and is reused by `nova-core`. It requires both results to be completed and both configuration IDs to belong to the experiment. Deltas are `(B - A) / A * 100`; the winner is the higher average FPS (within 0.5 FPS is a tie); confidence is `medium` only when both results have ≥10 snapshots, else `low`.

5. **Autopilot is deterministic and record-only.** `nova-adaptive::PerformanceAutopilot` generates proposals from compatibility warnings/blockers + a baseline result (low memory, anti-cheat guard, low FPS, stutters, battery). Proposals are policy-checked (must be applicable; high-risk + low-confidence rejected). Applying never modifies system or game settings in this phase; it creates an `OptimizationRecord`. Reverting restores the record state, not external configuration.

6. **No fabricated improvement numbers.** `validate_optimization` requires a completed post-change result and computes `(post_fps - baseline_fps) / baseline_fps * 100` only when the baseline result ID resolves to a stored `benchmark_results` row. If the baseline is missing, `improvement_delta_percent` stays `null` and the record notes that the delta was not computed.

7. **Pending proposals are the latest analysis batch.** `analyze_and_propose` atomically replaces `optimization_proposals` with the new batch. `pending_proposals` returns rows from that batch with no matching `optimization_records` row. Reverting a record does not make its proposal pending again, preventing an apply/revert loop. Re-applying a proposal with an active (`Applied`/`Validated`) record is rejected with `INVALID_STATE`.

8. **Every mutating handler writes `audit_log`** (create/start/complete experiment, add configuration/result, compare A/B, analyze/apply/validate/revert optimization).

9. **Permissive IPC payloads, strict invariants.** IPC-facing Rust structs apply `#[serde(default)]` to optional/defaulted fields so partial payloads decode cleanly, while safety-critical defaults are conservative (`applicable=false`, `risk_level=high`, `confidence=low` for proposals; mutation is rejected unless explicitly applicable).

## Consequences

- Positive: the SwiftUI app and CLI tests can call methods in any process; restarting the core loses nothing; destructive actions are recorded and reversible; missing baselines can never masquerade as measured improvements.
- Trade-off: an in-app benchmark runner is still absent; users must bring measured results. Pending proposals are scoped to the latest analysis call, not per game.
- Tests: unit tests in `nova-performance`, `nova-autolab`, `nova-adaptive`, and `nova-core` (in-memory SQLite handlers) plus `scripts/verify_autolab_e2e.py` (isolated temp DB, separate process per call) cover lifecycle, state guards, A/B math, real baseline delta (+20%), missing baseline (`null`), revert, and pending proposals.
