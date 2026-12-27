# Security Model — NOVA PLAY (MVP)

## Principles
- Least privilege; run as normal user.
- No system protection disablement (SIP/Gatekeeper remain intact).
- No DRM/anti-cheat bypass.
- No arbitrary command execution from untrusted input (including future AI output).
- User consent for folder access and any future runtime installation.
- Reversible actions; audit logging.

## Trust boundaries

1. **SwiftUI app** — trusted UI, but must treat core responses as data.
2. **Rust core** — trusted local engine; validates all inputs.
3. **Filesystem** — untrusted content (game files may be malformed/malicious). All parsing is bounded and defensive.
4. **External processes** — only fixed-command invocations (`sysctl`, `sw_vers`, `system_profiler`, `df`, `ps`/etc.) with no user-controlled arguments; paths never interpolated into shells.
5. **Future downloads / network** — untrusted; require HTTPS, checksum, signature/manifest verification. Today there is no remote network client.
6. **AI providers** — untrusted for actions and for claims; only evidence supplied by `nova-core` is visible to them, and outputs pass through an evidence policy validator. `local-evidence` is deterministic and offline. The optional `local-llm` provider is egress-restricted to a user-run model server on literal loopback (`127.0.0.1`, `localhost`, `[::1]`) over plain `http://`; no remote/cloud hosts, HTTPS, userinfo, or query strings are accepted. Model output is untrusted text parsed as strict JSON, validated, and never executed.
7. **Imported exchange files (Compatibility Network)** — untrusted. Passports and community profiles are JSON objects received as files; parsing is bounded and defensive (app enforces ≤2 MB file size; core enforces field limits, list caps, char limits). A passport digest is an integrity check, not authenticity; a profile signature authenticates the signing key only.

## MVP controls

- **Scanning scope**: only user-selected roots; path canonicalization; reject traversal outside selected root for report references.
- **Bounded reads**: PE header/string scanning uses max byte limits; no full-file reads for huge binaries unless needed.
- **No shell**: use `std::process::Command` with arg vectors; no `sh -c`.
- **SQLite**: parameterized queries only.
- **IPC**: strict JSON schema validation; unknown methods rejected; size limits.
- **Logging**: no secrets; paths logged only when needed for local diagnostics; user can open log location.
- **Audit log**: records scans, runtime discovery, report generation, autolab/autopilot mutations, intelligence classification/diagnosis/explanation calls, and network export/import/delete/trust mutations.
- **AI explanation policy (Phase 6)**: `intelligence.explain` accepts only evidence gathered from stored/inline artifacts (compatibility report, failure classification, shader diagnosis, stored benchmark result) plus bounded caller-supplied evidence (≤64 items, unique IDs, non-empty source/text, text ≤2000 chars). `validate_explanation` rejects any output that has no claims, any claim without an evidence reference, any reference to nonexistent evidence, or any network-using output (`uses_network: true`). `local-evidence` is deterministic, cites evidence IDs, cannot add facts, and has no network or tool access. Unknown providers return `UNKNOWN_PROVIDER`; policy failures return `POLICY_VIOLATION`. Anti-cheat and DRM are never bypassed; explanations restate that constraint when anti-cheat evidence is present.
- **Optional local LLM policy (Phase 6 extension)**: `local-llm` is disabled unless `NOVA_LLM_MODEL` is set. `NOVA_LLM_BASE_URL` (default `http://127.0.0.1:11434` for Ollama, `http://127.0.0.1:1234/v1` for openai-compatible) must parse as `http://` with a literal loopback host; userinfo, query strings, https, and remote hosts are refused (`POLICY_VIOLATION` on request; provider shown unavailable in metadata). Timeout is clamped to 5–300 s (default 60), response body capped at 512 KiB, one non-streaming POST per explanation. Only evidence items + constraints already gathered for the explanation are sent; the system prompt frames evidence as untrusted data and requires strict JSON citing evidence IDs. Output must parse as JSON, claims must cite existing evidence IDs (unknown refs → `POLICY_VIOLATION`), lengths are clamped, limitations disclose that a local loopback model produced the text and can be wrong, and the result passes `validate_explanation` and is persisted only if valid. Optional `NOVA_LLM_API_KEY` is only sent as a Bearer header to the loopback server and never logged. No tools/actions are offered to the model.
- **Compatibility Network integrity & signatures (Phase 7)**:
  - `nova-network` is pure and offline: no HTTP client, sockets, sync, or browsing; `nova-core` adds no file I/O for imports/exports (the app reads/writes user-chosen JSON files via macOS panels, with a 2 MB cap).
  - **Passports** are sealed with SHA-256 over canonical JSON (sorted keys) with the digest blanked. Import verifies the digest before anything else and rejects edits/extra fields with `INTEGRITY_MISMATCH` (`expected_digest`/`computed_digest` in details) without caching. Passports are **not signed**: the digest detects accidental or casual modification, not malicious replacement; import responses and UI say so explicitly. Imported diagnostics are the exporter's stored report and host info describes the exporter's Mac.
  - **Community profiles** are optional and untrusted. Unsigned → `unverified`. Ed25519 signatures (via `ed25519-dalek` 2, `verify_strict`) cover the canonical profile without the `signature` field; `key_id` must match SHA-256(public key)[..16]. Invalid algorithm/key/hex/id/signature → `INVALID_SIGNATURE`, rejected and never cached. Valid signature from a key not in the local list → `signature_verified` (explicitly not trusted); valid signature from a key in `trusted_keys` → `trusted_key`. Trust evaluation appends notes when `execution_tested=false` or evidence is empty; notes always state that signatures authenticate the signer, not the truth of claims, and that community profiles are not verified results for the user's Mac.
  - **Keys**: `trusted_keys` stores only public keys locally. Private keys/seeds are never sent over IPC, never stored in the app database, and never handled by the macOS app or `nova-core`; profile signing/verification tooling (`nova-network-sign`, dev CLI) runs out of band (seed from `NOVA_PROFILE_SIGNING_KEY` env or `--seed-file`; `keygen` reads `/dev/urandom`; input files capped at 512 KiB).
  - **No automatic sync**: no account, upload, download, telemetry, or automatic trust changes. Adding/removing a trusted key is an explicit user action that re-evaluates cached profiles and is audited (`network.*`). List sizes are bounded (passports 100, profiles 200, audit details carry ids/hashes only).

## Future controls (planned)
- Signed runtime manifests and checksum verification.
- Sandbox/entitlements for App Store distribution.
- Runtime process isolation profiles.
- Rollback snapshots for mutable config/prefix changes.
- **AI action policy engine (allowlist of actions, dry-run, confirmation for sensitive ops).** Note: the explanation output policy is already enforced for Phase 6; this item covers any future provider-driven *actions*.

## Explicitly forbidden
- Disabling SIP/Gatekeeper.
- Kernel extensions.
- Privileged helper without explicit design review.
- Executing AI-generated shell commands.
- Automatic download/install without consent and verification.
- Sending prompts/evidence to remote/cloud AI endpoints (only the user's own loopback model server is allowed).
- Handling private signing keys inside the app, IPC, or database.
- Automatic trust-on-first-use for community signing keys or automatic sync/upload of passports/profiles.
- Modifying global macOS settings to "optimize" games.

## Phase 8 safety notes
- Launch uses `std::process::Command` args (no shell). It validates the runtime executable is an existing executable file and the game is a scanned `.exe` path. It sets `WINEPREFIX` to a NOVA-managed per-game directory and signals the process group on stop/timeout/shutdown.
- Local LLM probing/generation is loopback-only (`127.0.0.1`/`localhost`/`::1`, plain HTTP). NOVA does not download models, does not start Ollama, and does not contact cloud endpoints.
- Frame-time analysis accepts local log text/CSV only; it computes stats and does not capture frames or execute games.
