# ADR 0002 — Local storage: SQLite

- Status: Accepted (MVP)
- Date: 2026-12-25

## Context
NOVA PLAY needs local persistence for hardware snapshots, scanned games, Game DNA, runtime discoveries, and diagnostic reports.

## Decision
Use SQLite via `rusqlite` (bundled) stored at `~/Library/Application Support/NovaPlay/nova-play.db`.

## Consequences
**Positive:** local-first, zero external service, portable, queryable, transactional.

**Negative:** schema migrations must be managed carefully; large binary blobs should be avoided.

## Notes
MVP stores structured payloads as JSON columns plus denormalized key fields for filtering.
