# Verified test record

## 2026-12-20 · DRED report: marker texts of lists outside the failed submission (#342; branch `claude/dred-inflight-markers` on d9710a5, no GPU, no game)

Purpose: in #342's crash-3, -5 and -6 (RX 7700 XT, `BOGDY_D3D12_DRED=1`) the removal is found while checking relay fences, so `Host::removal_data` gets no lists (`runs` is empty). It printed "no marker" for every command of the list the card stopped in, although the breadcrumb history shows a `SetMarker` before each command: they are the title's draws and dispatches, and their program texts were lost. Analysis of the three logs: it is the same list in all three (64-68 compute pipelines, ending with `e07a678d3f79d4cd` CS_IrradianceCache_RegisterAllocationRequests, matched by the command counts of the lists after it). It stops at command 125 or 126 of 280/268, among ExecuteIndirect and Dispatch commands between the same two barriers. Change: with DRED on, each host list's notes are also kept by its D3D12 list (weak entries), and the report reads them for a stopped list that is not in `runs`.

Checks, WSL2 Ubuntu, Rust 1.98.1: `cargo check --locked -p bogdy-gpu --tests --target x86_64-pc-windows-gnu` passed, with D3D12MA's C++ replaced by empty objects (type check only, as MinGW does not compile it; one existing warning, `staging.rs` `arena_bytes`). The new test `should_name_the_programs_of_a_list_outside_the_failed_submission` cannot run there (Windows binary, no Wine): `keep_notes_of`, `notes_of`, `markers_of`, `fault_in` and `in_flight` were copied unchanged into a scratch crate with a stub `op_text`, and the test passed (1). Not done: an MSVC build, the `bogdy-gpu` suite, a device removal on hardware to see the report name the program.
## 2026-12-20 · `BOGDY_INDIRECT_SPLIT_V30` (V3.0 hangs #323, #342; commit 4aa7cb5 on d9710a5, no GPU, no game)

Purpose: give testers a way to run the three indirect dispatches V3.0 splits in parts as V2.7 ran them. Evidence read from the reports: #342 (RX 7700 XT, driver 32.0.32029.2010, three runtime logs) and the #323 comment of an RX 6900 XT (driver 32.0.21045.29003, three runs) both log `indirect: program 731a39171b568298 may pass 65,535 groups in x; it runs in parts` 0.3 to 0.9 s before the device is lost; the two #342 logs with DRED breadcrumbs stop at command 125 of 280 of one list, an `ExecuteIndirect`; `731a39171b568298` is in the submission in flight. The split line is logged once, when the world is first drawn, so it may coincide with the hang without causing it.

Checks, WSL2 Ubuntu, Rust 1.98.1: `cargo test --locked -p bogdy-contract` passed (5). `bogdy-gpu` does not build for `x86_64-pc-windows-gnu` there (MinGW fails to compile D3D12MA against the Agility headers: `ID3D12DeviceConfiguration::GetDesc()`), so its tests were not run; instead `Bound`, `OVER`, `BOUNDED`, `SPLIT_V30`, `split_v30_asked` and `bounded_with` were copied unchanged into a scratch crate with `should_split_in_parts_when_scattering_or_trail_passes_exceed_65535_groups` and the new `split_v30_off_runs_only_the_v30_programs_as_made`: 2 passed. Not done: an MSVC build, the `bogdy-gpu` suite, any run on an AMD card with the switch set.
## 2026-12-20 · Shader digest tables (branch `claude/shader-digests` from d9710a5, working tree)

Purpose: an update keeps the cached translations whose output did not change (`shader_cache.rs`: earlier builds in
`shader-builds.txt`, digest tables in `shader-digests\*.vsd`, `prepare-shaders --digests`, `PACKAGE_AMD.ps1
-ShaderDigests`). New unit tests in `shader_cache.rs`: `an_update_keeps_earlier_entries_only_with_the_same_output`,
`the_list_of_builds_keeps_the_newest_first`, `digest_tables_round_trip_and_reject_other_builds`.

Commands and results on the Windows 11 host (rustc 1.98.1, `CARGO_TARGET_DIR` of its own, no `victory-amd` running):

- `cargo test --locked -p bogdy-pipeline`: 8 passed, 0 failed.
- `cargo test --locked -p bogdy-gpu --lib shader_cache`: 15 passed, 0 failed (the 3 new tests included).
- `cargo check --locked -p bogdy --tests` and `cargo check --locked -p bogdy-gpu`: compile. The first run warned that
  `ShaderCache::cached` was now used only by tests; it is now `#[cfg(test)]` and the warning is gone. The four other
  warnings (`core3/lifetime.rs`, `fgmulti.rs`, `host/listfence.rs`, `staging.rs`) are not from this change.
- `rustfmt --edition 2024 --config-path rustfmt.toml` over the changed Rust files, compared with the same run over
  d9710a5: no new difference in the changed lines (the files already differed from rustfmt elsewhere).

Earlier attempt: `cargo check --target x86_64-pc-windows-msvc` in WSL Ubuntu stopped in the C/C++ build scripts
(`rpc.h` and `lib.exe` missing; no MSVC SDK there), so the checks above ran on the host.

Not done: no digest table has been made from the game's shaders, `prepare-shaders --digests` and `PACKAGE_AMD.ps1
-ShaderDigests` have not been run, the game was not started, and no update between two builds has been measured. The
unit tests use a temporary cache with made-up entries. Nothing here shows a shorter preparation yet.


## 2026-12-16 · Scripts round 2 (branch `feat/v26-fix2-scripts`, commit 5408aa9c, no GPU, no game)

Scripts and documents only; no Rust was compiled and `cargo test` was not run on this branch. Results of this run, all with exit code 0:

- `scripts\CHECK_GPU_VENDOR.ps1`: 22 simulated PCs, 0 failed (18 before this round). New rows: a virtual machine or a PC with only Microsoft Basic Render and a launcher request of AMD or NVIDIA now keeps that request (as V2.5.0); the same with no adapter listed; with no request it stays OTHER; Intel still exports INTEL and never gets the AMD block.
- `scripts\CHECK_LINUX_PARITY.ps1` (after `-Update` of the fingerprint, which did not change): 37 simulated PCs (play and prepare), 20 launcher keys, the same on Windows and Linux scripts (34 before; 3 new scenarios for an empty adapter list and Basic Render only). The Linux scripts run under Git Bash here, not on a Linux machine.
- `scripts\CHECK_SWITCHES.ps1` (no `-Update`): 20 launcher keys and 56 switches the scripts set all reach the engine.
- `scripts\CHECK_V26_CONTRACT.ps1`: 20 passed, 0 failed, including the 36 start-script cases against 10ad6aef, with the declared exception that Intel exports `BOGDY_GPU_VENDOR=INTEL`, and with no address of a forbidden host in the added lines.

Not run: the game, any real AMD 8 GB, NVIDIA or Intel card, a real Linux machine, `Build-V26Package.ps1` end to end (its new ZIP ban list and personal-string scan were exercised only on sample names and on the V2.5.0 ZIP, 0 hits). Nothing here measures FPS, VRAM or sound. Valid for that commit only.

## 2026-12-16 · V2.6 contract tests (no GPU, no game)

Based on 10ad6aef (V2.5.0) plus the new files of branch `feat/v26-contracts`: `scripts/CHECK_V26_CONTRACT.ps1`, `scripts/v26-vendor-table.txt`, the crate `crates/bogdy-contract`, `crates/bogdy-game/tests/settings_golden.rs` and the golden files in `tests/golden/`. No engine code was changed. Everything below reads source and scripts as text or runs the start scripts with simulated adapter lists; none of it starts the engine or the game.

The golden files were made from 10ad6aef itself (the scripts of that commit through `git archive`, the source of that commit through the tests): `tests/golden/env-defaults-10ad6aef.json` (36 cases: AMD 16 GB, AMD 8 GB, NVIDIA, Intel and a GeForce beside a Ryzen, play and prepare, Windows and Linux scripts, and two launcher-input variants), `tests/golden/settings-defaults-10ad6aef.txt` (151 settings, 2 frame-rate presets, 6 picture modes and the title sizes) and `tests/golden/engine-switches-v25.txt` (492 switches with their cache class at V2.5.0: 252 identity, 240 runtime-only). They are regenerated only on that commit (`-UpdateGolden`, `BOGDY_UPDATE_GOLDEN=1`).

Commands and results on the new branch (Windows 11, `CARGO_TARGET_DIR` of its own, no `victory-amd` running):

- `cargo test --offline -p bogdy-contract`: 5 passed, 0 failed (switch classes against `pipeline/manifest.rs`, vendor gating of new switches, golden classes, a parser self-check and a word-matching self-check). Under a second.
- `cargo test --offline -p bogdy-game --test settings_golden`: 1 passed. Changing one character of the golden file makes it fail with the first differing lines.
- `pwsh -File scripts\CHECK_V26_CONTRACT.ps1`: 20 passed, 0 failed, about 2.5 minutes (the 36 start-script simulations dominate; `-VerifyGolden` also rebuilds the baseline side and takes about twice as long). It includes `CHECK_SWITCHES.ps1` and the Windows/Linux parity run (31 simulated PCs, 20 launcher keys).

The same checks were run, read-only, also against the integration branch `feat/v26-engine` (50b216a0 and its working tree, with the AMD, NVIDIA, audio, fixes, Intel, Linux, 8 GB and exposure work merged): the Rust tests first failed because seven new switches had no row in the table (`BOGDY_AMD_FSR_AUTOEXPOSURE`, `BOGDY_AMD_FSR_PREEXPOSURE`, `BOGDY_VRAM_LADDER`, `BOGDY_NV_NIGHT`, `BOGDY_NV_PSO_LEAN`, `BOGDY_NV_PSO_LEAN_MAX`, `BOGDY_NV_REMOVAL_DUMP`); with the rows added they passed, and the script passed 20 of 20 with one declared exception (Intel exports `BOGDY_GPU_VENDOR=INTEL`, a deliberate V2.6 change) and three reviewed mentions in `ladder.rs`. The 8 GB ladder is on by default on AMD cards with a budget of 8.5 GiB or less, which these checks do not measure. The same checks were run, read-only, against the current work of the other V2.6 branches (their working trees at the time, uncommitted changes included): `v26-amd`, `v26-nvidia`, `v26-fixes` and `v26-audio` each passed the script (20 of 20) and the Rust tests. The audio branch turns `BOGDY_REVERB_BYPASS` from cache identity into runtime-only; the test reports that as a note, not a failure (it spares a PREPARE).

Negative checks, to see that the tests can fail: a scanned checkout with a new switch absent from the table, and one listed as runtime-only but not in `RUNTIME_ONLY`, made the classification test fail with both names; an earlier version of the vendor test failed on a read of `BOGDY_NV_DRED` with no vendor check in its function (that helper-call case is now followed); a damaged golden line made the settings test fail.

Limits. The vendor-gating test is a text heuristic: it looks for a vendor word in the function that reads the switch, in a helper it is handed to, or in one of its callers. It does not prove the gate is correct, and it cannot see a gate in a place further away. `BOGDY_SCRIPT_GUARD` and `BOGDY_REVERB_BYPASS_GAIN` act on every vendor, so that test does not look at them; their class (runtime-only) is checked. The start-script comparisons simulate the adapters and the memory size; Linux scripts run under Git Bash, not on a Linux machine. Nothing here shows gameplay, frame rate, trees, audio loudness or a real PREPARE.
