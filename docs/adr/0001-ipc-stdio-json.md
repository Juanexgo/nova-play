# ADR 0001 — MVP IPC: Newline-delimited JSON over stdio

- Status: Accepted (MVP)
- Date: 2026-12-25

## Context
The SwiftUI macOS app needs to call the Rust core for hardware detection, scanning, DNA analysis, runtime discovery, and diagnostics. We need a simple, auditable, local-only IPC for the vertical slice.

## Decision
Use newline-delimited JSON request/response messages over the `nova-core` process stdio.

- App spawns `nova-core` as a child process.
- Requests/responses are one JSON object per line.
- Logs go to stderr.
- Methods are versioned (`version: "1.0"`).

## Consequences
**Positive:** zero network surface, easy debugging, easy tests, no permissions/entitlements complexity, works in developer builds.

**Negative:** single-client, no streaming multiplexing beyond sequential responses, process lifecycle tied to app.

## Upgrade path
Move to Unix domain socket or XPC for multi-client, streaming events, isolation, and production hardening. Keep the same message schema.
