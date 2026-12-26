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
6. **Future AI providers** — untrusted for actions; outputs pass through policy/validation engine.

## MVP controls

- **Scanning scope**: only user-selected roots; path canonicalization; reject traversal outside selected root for report references.
- **Bounded reads**: PE header/string scanning uses max byte limits; no full-file reads for huge binaries unless needed.
- **No shell**: use `std::process::Command` with arg vectors; no `sh -c`.
- **SQLite**: parameterized queries only.
- **IPC**: strict JSON schema validation; unknown methods rejected; size limits.
- **Logging**: no secrets; paths logged only when needed for local diagnostics; user can open log location.
- **Audit log**: records scans, runtime discovery, report generation, and future config changes.

## Future controls (planned)
- Signed runtime manifests and checksum verification.
- Sandbox/entitlements for App Store distribution.
- Runtime process isolation profiles.
- Rollback snapshots for mutable config/prefix changes.
- AI action policy engine (allowlist of actions, dry-run, confirmation for sensitive ops).

## Explicitly forbidden
- Disabling SIP/Gatekeeper.
- Kernel extensions.
- Privileged helper without explicit design review.
- Executing AI-generated shell commands.
- Automatic download/install without consent and verification.
- Modifying global macOS settings to "optimize" games.
