# MVP Definition — NOVA PLAY (Vertical Slice 1)

## MVP goal
A functional macOS app that analyzes a Windows game on the local Mac and generates a technical, evidence-based compatibility diagnostic report. No fake data.

## User story
As a macOS user, I can point NOVA PLAY at a folder containing a Windows game, see my Mac's real hardware profile, see detected runtimes, inspect the game's technical DNA, and get a compatibility diagnostic report with confidence and limitations.

## In scope
- SwiftUI macOS app with navigation (Home, Library, Game Intelligence, Runtimes, Report/Compatibility, Settings).
- Rust `nova-core` binary.
- JSON stdio IPC.
- Real hardware detection.
- SQLite local DB.
- Folder scan for `.exe`.
- Game DNA initial (PE parse + hash + heuristics).
- Runtime discovery.
- Diagnostic report generation (rule-based).
- Export report as JSON.

## Out of scope
- Launching games.
- Installing runtimes.
- Real FPS/frametime benchmarks.
- AI model integration.
- Community sync.
- Automatic system/game modifications.

## Acceptance criteria
1. `cargo test` passes for core crates.
2. `swift build` / Xcode build succeeds for macOS app.
3. App launches and displays real hardware values from the current Mac.
4. User can scan a folder and see discovered `.exe` files.
5. User can open a game and see Game DNA fields (arch, hash, imports/APIs detected, confidence).
6. Runtime discovery shows found/not found with checked paths.
7. Diagnostic report is generated and saved to SQLite; includes evidence, confidence, and "execution not tested" warning.
8. No mock values presented as measured performance.

## Risks accepted in MVP
- Runtime discovery may miss uncommon installations.
- Heuristics may misclassify engine/API; confidence labels mitigate.
- No execution validation means compatibility status is diagnostic, not verified.
