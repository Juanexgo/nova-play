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
5. **Future network/downloads** — untrusted; require HTTPS, checksum, signature/manifest verification.
6. **AI providers** — untrusted for actions and for claims; only evidence supplied by `nova-core` is visible to them, and outputs pass through an evidence policy validator. In this phase only a deterministic local template provider exists (no LLM, no network).

## MVP controls

- **Scanning scope**: only user-selected roots; path canonicalization; reject traversal outside selected root for report references.
- **Bounded reads**: PE header/string scanning uses max byte limits; no full-file reads for huge binaries unless needed.
- **No shell**: use `std::process::Command` with arg vectors; no `sh -c`.
- **SQLite**: parameterized queries only.
- **IPC**: strict JSON schema validation; unknown methods rejected; size limits.
- **Logging**: no secrets; paths logged only when needed for local diagnostics; user can open log location.
- **Audit log**: records scans, runtime discovery, report generation, autolab/autopilot mutations, and intelligence classification/diagnosis/explanation calls.
- **AI explanation policy (Phase 6)**: `intelligence.explain` accepts only evidence gathered from stored/inline artifacts (compatibility report, failure classification, shader diagnosis, stored benchmark result) plus bounded caller-supplied evidence (≤64 items, unique IDs, non-empty source/text, text ≤2000 chars). `validate_explanation` rejects any output that has no claims, any claim without an evidence reference, any reference to nonexistent evidence, or any network-using output (`uses_network: true`). The only registered provider (`local-evidence`) is deterministic, cites evidence IDs, cannot add facts, and has no network or tool access. Unknown providers return `UNKNOWN_PROVIDER`; policy failures return `POLICY_VIOLATION`. Anti-cheat and DRM are never bypassed; explanations restate that constraint when anti-cheat evidence is present.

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
- Modifying global macOS settings to "optimize" games.
