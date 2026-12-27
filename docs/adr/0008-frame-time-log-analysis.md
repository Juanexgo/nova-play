# ADR 0008 — Real Frame-Time Log Analysis (M10 groundwork)

- Status: Accepted (Phase 8 / v0.5.0)
- Date: 2026-12-26

## Context
AutoLab/benchmarks required real measurements, but this environment cannot capture in-app GPU frames and no Wine runtime is installed. We still need a real, reproducible path for benchmark data.

## Decision
- Add `nova-benchmark` crate that parses real frame-time logs and computes deterministic statistics: frame count, duration, avg FPS, 1%/0.1% low FPS (mean FPS over slowest frame windows), avg/P99 frame time, min/max, stutter count (frame time > 2x median).
- Supported inputs: PresentMon CSV (`TimeInSeconds`, `msBetweenPresents`) and NOVA CSV (`frame_time_ms`[,`timestamp_ms`]).
- Add `benchmark.analyze_frame_log` IPC. It returns the analysis and a `suggested_result` payload suitable for `autolab.add_result`.
- UI can import a frame-time log for a running experiment; the resulting AutoLab record is marked as measured/imported (`frame_log:*`) with methodology text stating NOVA did not capture frames.

## Consequences
- Enables real benchmark ingestion without fake numbers.
- Not equivalent to in-process frame capture/HUD; capture integration remains future work.
- Malformed/too-small/non-numeric logs are rejected.
