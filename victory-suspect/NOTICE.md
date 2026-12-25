# NOTICE

VIctory Suspect (NVIDIA Edition, by Suspect) is a modified version of VIctory Bogdy V2.5.0 (GPL-3.0-or-later),
https://git.victorybogdy.com/victory-bogdy/victory-bogdy. Changes since 2026-12-16: NVIDIA cards only, its own name,
art, colours, folders and versions, and the `SUSPECT_NV_*`, `SUSPECT_CARD_*` and `SUSPECT_FRAME_TIMES` work listed in
CHANGELOG.md. Internal crate and switch names keep the `bogdy` prefix of the program it comes from. Its package has no
Intel XeSS files. Its package brings Bogdy Menu as `mods\BogdyMenu-<version>-suspect.zip`, which the engine does not
load: the launcher puts it in place (see `licenses\THIRD-PARTY.txt` and the launcher's own notice).

Everything below is VIctory Bogdy's own notice, kept whole. It also credits work for AMD cards that this edition no
longer carries (among it `antilag.rs`, `amd_upload.rs`, `d3d12ma/seh_guard.c`, the AMD shader replacements and the AMD
forms of the shader translator): its authors stay credited because this program descends from theirs.

VIctory Bogdy is a modified version of the following GPL-3.0 programs:

- VODKA v0.7.3 (commit 8ae22b02; ported by feature into V2.4, see below; base v0.7.1, commit 0585b40, merged
  into V2.3; earlier bases v0.7.0, commit ad61e45, and v0.6.3, commit b419376), by skuza and contributors -
  https://github.com/skuza-oss/vodka - GPL-3.0. v0.7.0 credits, among others, Altroo, kstaff123, rinsrevenge
  and huesss (see its CHANGELOG.md).
- vodka-rdna, by VGLALALA - https://github.com/VGLALALA/vodka-rdna - GPL-3.0 (Radeon RT/reflection fixes up to
  v1.2.3, included in VODKA v0.7.0).
- larp, by larpcity / gamingwithhomie and contributors (LarpCity) - https://github.com/larpcity/larp
  (source: git.larpcity.xyz) - GPL-3.0.
- larp-amd, by iceboerg00 - https://github.com/iceboerg00/larp-amd - GPL-3.0 (AMD shader-compiler guard fdfe2bd
  and AMD changes ported one by one).
- Further AMD and shadow work carried in the bases above: SousaTrashBin, frontier, ReVictory-RDNA3, shadow9owo,
  and recompdev/Tequila v0.2.0 (Xmarc: shadows and the pipeline retention fallback).

Comments in the source name the original projects only through this file: names of other projects in code
comments, logs and the interface were replaced with neutral wording.

Modified files: VIctory Bogdy changed these sources (identifiers renamed from larp/vodka to bogdy, AMD changes,
identity) starting 2026-12-12, rebased on VODKA v0.7.0 on 2026-12-13; the ported changes are listed below, file by file.

- Project ReVIve - GPL-3.0: frame generation pacing helpers (pacing from GPU completion, late-pacer skip of superseded
  generated pictures, shown-pictures meter), as adapted in vodka-rdna 1.2.1 (commits 9cbe23f, 4bc17a6, 7215234).
- iceboerg00/larp-amd - GPL-3.0: AMD FidelityFX frame generation swap chain path (`SUSPECT_FSR_FG_PROXY`, crates/bogdy-gpu
  src/fsrfg_proxy.rs: swap chain wrap, generation and present callbacks, interface drawn over every shown picture,
  pause before presenting without inputs), from larp-amd 4.5 / PR #622 (2629ebfe, a4d98c24) via VIctory V2.1
  (cce936ad, b34e834a); default on RX 9000 from the idea and measurements of larpcity/larp PR #3624 (not its code).

V2.2 performance ports (GPL-3.0 / GPL-3.0-or-later, adapted and renamed):
- vodka-rdna PR #79 (Sting Zhang), from VictoryX-dev/Revive PR #106 and MrEikka/jaxe: direct fed heap auto-on with
  GPU upload heaps, task-graph join wake, short wait spin.
- larp PR #6455 (aptenstudio): in-play pipeline waits split into created from blob and compiled (re-implemented).
- larp-amd amd-4.7.3 (3b762b7): a pipeline hold in which nothing is made for minutes ends with a log line.
- vodka PRs #1398 and #1401 (JustLuckyRobotics): streaming budget re-checked under the pager lock, fewer atomics on
  full pager releases (cherry-picked).
- vodka-rdna PR #80 (Sting Zhang), from VictoryX-dev/Revive PR #107: adaptive DirectStorage staging and worker cap,
  longer spare upload arena retention (as opt-in switches).
- larp 336c190 (Xyzstk, #3392): repeated checksum/fetch dispatches coalesced for disjoint buffer writes.

V2.3 fork fixes (GPL-3.0, adapted and renamed):
- larp 98afe781 (#4123, volkra; found by garlique): whole mip chain per depth slab of thick 3D textures.
- skuza-oss/vodka PR #1578 commit 22272e8a (hodenbaer; #1099 ilovetoscam; larp b43e9f4e, mythical): secondary
  console LOD bias.
- larp 3f516a15 (#6026, #6271, aptenstudio, Duan, yahiake, mihalij): zeros for pooled textures the title discards.
- VGLALALA/vodka-rdna 9cd83d0 (v1.4.1-pre.1; VRAM part also vodka PR #1377): deferred in-place TLAS swap, global
  UAV barriers, streaming pressure and heap release past the system's VRAM budget.
- shelbykb2/larp-rx6800 1529774d32 (shadow9owo): 4095-candidate end for ray query loops in 20 replacement shaders.
- skuza-oss/vodka PR #2460 (hodenbaer; open, not merged when taken): both Wave32 halves of a Full local shadow tile
  decide together, in `shaders/replace-amd/07c93bfb77fecebb.compute.hlsl` behind `SUSPECT_SHADOW_TILE_MERGE` (off).
- larp fad4e5d2 (#6555, vanya890, ows): streaming loads for unsent mip reads from upload memory.

V2.4 fork ports (GPL-3.0, adapted and renamed):
- VGLALALA/vodka-rdna 20b03d5 (v1.4.1-pre.2): FSR host resources found before the dispatch's transitions; the XeSS
  reactive mask (SUSPECT_XESS_REACTIVE); crash diagnostic switches kept out of the warm manifest.
- MrEikka/jaxe 7f9a303 (v2026.12.13.1, GPL-3.0-or-later): "all remaining" mip, slice and plane ranges clamped;
  SUSPECT_MESH_WAVE32; SUSPECT_BARRIER_FENCE=precise (`analyze_barrier_uav_fences`, upstream #5513) in
  `crates/bogdy-shader/src/emit/lower.rs`.

V2.4 larp ports (LarpCity/larp, GPL-3.0, adapted and renamed):
- 5bbbfdb6 (#6659, RussianSanta12): yield, not park, on streaming-pool refusal streaks (SUSPECT_REFUSAL_PARK=1: old).
- 0d8cd4ec (#3237, #3438, ExzoTikStyle): second chance for views without a resource that are asked for again.
- 35746f06 (#4871): negative ray TMin clamped in seven replacements of the AMD set.
- f93a07e9 (mynzjerko): legacy barriers hold the depth twins and owned textures they name.
- 29028088 (#6640) and 22e84b85 (#6448, yahiake): execution-only switches keep the warm manifest.

Port from VODKA v0.7.4 (skuza-oss/vodka 17b0a51 and 7e11294, skuzadev, GPL-3.0, adapted and renamed): scoped
enhanced buffer barriers around every copy of list constants and padded promoted views on the card
(`crates/bogdy-gpu/src/barriers.rs` `card_copy_*`, always on as in VODKA), and the rain changes of 17b0a51.
VODKA v0.7.3 (skuza-oss/vodka 8ae22b0, skuzadev, GPL-3.0, adapted and renamed): the upload heaps' background
refill after a piece of any size (`crates/bogdy-gpu/src/heaps.rs` `should_prefill_upload`), first as an NVIDIA
opt-in (`SUSPECT_NV_UPLOAD_PREFILL`), since v1.0.2 always on, as VODKA has it.

## Linux run scripts (V2.4, `linux/`)

- How the program runs under Proton (Wine paths, Proton choice, pressure-vessel paths, the Microsoft compiler
  download and its pinned SHA-256s, the log file) follows the `linux/` scripts and `LARP_LOG_FILE` of
  skuza-oss/vodka v0.7.3 (8ae22b02, GPL-3.0), which credit XiRIseven (#204), LarpCity and HadesX23 (#1103).
- Windows 11 reported to the program for AMD frame generation, and naming the GPU choice: from
  Mhyster/vodka-linux-amd (288b338, GPL-3.0) - https://github.com/Mhyster/vodka-linux-amd.

V2.4 ports from VODKA v0.7.2 and v0.7.3 (skuza-oss/vodka, GPL-3.0, adapted and renamed; pull request numbers are
upstream's):
- BCPack decoding through fast-bcpack 0.2.0 (#470, SergeAx). fast-bcpack is MIT OR Apache-2.0, a fork of
  bcpack-rs (MIT); its rANS tables come from microsoft/silicon-rans (MIT).
- DirectStorage burst workers and batched writes of the decoded store.
- List translator scheduling (#2091), subrender worker defaults, XMA audio buffer lifetime and atomic context
  updates (#416), release of emptied card heaps on a thread of its own, GPU detile scratch pool (#1310).
- Texture compaction on its worker thread and shared lock for the texture store (JamesCicada #1675, hodenbaer #1580).
- Keyboard input returned after closing the menu, and reachable actions with the automatic pad layout.
- Guard of the arena's use counter (borxR #1689).
- DLSS 5 neural rendering, NVIDIA-signed model only (bangforyourbuck-sudo #479, somacoder #272; earlier work by
  Git-Uzair and morphberry, HDR by Giuseppe Barchetta, resolution scaling by Jx275).

VODKA v0.7.2 (skuza-oss/vodka 60e4ffd, GPL-3.0, adapted and renamed), first as V2.4.1's NVIDIA path, since
v1.0.2 as VODKA has it, always on:
- List constants on the card in slabs from one pool all lists share (256 KiB first, 1 MiB after, 32 MiB of spare
  slabs at most), given back at each reset or drop, in place of a 1 MiB buffer each list kept for good
  (`CARD_CONST_SPARE`, `CardConstants` in `crates/bogdy-gpu/src/host.rs`).

Intel Arc support, experimental (not tested on an Arc card by this project): LarpCity/larp 1.4 (GPL-3.0,
daa8e617, #6591), adapted and renamed, Intel hosts only. Its authors named in larp's history: MaxiMaster3557
(cnf-bogdy-arc-b580: command memory, mesh rest, empty top level, exposure flush, committed-hit guard), Zum0DePapaya
(no-op blend of masked targets, #3990), emil-011 (exposure wait pair, #1156), and Arc VI's bogdy-on-arc for the
Alchemist measurements. Taken: Intel adapter detection, killed lanes leaving at the kill, no runtime background
shader work, pipeline workers by memory, retired pipelines, no-op blend, exposure waits, empty top level made whole,
one allocator a list, barycentric emulation (bary_gs.rs), ray-query committed-hit guard, LDS wave fence.

## Ported code

Source comments that say "Ported code: see NOTICE.md" refer to this table. Origins are given as the source
comments recorded them when the code was taken. Where the source comment did not state a licence (DILIH,
OceanDrive, DarlingLucia, longroad, VIctory-RTX, VIctory-Belobug-AMD, foxhound), the origin is a fork of the
GPL-3.0 base programs and is listed as GPL-3.0 on that basis. This program is GPL-3.0 as a whole. "upstream" means the base programs listed at the
top of this file.

| Our file(s) | Origin | Author(s) | Licence | Version / commit |
|---|---|---|---|---|
| crates/bogdy-game/src/hooks.rs (`AimVignette`), apps/bogdy/src/hooks.rs (`aim_vignette`) | Darner `crates/darner-loader/src/vi_patch.rs` (git.gtahub.st/trustno1/Darner); effect from ZiZc3's VI-Patch for the PS5 build (github.com/ZiZc3/VI-Patch), by way of VIda | TrustNo1; ZiZc3 | GPL-3.0 | release v2026.12.04.01 |
| crates/bogdy-shader/src/emit/postfx.rs, crates/bogdy-gpu/src/shader_cache.rs (screen effects left out), crates/bogdy-shader/src/emit/mod.rs (`translate_plain` order) | Darner `crates/darner-shader/src/emit/postfx.rs`, `darner-gpu` `shader_cache`; Darner took it from VIda (`victory-shader` `emit`), the vignette from a VIctory-MTrv0-Ultra build (2026-11-29), the gradient after ZiZc3's VI-Patch "No Dark Edges" | TrustNo1; ZiZc3 | GPL-3.0 / GPL-3.0-or-later | release v2026.12.04.01 |
| crates/bogdy-game/src/prompts/font.rs | Darner (tyr0nsur/Darner) `crates/darner-game/src/prompts/font.rs` | tyr0nsur / TrustNo1 | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-loader/src/callhook.rs | Darner `darner-loader` `callhook.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/mouselook.rs, crates/bogdy-hle/src/native_actions.rs (map/menu mouse) | Darner `mousehook.rs` (mouse aiming, map and fwui hooks, defaults) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/menumouse.rs | Darner `gameinput.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/mnk.rs | Darner `mnk.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-gpu/src/hdr.rs | Darner / bandaid `hdr.rs` | TrustNo1; bandaid | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-gpu/src/dlssfg.rs (vector scale, DLSS-G status and stuck switch-off) | Darner | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-gpu/src/watch.rs (`SUSPECT_GUARD_HOT`) | Darner fork (`DARNER_GUARD_HOT`) | TrustNo1 | GPL-3.0 | commit de5c6f678 |
| crates/bogdy-shader/src/ir.rs (water mosaic fix) | Darner (`water_shading:CS_TransmissionVolumetrics_Tiled`) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (`SUSPECT_BVH_FENCES`, builder atomic ordering) | VIctory-Belobug-AMD; Darner `builder_fences` | their authors; TrustNo1 | GPL-3.0 | 72e748ea; v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (NVIDIA host float forms, native med3 clamp) | longroad; VIctory-RTX; foxhound; Darner | their authors | GPL-3.0 | longroad 630bdb4, VIctory-RTX 7ef45ba4 |
| crates/bogdy-game/src/hooks.rs, apps/bogdy/src/hooks.rs (camera turn limit, `SUSPECT_TURN_LIMIT`) | SAS CNF BOGDY LAUNCHER 1.4.2, via upstream #3362 | SASKOMANDO | GPL-3.0 | 3c3ed03 |
| apps/bogdy/src/weather.rs, crates/bogdy-game/src/hooks.rs (`Weather`) | sov87/bogdy-weather-fix (https://github.com/sov87/bogdy-weather-fix; its patch targets `bogdy-dilih` `rel/1.2.2`) and upstream PR #3715 | sov87; maxdoorman | GPL-3.0-or-later | 4a675df |
| apps/bogdy/src/hooks.rs (slot changes / free-node test, #344) | upstream #709, based on lobomfz/VIctory-xmem#466; upstream ports by Kal0s-design and rinsrevenge | deebsy; vMohammad24 | GPL-3.0-or-later | upstream #709 |
| crates/bogdy-hle/src/modules/gameinput/haptics.rs | lobomfz/VIctory-xmem#273 `crates/victory-loader/src/haptics.rs` | lobomfz and contributors | GPL-3.0 | f9b5585 |
| crates/bogdy-hle/src/modules/gameinput/ps5_trigger.rs, crates/bogdy-hle/src/modules/gameinput/playstation.rs (light bar effects) | lobomfz/VIctory-xmem#273 `pad_effects.rs`, `dualsense.rs` | lobomfz and contributors | GPL-3.0 | #273 |
| crates/bogdy-hle/src/modules/gameinput/playstation.rs (DualShock 4 reading, rumble reports, CRC, tests) | FrancescoGelosoEterea/VIscosity `gameinput/hid.rs` | marquezini | GPL-3.0 | d8db7a0 |
| crates/bogdy-hle/src/speeddrop.rs (idea and offsets; own implementation) | Jarvis-69 21x9-custom fork `crates/*-hle/src/speedtex.rs` | Jarvis-69 | GPL-3.0 | 27fc426d |
| apps/bogdy/src/main.rs (mimalloc tuning), crates/bogdy-gpu/src/pipeline.rs (`SUSPECT_SHED_DXIL`) | DarlingLucia (on the MiniXS v2.1 base; v2.1.1 low-spec preset) | DarlingLucia | GPL-3.0 | 03ad2d8 |
| crates/bogdy-gpu/src/cullfirst.rs (`DILIH_CULL_FIRST`, `cullwatch`), crates/bogdy-gpu/src/texevents.rs (`DILIH_FILLED_LEVELS`, `DILIH_FILLED_WATCH`) | DILIH | DILIH authors | GPL-3.0 | - |
| crates/bogdy-gpu/src/barriers.rs (same-sync merge, subsumption pass, test), crates/bogdy-gpu/src/host.rs (early copy drain), crates/bogdy-shader/src/emit/bitcode/opt.rs (`fold_simple_diamonds`) | OceanDrive (`victory-gpu` `barriers.rs`) | OceanDrive authors | GPL-3.0 | 58d4718b8b; 73a5cfdb78 |
| crates/bogdy-gpu/src/xefg.rs | MrEikka/jaxe `crates/jaxe-gpu/src/xefg.rs` | MrEikka | GPL-3.0 | - |
| crates/bogdy-gpu/src/antilag.rs (`SUSPECT_ANTILAG_WITH_FG`, from its CHANGELOG findings) | LovelyCrybaby/thanos fork | LovelyCrybaby | GPL-3.0 | v5.6.0-rc3 |
| crates/bogdy-gpu/src/framewarp.rs (median-window axis calibrator) | chasmlol/reflex2-framewarp-reshade | chasmlol | as published by that project | - |
| crates/bogdy-gpu/src/framewarp.rs and framewarp/, crates/bogdy-gpu/src/dlssfg.rs (Frame Warp notes) | skuza-oss/vodka `framewarp.rs`, `dlssfg.rs` | skuza-oss and contributors | GPL-3.0 | v0.7.6 |
| crates/bogdy-gpu/src/framewarp.rs, framewarp/camera_tests.rs (camera prediction and its defaults) | tomk134/vodka-fw | tomk134 | GPL-3.0-or-later | v0.7.0-fw4, 02792df; Build 21, 0ede3b2 |
| crates/bogdy-gpu/src/framewarp.rs, dlssfg.rs, overlay/perf.rs (the two above brought to this engine; the report behind the driver setting check) | blessedmoha/victory-bogdy-framewarp patch 0001 | blessedmoha | GPL-3.0 | patch 0001 |
| crates/bogdy-gpu/src/metrics.rs (`Play`: frames of fewer than 20 draws once the world has been drawn, frames of 500 ms or more, and the 2 s after either, left out of the statistics of the F9 monitor and of the F10 benchmark; its thresholds. Changed here: a frame of 500 ms or more between two frames of 20 draws or more is a freeze in play, counted, with no 2 s after it; own tests) | recompdev/Tequila `crates/larp-gpu/src/overlay/perf.rs` (`StallFilter`), itself after larp "More Better" v0.6.1 | nerofrizzy; larpcity and contributors | GPL-3.0-or-later | ae01ee1 |
| crates/bogdy-hle/src/runtime.rs (both throttling opt-outs in one call), crates/bogdy-gpu/src/texevents.rs (turns of textures without levels), cardmem.rs (copies counted before a heap grows), shadow.rs and descriptor/host.rs (a loss report that does not wait), sparse.rs and texheap.rs (memory back sooner over a line), heaps.rs (`SUSPECT_HEAP_KIND_LOCKS`), dlss.rs (`SUSPECT_DLSS_KEEP_SR=auto`), host/sendprep.rs (`SUSPECT_SEND_AS_PREPARED_THREADS`, `SUSPECT_SEND_AS_PREPARED_MAX_INFLIGHT`, the latter's tests), drivercache.rs (`SUSPECT_DRIVER_CACHE_WARM`, the idea of a40d8cf's startup warm-map; own read-only implementation) | skuza-oss/vodka, the files of the same name | skuzadev and contributors | GPL-3.0 | v0.7.7, 6a4f304 |
| crates/bogdy-gpu/src/streamline.rs, host.rs, dlssfg.rs, crates/bogdy-hle/src/settings/menu.rs (`SUSPECT_STREAMLINE_LAZY`: Streamline only at a start with frame generation on, and the menu's restart rule; own implementation) | larpcity/larp "More Better" `slfg.rs` (`fg_asked`, `dlss_edit_needs_restart`), `dlssfg.rs`, larp-hle `settings.rs` (`when_for`) | larpcity and contributors | GPL-3.0 | v0.7.0-experimental, 862f596 |
| crates/bogdy-gpu/src/pipeline/roots.rs, pipeline/host.rs (`SUSPECT_ROOT_ORDER`: the title's root signatures made in the same order in every run; the list's format and its parsing) | larpcity/larp "More Better" `larp-gpu/src/pipeline/roots.rs` (`get`, `listed`, `parse`, `append`) | larpcity and contributors | GPL-3.0 | v0.7.0-experimental, 862f596 |
| crates/bogdy-hle/src/modules/dstorage/store.rs (`SUSPECT_DSTORAGE_KEEP_FREE_GB`: the store's drive keeps 10 GiB free, looked at every 256 MiB stored, a drive that cannot say takes nothing more; `Room`, adapted with the free space asked through a function), crates/bogdy-hle/src/modules/storage.rs (`disk_free_known`: a failed query is unknown, not unlimited); store.rs again (with `SUSPECT_DSTORAGE_STORE_ZLIB`: no plain zlib entry under 16 KiB of destination, `SUSPECT_DSTORAGE_ZLIB_CAP_MB` apart from BCPack's budget, the plain zlib counters and their INFO line; the switch stays off by default here) | Mandy `crates/leonida-hle/src/modules/dstorage/store.rs` (`KEEP_FREE`, `LOOK_EVERY`, `Room`; `ZLIB_STORE_MIN_BYTES`, `DEFAULT_ZLIB_CAP_MB`, `Store::fits`, `Key::plain_zlib`, `count_zlib_lookup`), `modules/storage.rs` (`disk_free`) | OreoFR and contributors | GPL-3.0 | v2.1.0, 58af19b; 65c22550; d1b0c8bc |
| apps/bogdy/src/subrender/longfirst.rs and longfirst/tests.rs, crates/bogdy-gpu/src/phaseorder.rs, crates/bogdy-game/src/subrender.rs (`PhaseQueue`), crates/bogdy-gpu/src/draw.rs (the heap pass's gate), rt.rs (`builds`) (`SUSPECT_PHASES_LONG_FIRST`: the longest ready render phase taken first, the view heap's buffer pass taken again for a task submitted earlier, the default by the card's memory, the title's ring and task layout, the model of the title's queue in the tests; without its thread priorities and cores) | Mandy (git.gtahub.st/github/clearfieldswimming.com--leonida--mandy) `apps/leonida/src/subrender/longfirst.rs`, `longfirst/tests.rs`, `crates/leonida-gpu/src/phaseorder.rs`, `crates/leonida-game/src/subrender.rs`; its choice adapted by Mandy from skuza-oss/vodka `apps/larp/src/subrender.rs` (`lpt_worker_lock_and_pick`, `ema_blend`, `hoist_room`) | OreoFR; skuzadev and contributors | GPL-3.0; VODKA's part GPL-3.0-or-later | Mandy fb4f0f469, 8eb89cf36, fcee90ad8, f34ee7d0a (in v2.1.0); VODKA v0.7.6, 0f331e0 |
| crates/bogdy-gpu/src/indirect.rs (`Groups`, `parts_of`, `renders`, their tests), draw.rs, dlss.rs, host.rs (`SUSPECT_SMART_SPLIT`: the large indirect dispatches in as many parts as the picture can fill, by each program's group arithmetic) | Mandy `crates/leonida-gpu/src/indirect.rs`, `draw.rs`, `dlss.rs`, `perf_flags.rs`; from larpcity/larp "More Better" `larp-gpu/src/indirect.rs` (`LARP_SMART_SPLIT`, "Loom C53") | OreoFR; larpcity and contributors | GPL-3.0; GPL-3.0-or-later | Mandy 1ea657128 (in v2.1.0); LMB v0.6.2 309fb14, v0.7.0-experimental 862f596 |
| crates/bogdy-gpu/src/vblanks.rs (`SUSPECT_VSYNC_HOLD`) | larpcity/larp "More Better" `host/vblanks.rs`, `outputrate.rs` | larpcity and contributors | GPL-3.0 | v0.6.3, af6892c |
| crates/bogdy-gpu/src/host.rs (`SUSPECT_SWAPCHAIN_WINDOW`, idea only; via our V2.1 170e6e18) | larp-amd PR #218 | iceboerg00 | GPL-3.0 | PR #218 |
| crates/bogdy-gpu/src/pipeline/compiler_guard.rs, crates/bogdy-gpu/d3d12ma/seh_guard.c | larp-amd AMD compiler guard, via upstream bbd26617 (v1.2.3) | iceboerg00 | GPL-3.0 | fdfe2bd |
| crates/bogdy-gpu/src/host.rs (scheduling and hitch counters), crates/bogdy-shader/src/emit/by_hash/whole.rs (megafist-dragon rule, BOGDY #468) | recompdev fork | recompdev; megafist-dragon | GPL-3.0 | v0.1.0; 94e3ef88 |
| crates/bogdy-gpu/src/pipeline/manifest.rs | larp `pipeline/manifest.rs` (gamingwithhomie69) | gamingwithhomie and contributors | GPL-3.0-or-later | - |
| crates/bogdy-shader/src/emit/lds_join.rs, crates/bogdy-shader/src/emit/lower.rs (`SUSPECT_LDS_JOIN`: the meetings of a split console wave left out between writes of one constant fill and before accesses at constant addresses apart; `lds_fill`, `vector_constant`, `scalar_constant`, `lds_constant`, `lds_footprint`, `merged`, the walk; changed here as the file's notes say) | Mandy 2.1.0 (leonida) `crates/leonida-shader/src/emit/lower.rs` (`lds_fill`, `vector_constant`, `scalar_constant`, `lds_constant`, `lds_footprint`, `lds_merged`, `lds_left_out`), which credits larp-more-better v0.6.3 for `lds_merged` | OreoFR and the Mandy authors; larp-more-better authors | GPL-3.0 (larp-more-better: GPL-3.0-or-later) | v2.1.0, 50049d08 |
| crates/bogdy-gpu/src/submitahead.rs, crates/bogdy-gpu/src/queue.rs (`Ahead`) | upstream PR #5706 | upstream contributors | GPL-3.0-or-later | PR #5706 |
| crates/bogdy-hle/src/modules/gameinput/taps.rs | upstream | upstream contributors | GPL-3.0-or-later | a5be5808 |
| apps/bogdy/src/mods.rs | upstream `apps/*/src/mods.rs` (the `mods\` loader only) | upstream contributors | GPL-3.0 | - |
| VIctory V2.5 incorporates GPL work from the RDNA/AMD upstream base: crates/bogdy-gpu/src/pipeline/make.rs (AMD leave-out list), crates/bogdy-gpu/src/draw.rs, crates/bogdy-gpu/src/shadow.rs (zeros for unset views, views cut to their copy), crates/bogdy-gpu/src/heaps.rs and prio.rs (zero heaps, residency priorities), crates/bogdy-gpu/src/pipeline (pipeline family) | upstream RDNA/AMD base | upstream contributors | GPL-3.0 | - |
| crates/bogdy-shader/src/emit/bitcode/d2.rs (`SUSPECT_SHADER_D2`: wave split, ranges, loop hoisting, barriers, memory fences, and their tests), emit/shader.rs (`d2_context`), emit/lower.rs (`exchange_pair`: where the exchange dwords are) | Mandy 2.1.0 (leonida/mandy, git.gtahub.st) `crates/leonida-shader/src/emit/bitcode/d2.rs` | OreoFR and contributors | GPL-3.0 | v2.1.0 (58af19b22), first in 17a545b63 |
| crates/bogdy-shader/src/emit/bitcode/opt/sink_lca.rs (`SUSPECT_SHADER_SINK_LCA`) | Mandy 2.1.0 `emit/bitcode/opt.rs` (`sink_to_lca`, `sink_to_lca_pass`, `is_lca_sinkable_op`) | OreoFR and contributors | GPL-3.0 | v2.1.0 (58af19b22), first in 17a545b63 |
| crates/bogdy-shader/src/emit/bitcode/opt/bounded_loops.rs, emit/bitcode.rs (`mark_loop_limit_guard`), emit/lower.rs (the mark in `count_iteration`) (`SUSPECT_BOUNDED_LOOPS`) | Mandy 2.1.0 `emit/bitcode/opt/bounded_loops.rs`, itself from Native-Runtime-AMD `xlate/src/emit/bitcode/opt.rs`; adapted: no wave-any or byte-loop proofs, a simpler range analysis, the float proof limited to one exact grid | OreoFR and contributors; Native-Runtime-AMD authors | GPL-3.0 | v2.1.0 (58af19b22), first in 17a545b63 |
| crates/bogdy-shader/src/emit/bitcode/opt/mesh_fold.rs, opt/mesh_fold_v2.rs, opt/mesh_fold/tests.rs, emit/shader.rs (`fold_mesh_wave32`) (`SUSPECT_MESH_FOLD`) | Mandy 2.1.0 `emit/bitcode/mesh_fold.rs`, `opt/mesh_fold_v2.rs`, `opt/pressure.rs` (post-dominators), `emit/shader.rs` (`try_fold_mesh_wave32`) | OreoFR and contributors | GPL-3.0 | v2.1.0 (58af19b22), first in 17a545b63 |
| crates/bogdy-shader/src/emit/by_hash/whole_101.rs, emit/shader.rs (`pair_lanes_sharing`), emit/bitcode/pairs.rs (`pair_lanes_sharing`, two tests of returning group-memory atomics) (`SUSPECT_WHOLE_WAVES_101`) | Mandy 2.1.0 commits 9e136da5c (22 compute programs as whole console waves; lane pairs with group memory of their own) and 17a545b63 (pairs.rs: group memory outside per-lane regions) | OreoFR and contributors | GPL-3.0 | 9e136da5c, 17a545b63 |
| crates/bogdy-shader/src/emit/lower.rs (`raw_load_dwords`, `SUSPECT_SMEM_VEC`) | Darner `crates/darner-shader/src/emit/lower.rs` (`DARNER_SMEM_VEC`, git.gtahub.st/trustno1/Darner) | TrustNo1 | GPL-3.0-or-later | ffdcbab5 |
| crates/bogdy-ultrawide/ | VI-Ultrawide (https://github.com/outcome/VI-Ultrawide), see crates/bogdy-ultrawide/CREDITS.txt | outcome (LICENSE: PicaroDL) | MIT (crates/bogdy-ultrawide/LICENSE) | v0.1.11, b97f616 |

Short references such as "upstream #1234" or "upstream 94e3ef8" left in comments point to pull requests and
commits of the base programs above.

Contributions: framepace (pull requests #152-#158 to ByBogdy/victory-bogdy: comparison sampler fix and its tests,
input script world/repeat steps), kept with their authorship in the Git history.

The whole program is distributed under the GNU General Public License v3.0 (see LICENSE).
Copyright and license notices inside the source files are kept as received.
Bundled third-party libraries keep their own licenses: third-party/libdeflate-1.27 (MIT), third-party/opus-1.5.2 (BSD),
crates/bogdy-gpu/d3d12ma (D3D12 Memory Allocator, MIT).
The release package also ships, unchanged, files of Microsoft (DirectX Agility SDK), AMD (FidelityFX SDK / FSR),
Intel (XeSS SDK), SDL 3 and, when included, Bogdy Menu (MIT); their licences are in the package's licenses\ folder
and listed in licenses\THIRD-PARTY.txt. The Visual C++ runtime is not included (licenses\VCRedist-NOTICE.txt).

## Sources of ported code (moved here from source comments)

- `crates/bogdy-formats/src/bcpack.rs`: state. See @wish131400's single-block streams (larpcity/bogdy#1855) and
- `crates/bogdy-formats/src/bcpack.rs`: @SergeAx's fast-bcpack decoder (skuza-oss/vodka#470).
- `crates/bogdy-formats/src/bcpack/tests.rs`: (larpcity/bogdy#1855), via @SergeAx in skuza-oss/vodka#470, GPL-3.0-or-later.
- `crates/bogdy-formats/src/bcpack/tests.rs`: https://github.com/SergeAx/vodka/blob/f099b08011fc508d6c58969e36fb8616b28046ce/crates/bogdy-formats/src/bcpack.rs#L50-L62
- `crates/bogdy-formats/src/texture.rs`: Each thick slab repeats the whole chain (oVolkra, VODKA #991,
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#4123). Thin layouts have one depth slice per slab.
- `crates/bogdy-formats/src/texture.rs`: Multi-threaded row-band detile for large (>= 16 MiB) mips (`larpcity/bogdy#3635`).
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#3845. Per 16-slice slab, addrlib places one 64 KiB
- `crates/bogdy-formats/src/texture.rs`: Altroo's compiled addrlib case on larpcity/bogdy#4123. Coordinates
- `crates/bogdy-gpu/src/cardmem.rs`: (LarpCity PR #5691.)
- `crates/bogdy-gpu/src/cardmem.rs`: LarpCity PR #5691: the streaming pressure.
- `crates/bogdy-gpu/src/descriptor/host.rs`: VGLALALA/bogdy-rdna 1d86ea3. Keep the original flags and slot tracking:
- `crates/bogdy-gpu/src/dlss.rs`: Adapted from ZerefDragnee1l's LarpCity #1558. The title can leave the
- `crates/bogdy-gpu/src/dlss/bias_mask.rs`: Inspired by ZerefDragnee1l's LarpCity #1558. BOGDY normally supplies the
- `crates/bogdy-gpu/src/fillclose.rs`: Adapted from SnakeD's larpcity/bogdy #5409 (07309a08, GPL-3.0-or-later).
- `crates/bogdy-gpu/src/heaps.rs`: Isolate the buffer part of iguessrob's LarpCity #4574, following Fr4nzz's
- `crates/bogdy-gpu/src/heaps.rs`: (LarpCity PR #5691: HEAP on a large card, SMALL_CARD_HEAP under 10 GiB.)
- `crates/bogdy-gpu/src/host.rs`: Only GPU work is joined (Xyzstk, larpcity/bogdy#3392). Each CardRange
- `crates/bogdy-gpu/src/host/card_compare_tests.rs`: The two declaration densities from Xyzstk's larpcity/bogdy#3392.
- `crates/bogdy-gpu/src/mips.rs`: does not stall on D3D12MA::CreateResource (larpcity #3092).
- `crates/bogdy-gpu/src/mips/maintenance.rs`: Adapted from MrHumanRebel's BOGDY #947 (LarpCity #5698, 660b25f9,
- `crates/bogdy-gpu/src/ownedslab.rs`: Owned-copy slab placement defaults on (VGLALALA, bogdy#1634).
- `crates/bogdy-gpu/src/pipeline/make.rs`: Reuse the completed key only for identical inputs (mlmarcus, LarpCity #2905).
- `crates/bogdy-gpu/src/pipeline/make.rs`: VGLALALA #1161, bogdy-rdna #27 and v1.3.0 (#41, #47). The breakable-glass
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: Ported from LarpCity (`gamingwithhomie69/larpcity` `pipeline/manifest.rs`,
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: switches. Per-identity storage adapted from wh0am-i
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: (skuza-oss/vodka#1314).
- `crates/bogdy-gpu/src/poolheap.rs`: Issue #215 / larpcity #1816 (hasmangreg, ivorycrayon): two alias-pool members
- `crates/bogdy-gpu/src/resource/texture_at_cache.rs`: Bounded per-thread lookup adapted from Bud-Open (LarpCity #1279,
- `crates/bogdy-gpu/src/rt.rs`: Adapted from iceboerg00/bogdy-amd 5414ec2 via VGLALALA/bogdy-rdna 6b35050
- `crates/bogdy-gpu/src/rt.rs`: and VGLALALA's BOGDY #1160.
- `crates/bogdy-gpu/src/shader_replace.rs`: 939 (ly05010419, LarpCity #5603): only bypass the Blackwell workaround
- `crates/bogdy-gpu/src/shadow.rs`: Adapted from ExzoTikStyle's LarpCity #6291, based on ZerefDragnee1l's #3987.
- `crates/bogdy-gpu/src/shadow.rs`: card_dirty takes its lock-free O(1) fast path (LarpCity #5646).
- `crates/bogdy-hle/src/modules/apu.rs`: (LarpCity #3858). Otherwise another producer can send a packet before
- `crates/bogdy-hle/src/modules/dsp.rs`: in the ring for the entire response (LarpCity #5132).
- `crates/bogdy-hle/src/modules/dstorage.rs`: Reuse the lane's allocation across batches (larpcity/bogdy #1984).
- `crates/bogdy-hle/src/modules/dstorage.rs`: buffer to avoid kernel writes into guarded pages (larpcity/bogdy #339).
- `crates/bogdy-hle/src/modules/dstorage.rs`: Synthetic GDK vectors from @wish131400 (larpcity/bogdy#1855) via @SergeAx
- `crates/bogdy-hle/src/modules/dstorage.rs`: (skuza-oss/vodka#470, GPL-3.0-or-later). See bogdy-formats/src/bcpack/tests.rs.
- `crates/bogdy-hle/src/modules/dstorage/scratch.rs`: larpcity/bogdy #1544). Archive reads and decoded store hits use the same
- `crates/bogdy-hle/src/modules/xmem.rs`: low 4 GiB even on a machine with ample RAM (DriifterSelf, LarpCity #736).
- `crates/bogdy-hle/src/modules/xmem/placeholder_tests/wine_sentinel.rs`: Adapted from jfm1894, larpcity/bogdy #6330, 5cd31811882b24fa6d38fa0741f84838d44297f3.
- `crates/bogdy-shader/src/emit/bitcode/opt.rs`: Adapted from hodenbaer's ped_searches fixture in skuza-oss/vodka#1489
- `crates/bogdy-shader/src/emit/bitcode/opt.rs`: LeagueRaINi (bogdy-amd#1026) and VGLALALA (bogdy#1162).
- `crates/bogdy-shader/src/emit/bitcode/opt/amd_branches.rs`: VGLALALA/bogdy-rdna 6b35050 and 1d86ea3. Keep other programs and WARP
- `crates/bogdy-shader/src/emit/bitcode/opt/amd_branches.rs`: record search (LeagueRaINi, bogdy-amd#1026, VGLALALA, bogdy#1162).
- `crates/bogdy-shader/src/emit/buffer_tests.rs`: Synthetic Wave64 compute programs adapted from LarpCity #6131. These exercise
- `crates/bogdy-shader/src/emit/by_hash.rs`: VGLALALA/bogdy-rdna 6b35050 and iceboerg00/bogdy-amd 526e909. This loses
- `crates/bogdy-shader/src/emit/by_hash/code.rs`: geektechniquestudios (larpcity/bogdy #2998), via rinsrevenge (BOGDY #404).
- `crates/bogdy-shader/src/emit/lower.rs`: Masked wave64 port from LarpCity #5857 and #5459 via lucasreis1, bogdy-rdna #51.
- `crates/bogdy-shader/src/emit/lower.rs`: LarpCity #6131. When lanes leave a loop independently, the two halves can
- `crates/bogdy-shader/src/emit/mod.rs`: VGLALALA, bogdy-rdna #76. Keep v0.7.0's default pass mask on the
- `crates/bogdy-shader/src/emit/mod.rs`: Adapted from VGLALALA/bogdy-rdna 91aa79c. Fast math can spread NaN/Inf
- `crates/bogdy-shader/src/emit/mod.rs`: VGLALALA, bogdy-rdna #63 (v1.3.3, retained in v1.4.0). Keep this
- `crates/bogdy-shader/src/emit/mod.rs`: Adapted from LarpCity #6131 and #6509. Never use a known unsafe split form on a
- `crates/bogdy-shader/src/emit/partial_wave_tests.rs`: Adapted from lanjak's LarpCity #5459 tests via lucasreis1, bogdy-rdna #51.
- `crates/bogdy-ultrawide/CREDITS.txt`: VODKA's ultrawide support (launcher: Graphics > Ultrawide, or SUSPECT_ULTRAWIDE=1)
- `shaders/replace/0aa7934094794dbf.compute.hlsl`: Adapted from iws322112, LarpCity #183 via lucasreis1, bogdy-rdna #51.
- `shaders/replace-amd/0aa7934094794dbf.compute.hlsl`: the same program, copied for the AMD set (V2.5; used only under Wine).

VIctory Suspect v1.0, from pull requests to VIctory Bogdy (GPL-3.0, adapted):
- PR 72 (mynzjerko), after larpcity/larp#5243: the wait after the culling of lit windows, here for NVIDIA cards
  and off unless `SUSPECT_NV_WINDOW_WAIT=1`.
- PR 116 (OddPenguin): `SUSPECT_MNK` no longer has the prepared pipelines made again.

VIctory Suspect v1.0, from other projects of the family (GPL-3.0):
- VODKA v0.7.7 (skuza-oss), after VGLALALA/vodka-rdna#80 (@ddxsuperman) and VictoryX-dev/Revive#107: DirectStorage's
  staging by the PC's memory is on by default (the switch was already here, off).
- LARP: More Better v0.6.3 (larp-more-better): the idea that a card of 8 GB can keep more of the title's streaming
  budgets. No code of theirs; here two fifths of the card's budget instead of a third.

VIctory Suspect v1.0.1, from other projects of the family (GPL-3.0, adapted):
- larp 40614d5e (#255, ExzoTikStyle): a file read refused with ERROR_NO_SYSTEM_RESOURCES (1450) is split down to
  64 KiB and retried after 10, 50 and 200 ms, within 500 ms, instead of failing the request; its tests too
  (`crates/bogdy-hle/src/modules/dstorage.rs` `read_whole`, `SUSPECT_DSTORAGE_RESOURCE_RETRY`, on; `0`: as before).

VIctory Suspect v1.0.1, for cards of 8 GB, from other projects of the family (adapted; a switch each):
- Mandy (GPL-3.0), 00b273ef6 (OreoFR), `LEONIDA_STREAM_BUDGET_FIFTHS`: three fifths of an 8 GB card for the title's
  streamed categories, at most 4000 MB, at least half the budget, at most two thirds. Here also lowered with the
  output past 1920x1080 and never under our two fifths (`crates/bogdy-gpu/src/pager.rs` `fifths_target`,
  `SUSPECT_STREAM_BUDGET_FIFTHS`, off).
- Mandy (GPL-3.0), 909503b (OreoFR): a bottom level built from checked positions is never updated in place
  (`crates/bogdy-gpu/src/rt.rs` `built_updatable`, `sanitized_rebuild`, `SUSPECT_RT_SANITIZE`, on). Its de9e894
  (`LEONIDA_RT_SANITIZE`, the passes' checks of indices, blocks and positions) matches what our passes already did.
- Tequila (GPL-3.0-or-later), a306054 and df6ba1f (nerofrizzy): earlier texture compaction and a kept-mip ceiling
  of a forty-eighth of the target (128-256 MiB) on cards of 10 GiB or less, at least 512 MiB above
  (`crates/bogdy-gpu/src/mips.rs` `scan_threshold`, `kept_tight`, `crates/bogdy-gpu/src/texheap.rs`
  `compaction_wanted`, `SUSPECT_COMPACT_TIGHT`, `SUSPECT_KEPT_MIPS_TIGHT`, off); two upload heaps kept spare
  (`crates/bogdy-gpu/src/heaps.rs` `upload_limit`, `SUSPECT_UPLOAD_SPARES_TWO`, off).
- Tequila (GPL-3.0-or-later), 7adc418 (nerofrizzy): two primary storage workers up to 16 logical processors, four
  up to 24 (`crates/bogdy-hle/src/modules/dstorage.rs` `streaming_workers`, `SUSPECT_DSTORAGE_FEW_WORKERS`, off).
- Tequila (GPL-3.0-or-later), ae01ee1 (nerofrizzy), itself from larp-more-better v0.6.1 (GPL-3.0-or-later): bulk
  storage reads at low I/O priority, mips at normal (`crates/bogdy-hle/src/modules/dstorage.rs`
  `hint_low_io_priority`, `read_is_foreground`, `SUSPECT_DSTORAGE_IO_HINT`, off). Here each file keeps a second pool
  of its reopened handles, each hinted once when made.
- Mandy (leonida, OreoFR; GPL-3.0) 129188e96, a30ab5ea7, 7e9790844 and e6ab64e0c (`LEONIDA_FG_SHOW_QUEUE`): the
  window's swap chain on a high-priority queue of its own, the stand-in texture drawn on the graphics queue and copied
  to the back buffer there, the sets of pictures and the batches a pacer shows once the card has made them, their
  tests (`crates/bogdy-gpu/src/show_queue.rs`; `crates/bogdy-gpu/src/dlssfg.rs` `ShowSide`, `set_for_frame`,
  `show_next`, `catch_up_one`; `crates/bogdy-gpu/src/host.rs` swap chain creation and plain present). Here only for
  the layer's own FSR frame generation on a plain swap chain, with a cap of 384 MiB, timestamps on the card for the
  measurement, and off unless `SUSPECT_FG_SHOW_QUEUE=1`. Its later Streamline variant (14d314863,
  `LEONIDA_SL_PRESENT_QUEUE`, off there) is not ported.
- Mandy (leonida, OreoFR; GPL-3.0) d37457cb6, after larp 07e095bbc (larp#6864) and ed482da14 (larp#148)
  (GPL-3.0-or-later), as its credits say: Reflex's tick numbers drawn behind the driver's sleep, frames without a
  tick unmarked, the submission from the frame's first work behind its waits to the present's copy sent, the
  present's markers around the swap chain's call, and their tests (`crates/bogdy-gpu/src/reflex.rs`, as VODKA 0.8.0
  has it). This placement is the only one now (the switch `SUSPECT_REFLEX_MARKERS` is retired).
- Tequila (recompdev, Xmarc; GPL-3.0-or-later) 0704de8: Streamline's Reflex options with `use_markers_to_optimize`
  off while DLSS frame generation runs (`crates/bogdy-gpu/src/reflex.rs` `optimize`,
  `crates/bogdy-gpu/src/streamline.rs` `reflex_mode`; since VODKA 0.8.0 `use_markers_to_optimize` is off unless
  `SUSPECT_SL_REFLEX_MARKERS_OPT=1`, and `SUSPECT_REFLEX_FG_OPTIMIZE` is retired).
- Mandy 2.1.0 (50049d08, OreoFR; after larp-more-better v0.6.3, GPL-3.0-or-later): the two host waves of a split
  console wave meet less often around LDS (`crates/bogdy-shader/src/emit/lds_join.rs`, `SUSPECT_LDS_JOIN`, off; see
  "Ported code"). Changed here: only behind the switch, a fill no longer joins a stretch with a write of another
  value, and the programs the analysis cannot follow keep the plain result.
- LARP: More Better v0.7.0-experimental (862f596, larp-more-better), the title's own synchronisation:
  - a lock per global descriptor block (64, each on its own cache line) instead of one for them all, with this
    thread's held blocks in a mask, the block's byte read again after the lock, and one lock for builds of more than
    64 blocks; its test (`global_table_bound_with_mode`), adapted to the lists written down (only the outermost
    rewrite on a thread holds the tables) (`apps/bogdy/src/hooks.rs`, `SUSPECT_LOCK_SHARD`, on; `0`: one lock, as
    before).
  - the title's lock as test then test-and-set with a short backoff and a spin cap calibrated for Intel's longer
    `pause`, its job queue pop with `pause` on retries, its frame heap bump without the division; the build table
    (`SpinFixes`), the processor classifier and their tests (`apps/bogdy/src/spinfix.rs`,
    `crates/bogdy-game/src/hooks.rs`, `SUSPECT_TTAS_SPINFIX`, on, and `SUSPECT_TTAS_SPIN_CAP`; `0`: the title's own).
  - the title's SysDependency job workers: the wake that claims only the sleepers the ask needs after a full fence,
    the wait on the awake word or an event of ours for at most 50 ms with a short spin, the linked-pool recheck,
    the opt-in queue wake and render park, the run-phase depth (without its priority change), the worker event
    table and their tests, the fake pool and slot among them (`apps/bogdy/src/sysdep.rs`,
    `crates/bogdy-game/src/hooks.rs`, `SUSPECT_JOB_FUTEX`, `SUSPECT_SYSDEP_EXACT_WAKE`, `SUSPECT_SYSDEP_LINKED_RECHECK`,
    `SUSPECT_PHASE_AWARE_SPIN`, `SUSPECT_SYSDEP_WAIT_MODE`, on; `SUSPECT_SYSDEP_QUEUE_WAKE`, `SUSPECT_SYSDEP_RENDER_PARK`,
    off; `SUSPECT_JOB_FUTEX=0`: the title's events).
  - the task-graph join wake brought up to LMB's (`crates/larp-hle/src/joinwake.rs`): on by default, every site
    compared whole, the spill to pool 0's linked pool, the descriptor wait's wake, the lean mode, and their tests
    (`crates/bogdy-hle/src/joinwake.rs`, `SUSPECT_JOIN_WAKE`, now `1`, `SUSPECT_JOIN_WAKE_SPILL`, `SUSPECT_JOIN_WAKE_DESC`,
    on, `SUSPECT_JOIN_WAKE_LEAN`, off); without LMB's main-thread priority raise and its timing of the join's end.
- Tequila ae01ee1 (nerofrizzy, GPL-3.0-or-later, after larp "More Better" v0.6.1): the F9 monitor's statistics
  and the F10 benchmark's are of play alone. Loading screens and menus (fewer than 20 draws, once the world has
  been drawn), loads (frames of 500 ms or more) and the 2 s after them are left out; the monitor says so and how
  many seconds, the benchmark counts those frames and seconds apart (`crates/bogdy-gpu/src/metrics.rs` `Play`).
  Changed here: a frame of 500 ms or more between two frames of 20 draws or more is a freeze in play, not a load:
  it is counted in every figure, opens no 2 s, and the monitor and the benchmark give the freezes apart.
VIctory Suspect v1.0.1, CPU frame work from VODKA v0.7.4 to v0.7.7 (skuza-oss/vodka, skuzadev and contributors,
GPL-3.0, adapted and renamed; nothing of the promoted bindings, which this engine does not have):
- 976bcc1: the staged range kept per draw state and slots numbered in it (`stage::region_in`, `numbered_in`),
  and its tests.
- 907360f and ae5890b: the draw state's memo of records' staged slots (`StagedMemo`, `SUSPECT_STAGED_MEMO`, on),
  read again by `read_entry` (`read_again`), the published count it stands under (from 3f1f5ef), and their tests.
- 907360f: raw views of constants in a buffer kept per list (`State::table_raw_views`, `SUSPECT_TABLE_RAW_CACHE`, on;
  VODKA's `table_const_raw_srv`), and its test.
- 976bcc1: takes of a kept view that do not wait out another thread's making (`stage::entry_turn`,
  `busy_entry`, `SUSPECT_ENTRY_BUSY_DIRECT`, on), the generation `forgot` ends, and a test after its own.
- 8a34cee: view slots spread over the 4096 lock stripes by a multiplicative hash (`renderopt::stripe_at`; no switch,
  `SUSPECT_VIEW_STRIPES=0` still gives the one lock), and its test.
- 24c529a: draw and dispatch counters sharded per thread (`list::LIST_COUNTERS`; no switch), and a test.
- 24c529a: the target-view epoch moved only by retired raw targets (`host::invalidate_retired_target`, `retire_raw`,
  `SUSPECT_TARGET_EPOCH_FILTER`, on), and its two tests.
- 3f1f5ef: a list's held-copy and texture-use caches as 64 two-way sets (`host::HeldSet`, `UsedSet`; no switch), and
  their tests.
- 976bcc1: the heap pass owed to the list part's close (`draw::HeapPassGate`, `State::settle_before_close`,
  `SUSPECT_HEAP_PASS_DEFER_WAIT`, on), and its `heap_pass_tests`.
- Mandy 2.1.0 (OreoFR and contributors; see the table above): the shader translator passes behind
  `SUSPECT_SHADER_PACK_101` (`SUSPECT_SHADER_D2`, `SUSPECT_SHADER_SINK_LCA`, `SUSPECT_BOUNDED_LOOPS`, `SUSPECT_MESH_FOLD`,
  `SUSPECT_WHOLE_WAVES_101`), and Darner ffdcbab5 (TrustNo1): `SUSPECT_SMEM_VEC`. All off by default.
- Second pass:
  - b96831a: deferred lists of state alone closed with nothing translated nor submitted (`thin::is_pure_state_op`,
    `Front::close`, `Recording::mark_empty_done`, `SUSPECT_THIN_SKIP_EMPTY`, on), frame generation's inputs of an
    abandoned recording let go with its list of ours, and its `elision_tests`.
  - ae5890b (its batched stand and `TransientTableCache`; not its static root argument mask, which needs pipeline
    state of its own): every table's records read in batches under the rewrite guard (`TableSnapshot::capture`,
    `capture_halves`, `table_handle`, `view_records_in`, `records_eq_nonzero`, `half_twins` from the snapshot), and
    transient tables' lists found again in the same part and staged scope (`TransientTableCache`,
    `Built::cacheable_transient`, `copy_standing`, `check_transient_reads`, `SUSPECT_TRANSIENT_TABLE_CACHE`, on), with
    its tests `records_eq_nonzero_requires_every_bit_and_rejects_null` and the four `transient_*` tests.
  - 8a34cee (its batched record reads only): `descriptor::read_records_table_batch`, `read_records_handles` and
    `read_records_batch`, up to 32 records behind one fence with a record met by a write read again alone, and its
    tests `batch_records_match_striped_reads_for_repeats_masked_indices_and_chunk_boundaries` and
    `read_records_table_batch_retries_on_concurrent_writer_in_any_stripe`.
  - 5ebf5bc (its `HeldRawBufs` only; the rest of it serves promoted bindings, which this engine does not have): the
    last four resources held for a list's own views, so that one is held once (`draw::HeldRing`,
    `SUSPECT_HELD_DEDUP`, on), emptied with `held` (`tables_done`, `clear`, a rollback), and its test as
    `held_ring_dedups_until_held_is_emptied_or_cut_back`.
  - 3f1f5ef (its query chunk pool and the warm-up before the title starts): occlusion query chunks given to a shared
    pool at a list's reset and taken from it (`query::ChunkPool`, `SUSPECT_QUERY_CHUNK_POOL`, on), eight made ahead,
    and the detile pass and a scratch arena made ahead (`detile_gpu::prewarm`, `make_scratch`,
    `SUSPECT_DETILE_PREWARM`, on), with its four pool tests.
  - 3f1f5ef (its send-as-prepared parts): the planner's room kept by its thread (`sendprep::PlanScratch`,
    `plan_in`), the check of each group sent kept for diagnostics builds (`check_sent`, `SUSPECT_SENDPREP_LEAN`, on),
    and its test `planner_reuses_storage_without_carrying_lists_or_flight_ranges`.
  - 3f1f5ef (its heapfeed part): sharded heap writes staged in chunks of up to 256 KiB assembled in cached memory,
    one copy to upload memory each (`heapfeed::Upload`, `ChunkStaging`, `SubmitUploads`, `SUSPECT_HEAP_CHUNKS`, on;
    the 1.0.0 per-block path kept as `flush_blocks_in_place` for `0`), with its two tests.
  - 8a34cee (its safecopy part): reads in place by bounded loads and stores that never pass the range's last byte,
    no AVX state under 64 bytes, the AVX2 tail by one vector backed up (`SUSPECT_SAFECOPY_BOUNDED`, on; the `rep movs`
    routines of 1.0.0 kept for `0`), with its test `overlapping_tail_exact_0_to_260_and_page_boundaries`.
  - f95c0ab (its regions part): the write-combined and coherent heaps' reservations in a paged set read with no lock
    (`regions::RangeSet`; no switch, same answers), with its six tests. Not its texture readers' sharding (this
    engine has no `shard_index`).
  - 2898e85 (its warm COM retain part): each object pinned once per deferred recording (`thin::Retained`,
    `Front::clear_refs`, `SUSPECT_THIN_RETAIN_ONCE`, on), with its two tests. Not its lazy spare lists nor its mixed
    barrier coalescing.
  - d0ac26f (its removed-device guard): the relay lands nothing on fences that read `u64::MAX` and ends the run with
    the removal report (`landable`, `SUSPECT_RELAY_REMOVED_GUARD`, on), with its test. Not its placed indirect
    budgets nor its pieces lock split.
  - 24c529a (its `safecopy::Step` elision only): a copy or fill step's thread-local note kept in diagnostics builds
    alone (no switch, nothing else reads it).

VIctory Suspect v1.0.1, driving texture streaming stalls and GPU memory guards, from VODKA v0.7.6 19c68e6
("fix(gpu,hle): fix driving texture streaming stalls (#1896) and GPU memory guards"; skuza-oss/vodka, skuzadev and
contributors, GPL-3.0, adapted and renamed), with the reports and fixes it credits: #2619 (@Elijah-J), #2329 and
#2327 (@Vikitore11), #2311 (@HombaGay420), #2375 (@DevilRange), #2600 (@hodenbaer), #2625 (@KelboLive):
- `crates/bogdy-gpu/src/list/thin.rs`: the streaming-pressure bus (`StreamPressure`, `update_dstorage_pressure`,
  `DetileQueued`, `set_stream_topology`), background translators capped and lists translated inline under a burst
  on small CPUs, the boost caps (`reserve_boost`, `demote_excess`), copy and compute lists first (`work_key`), the
  translators sized against the frame CPU pool (`threads_for`), the waiter's donation (`boost_owner`), the
  registration that closes its duplicated handle, the rewriting thread above normal while it holds the tables
  (`elevate_writer`), and their tests; with VODKA bf7b00e (same release) `SUSPECT_THIN_STREAM_YIELD` is opt-in.
- `crates/bogdy-gpu/src/pipeline/make.rs`: a draw waiting for a pipeline lends its priority to the worker making
  it (`PipelineOwnerGuard`, `donate_priority`, `SUSPECT_PIPELINE_HOLD_PRIORITY`), and its three tests.
- `crates/bogdy-hle/src/modules/dstorage.rs`: the urgent read boost and the queue published to the bus
  (`ReadBoost`, `publish_pressure`), on the adaptive worker priority of VODKA 24c529a (`active_priority`), a read
  refused for want of system resources sheds the decoded cache once (`reclaiming`; its tests adapted from
  Elijah-J, vodka PR #2619), and their tests; `dstorage/inflate_cache.rs` `release_decoded` and its test.
- `crates/bogdy-gpu/src/allocators.rs`: under Wine an allocator is released after 600 resets, one a frame at most
  (`SUSPECT_ALLOCATOR_RESETS`), and its tests.
- `crates/bogdy-gpu/src/cardmem.rs`, `detile_gpu.rs`, `mips.rs`: a zero budget from the card is no pressure
  (`pressure_figures`), the levels kept by a copy (`retained_levels`), and their tests; `host.rs`: leases let go
  outside the pool's lock (`completed_leases`), and its test; `texevents.rs`, `mips.rs`: the detile queues' markers.