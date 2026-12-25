# Changelog

## In VIctory Suspect v1.0, after the first internal 1.0.0 - 2026-12-17

The rest of what changed since then (F9, F10, memory, reads, shader preparation) is in `CHANGELOG.md` at the root.

### Added
- `victory-suspect.exe nvprofile --check` says whether NVIDIA's driver profile has the shader heap setting. It only
  reads. Exit code 0 set, 4 not set, 1 not read, 3 no NVIDIA driver settings here.
- The F10 and F9 texts of Reflex 2 Frame Warp name each reason it waits for, in English and Spanish.

### Changed
- Reflex 2 Frame Warp is VODKA v0.7.6's, with tomk134's camera prediction (credits in `NOTICE.md`). It stays off by
  default and still needs NVIDIA's `nvngx_latewarp.dll`, which is not included.
- With Frame Warp on, it also runs with DLSS Frame Generation, but only when the driver had the shader heap setting at
  the start of the game. Without it the two together are reported to lose the device (not measured here).
  `SUSPECT_FRAME_WARP_WITH_FG=1` runs them anyway and `0` never does.

## First internal 1.0.0, NVIDIA Edition - 2026-12-17 (not published)

Developed by Suspect. Based on the VIctory Bogdy V2.5.0 engine.

### Added
- An interface of its own in green and black: F10 menu, F9 performance panel, shader preparation, notices and the
  text dialog, complete in English and Spanish. The game's own interface is not changed.
- VRAM guard for NVIDIA cards (`SUSPECT_NV_VRAM_GUARD`): the kept mip memory follows the card's budget.
- Presented pictures per second in the log, and a file with every frame's time (`SUSPECT_FRAME_TIMES`).
- NVIDIA work that is off until it is measured: pooled list constants on the card, a core for the main thread, upload
  heaps refilled in the background, a fed heap queue per writer, decode worker pauses, empty draws not translated.
- Tests of DLSS, DLAA and Reflex on the card that need no game.

### Changed
- NVIDIA cards only. On a PC without one the engine stops and says why.
- A folder, program name, cache and settings of its own; nothing of a VIctory Bogdy installation is used.
- `default-settings.ini` is made from the engine's own table of settings.

### Removed
- What only AMD cards used: Anti-Lag 2, the Radeon paths and driver work-arounds, the second set of replacement
  shaders, the vendor choice and the FSR version rows. FSR stays as the upscaler of NVIDIA cards without DLSS and for
  frame generation on RTX 20 and 30. Ryzen processors work as before.

### Fixed
- The per-writer upload arenas (`SUSPECT_NV_FEED_QUEUES`) were made at 16 MiB instead of 4.

Figures are in `TEST_RESULTS.md`, at the root.

# Changelog of VIctory Bogdy, the base

All notable changes to VIctory Bogdy. Credits for the programs this one is based on, and for every piece of
ported code, are in [NOTICE.md](NOTICE.md); their own history stays in their repositories and in this
repository's Git history.

## [2.2.0] - 2026-12-13

### Added
- AMD FidelityFX frame generation through a swap chain proxy (`SUSPECT_FSR_FG_PROXY`), with its generated pictures
  counted in the performance overlay.
- Selective AMD pipeline startup that reuses the cached draw history.
- Engine Discord Rich Presence with its F10 row, and an option to skip the boot video (`VICTORY_SKIP_INTRO`).
- Ray tracing choice from the launcher accepted by the PLAY and PREPARE scripts.

### Changed
- Performance ports from other GPL-3.0 projects (listed in NOTICE.md) for pipeline waits, streaming and uploads.
- Source comments credit ported code through NOTICE.md; old alternative environment variable names were removed
  (only the `SUSPECT_*` names are read).
- The source tree no longer carries the inherited launcher, Linux scripts, installer and mirror scripts; CI runs
  the Windows `cargo test` suite.
