# Runtime License Audit (Phase 8 / M9)

**Date:** 2026-12-26  
**Status:** documentation-only audit. No runtime was downloaded, bundled, or installed by NOVA during this audit.

## Rule

NOVA PLAY does **not** bundle, download, install, or redistribute Wine/CrossOver/GPTK/DXMT components. Users install runtimes themselves under the runtime's own license. Before any deeper integration, the license and redistribution boundary must be verified.

## Findings (web-verified)

| Component | License (upstream / observed) | Redistribution / use boundary | NOVA decision |
|---|---|---|---|
| Wine (WineHQ) | LGPL-2.1-or-later (some files LGPL-2.1). Source: WineHQ license docs / COPYING. | Redistributable only with LGPL compliance (license notices, source offer/corresponding source obligations for distributed binaries). | **Detect only.** Do not bundle. If a future build is ever shipped, it must ship LGPL notices + source-offer compliance. |
| macOS Wine builds (e.g. Gcenx/Homebrew casks) | Wine is LGPL; packaging scripts are separate (often GPL in Gcenx repos). Homebrew casks may be disabled by Gatekeeper policy. | Packaging is third-party; binaries carry Wine's LGPL obligations. Disabled/unmaintained casks are not a supported install path. | **Detect only.** Show path/version; no auto-install. |
| CrossOver (CodeWeavers) | Proprietary commercial EULA. Bundled Wine components remain LGPL-2.1-or-later. | Not redistributable by NOVA. Requires a valid per-user CodeWeavers license. | **Detect only.** Never bundle or download. |
| Apple Game Porting Toolkit (GPTK) | Apple toolkit license (proprietary, esp. D3DMetal.framework; evaluation/development terms). Apple repo resources are Apache-2.0 but D3DMetal/framework is governed by Apple license. | Not redistributable by NOVA. Apple license limits use/distribution (non-commercial redistribution limits; follow current Apple terms). User downloads from Apple. | **Detect only.** Never bundle D3DMetal or Apple frameworks. |
| DXMT (macOS Metal translation) | 3D contributors: MIT (early) / code relicensed to LGPL-2.1+ from v0.80 onward (per project README history). Verify exact commit/tag before shipping. | LGPL-2.1+ requires compliance if distributing binaries. | **Do not bundle.** For future experiments, pin a commit and keep LGPL notices/source offer. |
| DXVK | Zlib/libpng-style license. | Permissive; still keep license notice. | Can be referenced as compatible backend metadata; do not bundle binaries. |
| MoltenVK / Vulkan portability | Apache-2.0 (Khronos/MoltenVK). | Permissive with notice. | Metadata only; no bundling. |
| Whisky | MIT app code; bundles Wine (LGPL) and may depend on Apple D3DMetal (proprietary). Project unmaintained (Homebrew cask disabled). | Do not redistribute D3DMetal. Unmaintained upstream is a support risk. | **Detect only.** Warn as unmaintained; never bundle. |
| winetricks | LGPL-2.1-or-later. | Script redistribution requires LGPL terms. | Do not bundle; may be referenced as user-managed tool. |

## Practical consequences for NOVA

- Runtime discovery (`nova-runtime`) reports `license` and `redistribution` metadata for detected runtimes.
- Launch (`launch.start`) executes only a **user-selected local executable** with explicit args and a NOVA-owned prefix; it never downloads/installs runtimes.
- The UI must show license/redistribution notes before users treat a detected runtime as "supported".
- Real integration tests that need Wine/GPTK must be run by a user who has installed a licensed runtime; NOVA CI/E2E uses mock runtime scripts.

## Sources checked (public)

- WineHQ license: https://www.winehq.org/license
- Wine copying in source: https://source.winehq.org/git/wine.git/blob/HEAD:/COPYING.LIB
- CodeWeavers CrossOver EULA: https://www.codeweavers.com/eula
- Apple Game Porting Toolkit repo/licence terms: https://github.com/apple/homebrew-apple (and Apple developer GPTK download terms)
- DXMT: https://github.com/3Shain/dxmt
- DXVK: https://github.com/doitsujin/dxvk/blob/master/LICENSE
- MoltenVK: https://github.com/KhronosGroup/MoltenVK/blob/main/LICENSE
- Whisky: https://github.com/Whisky-App/Whisky
