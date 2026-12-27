# ADR 0007 — Controlled Launch and Real Process Monitoring (M9)

- Status: Accepted (Phase 8 / v0.5.0)
- Date: 2026-12-26

## Context
NOVA needed to move beyond "not execution-tested" without violating safety/licensing constraints. Users may have a Wine/CrossOver/GPTK runtime installed locally, but NOVA must not bundle/download runtimes, must not run shell commands, and must not fabricate results.

## Decision
- Add `launch.start|stop|status|list` IPC methods in `nova-core`.
- `nova-runtime::launch` validates a user-selected absolute runtime executable and a scanned `.exe` game path, creates a per-game prefix (`~/Library/Application Support/NovaPlay/prefixes/<game_id>` or `NOVA_PREFIX_ROOT`), and spawns the runtime directly with `Command` args (no shell).
- The launch sets `WINEPREFIX` and `NOVA_LAUNCH_ID`; it does not override arbitrary backend env vars implicitly.
- Monitor thread samples process-tree CPU/RSS via `ps` (best-effort), captures stdout/stderr tails (64 KiB), records exit code/signal/duration/samples, and persists the final row in SQLite.
- Stop/timeout sends SIGTERM to the process group, then SIGKILL after a grace period. Core shutdown requests stop for active launches.
- E2E tests use mock runtime scripts (real behavior, no real Wine dependency).

## Consequences
- Provides real, auditable launch/monitor evidence on machines with a user-installed runtime.
- Does not prove game compatibility by itself; GPU frame capture and in-game hooks are not included.
- Real Wine/CrossOver/GPTK validation remains environment-dependent and is reported honestly.
