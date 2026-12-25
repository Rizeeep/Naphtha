# NOTICE

VIctory Bogdy is a modified version of the following GPL-3.0 programs:

- VODKA v0.7.3 (commit 8ae22b02; ported by feature into V2.4, see below; base v0.7.1, commit 0585b40, merged
  into V2.3; earlier bases v0.7.0, commit ad61e45, and v0.6.3, commit b419376), by skuza and contributors -
  skuza-oss/vodka - GPL-3.0. v0.7.0 credits, among others, Altroo, kstaff123, rinsrevenge
  and huesss (see its CHANGELOG.md).
- vodka-rdna, by VGLALALA - VGLALALA/vodka-rdna - GPL-3.0 (Radeon RT/reflection fixes up to
  v1.2.3, included in VODKA v0.7.0).
- larp, by larpcity / gamingwithhomie and contributors (LarpCity) - larpcity/larp
  (source: git.larpcity.xyz) - GPL-3.0.
- larp-amd, by iceboerg00 - iceboerg00/larp-amd - GPL-3.0 (AMD shader-compiler guard fdfe2bd
  and AMD changes ported one by one).
- Further AMD and shadow work carried in the bases above: SousaTrashBin, frontier, ReVictory-RDNA3, shadow9owo,
  and recompdev/Tequila v0.2.0 (Xmarc: shadows and the pipeline retention fallback).

Comments in the source name the original projects only through this file: names of other projects in code
comments, logs and the interface were replaced with neutral wording.

Modified files: VIctory Bogdy changed these sources (identifiers renamed from larp/vodka to bogdy, AMD changes,
identity) starting 2026-12-12, rebased on VODKA v0.7.0 on 2026-12-13; the ported changes are listed below, file by file.

- Project ReVIve - GPL-3.0: frame generation pacing helpers (pacing from GPU completion, late-pacer skip of superseded
  generated pictures, shown-pictures meter), as adapted in vodka-rdna 1.2.1 (commits 9cbe23f, 4bc17a6, 7215234).
- iceboerg00/larp-amd - GPL-3.0: AMD FidelityFX frame generation swap chain path (`BOGDY_FSR_FG_PROXY`, crates/bogdy-gpu
  src/fsrfg_proxy.rs: swap chain wrap, generation and present callbacks, interface drawn over every shown picture,
  pause before presenting without inputs), from larp-amd 4.5 / PR #622 (2629ebfe, a4d98c24) via VIctory V2.1
  (cce936ad, b34e834a); default on RX 9000 from the idea and measurements of larpcity/larp PR #3624 (not its code).

- larp-more-better/larp-more-better - GPL-3.0 (v0.7.0-experimental, 862f596): the values of its "PS5 Pro" graphics
  preset, translated to AMD with raise-only semantics and without the fields that lower textures or the picture, for
  V2.8's opt-in PS5 preset (`BOGDY_PRESET_PS5`, crates/bogdy-game src/preset_ps5.rs). A table of values; no code taken.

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
  decide together, in `shaders/replace-amd/07c93bfb77fecebb.compute.hlsl` behind `BOGDY_SHADOW_TILE_MERGE` (off).
- larp fad4e5d2 (#6555, vanya890, ows): streaming loads for unsent mip reads from upload memory.

V2.4 fork ports (GPL-3.0, adapted and renamed):
- VGLALALA/vodka-rdna 20b03d5 (v1.4.1-pre.2): FSR host resources found before the dispatch's transitions; the XeSS
  reactive mask (BOGDY_XESS_REACTIVE); crash diagnostic switches kept out of the warm manifest.
- MrEikka/jaxe 7f9a303 (v2026.12.13.1, GPL-3.0-or-later): "all remaining" mip, slice and plane ranges clamped;
  BOGDY_MESH_WAVE32; BOGDY_BARRIER_FENCE=precise (`analyze_barrier_uav_fences`, upstream #5513) in
  `crates/bogdy-shader/src/emit/lower.rs`.

V2.4 larp ports (LarpCity/larp, GPL-3.0, adapted and renamed):
- 5bbbfdb6 (#6659, RussianSanta12): yield, not park, on streaming-pool refusal streaks (BOGDY_REFUSAL_PARK=1: old).
- 0d8cd4ec (#3237, #3438, ExzoTikStyle): second chance for views without a resource that are asked for again.
- 35746f06 (#4871): negative ray TMin clamped in seven replacements of the AMD set.
- f93a07e9 (mynzjerko): legacy barriers hold the depth twins and owned textures they name.
- 29028088 (#6640) and 22e84b85 (#6448, yahiake): execution-only switches keep the warm manifest.

## Linux run scripts (V2.4, `linux/`)

- How the program runs under Proton (Wine paths, Proton choice, pressure-vessel paths, the Microsoft compiler
  download and its pinned SHA-256s, the log file) follows the `linux/` scripts and `LARP_LOG_FILE` of
  skuza-oss/vodka v0.7.3 (8ae22b02, GPL-3.0), which credit XiRIseven (#204), LarpCity and HadesX23 (#1103).
- Windows 11 reported to the program for AMD frame generation, and naming the GPU choice: from
  Mhyster/vodka-linux-amd (288b338, GPL-3.0) - Mhyster/vodka-linux-amd.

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
GPL-3.0 base programs and is listed as GPL-3.0 on that basis. This program is GPL-3.0-only as a whole (GNU GPL
version 3; files received as "GPL-3.0-or-later" keep that notice and are used here under version 3). "upstream" means the base programs listed at the
top of this file.

| Our file(s) | Origin | Author(s) | Licence | Version / commit |
|---|---|---|---|---|
| crates/bogdy-game/src/hooks.rs (`AimVignette`), apps/bogdy/src/hooks.rs (`aim_vignette`) | Darner `crates/darner-loader/src/vi_patch.rs` (git.gtahub.st/trustno1/Darner); effect from ZiZc3's VI-Patch for the PS5 build (ZiZc3/VI-Patch), by way of VIda | TrustNo1; ZiZc3 | GPL-3.0 | release v2026.12.04.01 |
| crates/bogdy-shader/src/emit/postfx.rs, crates/bogdy-gpu/src/shader_cache.rs (screen effects left out), crates/bogdy-shader/src/emit/mod.rs (`translate_plain` order) | Darner `crates/darner-shader/src/emit/postfx.rs`, `darner-gpu` `shader_cache`; Darner took it from VIda (`victory-shader` `emit`), the vignette from a VIctory-MTrv0-Ultra build (2026-11-29), the gradient after ZiZc3's VI-Patch "No Dark Edges" | TrustNo1; ZiZc3 | GPL-3.0 / GPL-3.0-or-later | release v2026.12.04.01 |
| crates/bogdy-game/src/prompts/font.rs | Darner (tyr0nsur/Darner) `crates/darner-game/src/prompts/font.rs` | tyr0nsur / TrustNo1 | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-loader/src/callhook.rs | Darner `darner-loader` `callhook.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/mouselook.rs, crates/bogdy-hle/src/native_actions.rs (map/menu mouse) | Darner `mousehook.rs` (mouse aiming, map and fwui hooks, defaults) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/menumouse.rs | Darner `gameinput.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/mnk.rs | Darner `mnk.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-gpu/src/hdr.rs | Darner / bandaid `hdr.rs` | TrustNo1; bandaid | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-gpu/src/watch.rs (`BOGDY_GUARD_HOT`) | Darner fork (`DARNER_GUARD_HOT`) | TrustNo1 | GPL-3.0 | commit de5c6f678 |
| crates/bogdy-shader/src/ir.rs (water mosaic fix) | Darner (`water_shading:CS_TransmissionVolumetrics_Tiled`) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (`BOGDY_BVH_FENCES`, builder atomic ordering) | VIctory-Belobug-AMD; Darner `builder_fences` | their authors; TrustNo1 | GPL-3.0 | 72e748ea; v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (NVIDIA host float forms, native med3 clamp) | longroad; VIctory-RTX; foxhound; Darner | their authors | GPL-3.0 | longroad 630bdb4, VIctory-RTX 7ef45ba4 |
| crates/bogdy-game/src/hooks.rs, apps/bogdy/src/hooks.rs (camera turn limit, `BOGDY_TURN_LIMIT`) | SAS CNF BOGDY LAUNCHER 1.4.2, via upstream #3362 | SASKOMANDO | GPL-3.0 | 3c3ed03 |
| apps/bogdy/src/weather.rs, crates/bogdy-game/src/hooks.rs (`Weather`) | sov87/bogdy-weather-fix (its patch targets `bogdy-dilih` `rel/1.2.2`) and upstream PR #3715 | sov87; maxdoorman | GPL-3.0-or-later | 4a675df |
| apps/bogdy/src/hooks.rs (slot changes / free-node test, #344) | upstream #709, based on lobomfz/VIctory-xmem#466; upstream ports by Kal0s-design and rinsrevenge | deebsy; vMohammad24 | GPL-3.0-or-later | upstream #709 |
| crates/bogdy-hle/src/modules/gameinput/haptics.rs | lobomfz/VIctory-xmem#273 `crates/victory-loader/src/haptics.rs` | lobomfz and contributors | GPL-3.0 | f9b5585 |
| crates/bogdy-hle/src/modules/gameinput/ps5_trigger.rs, crates/bogdy-hle/src/modules/gameinput/playstation.rs (light bar effects) | lobomfz/VIctory-xmem#273 `pad_effects.rs`, `dualsense.rs` | lobomfz and contributors | GPL-3.0 | #273 |
| crates/bogdy-hle/src/modules/gameinput/playstation.rs (DualShock 4 reading, rumble reports, CRC, tests) | FrancescoGelosoEterea/VIscosity `gameinput/hid.rs` | marquezini | GPL-3.0 | d8db7a0 |
| crates/bogdy-hle/src/speeddrop.rs (idea and offsets; own implementation) | Jarvis-69 21x9-custom fork `crates/*-hle/src/speedtex.rs` | Jarvis-69 | GPL-3.0 | 27fc426d |
| apps/bogdy/src/main.rs (mimalloc tuning), crates/bogdy-gpu/src/pipeline.rs (`BOGDY_SHED_DXIL`) | DarlingLucia (on the MiniXS v2.1 base; v2.1.1 low-spec preset) | DarlingLucia | GPL-3.0 | 03ad2d8 |
| crates/bogdy-gpu/src/cullfirst.rs (`DILIH_CULL_FIRST`, `cullwatch`), crates/bogdy-gpu/src/texevents.rs (`DILIH_FILLED_LEVELS`, `DILIH_FILLED_WATCH`) | DILIH | DILIH authors | GPL-3.0 | - |
| crates/bogdy-gpu/src/barriers.rs (same-sync merge, subsumption pass, test), crates/bogdy-gpu/src/host.rs (early copy drain), crates/bogdy-shader/src/emit/bitcode/opt.rs (`fold_simple_diamonds`) | OceanDrive (`victory-gpu` `barriers.rs`) | OceanDrive authors | GPL-3.0 | 58d4718b8b; 73a5cfdb78 |
| crates/bogdy-gpu/src/xefg.rs | MrEikka/jaxe `crates/jaxe-gpu/src/xefg.rs` | MrEikka | GPL-3.0 | - |
| crates/bogdy-gpu/src/antilag.rs (`BOGDY_ANTILAG_WITH_FG`, from its CHANGELOG findings) | LovelyCrybaby/thanos fork | LovelyCrybaby | GPL-3.0 | v5.6.0-rc3 |
| crates/bogdy-hle/src/modules/gameinput/playstation.rs (`Sent`: lost reports sent again), gameinput/ps5_trigger.rs (least vibration amplitude), gameinput.rs (`shutdown_after_crash`), crates/bogdy-loader/src/crash.rs (`set_on_unhandled`) | larp-amd, local branch `dualsense-fixes` (not published) | arthur-beelen, on iceboerg00/larp-amd | GPL-3.0 | - |
| crates/bogdy-gpu/src/dlssfg.rs (`BOGDY_FG_EVEN_START`) | larp-amd PR #1103 | iceboerg00 and contributors | GPL-3.0 | PR #1103 |
| crates/bogdy-gpu/src/host.rs (`BOGDY_SWAPCHAIN_WINDOW`, idea only; via our V2.1 170e6e18) | larp-amd PR #218 | iceboerg00 | GPL-3.0 | PR #218 |
| crates/bogdy-gpu/src/descriptor/slothold.rs (`BOGDY_SLOT_HOLD_INFLIGHT`), crates/bogdy-gpu/src/sampler.rs (`BOGDY_SAMPLER_SANITIZE`) (ideas only; own implementation, V2.8) | upstream larp PRs #6652 (descriptor slots freed after their fence) and #6531 (sampler descriptions in range) | upstream contributors | GPL-3.0-or-later | PR #6652; PR #6531 |
| crates/bogdy-gpu/src/residency.rs (`BOGDY_PAGING_HEARTBEAT`, `BOGDY_PAGING_SHED`), crates/bogdy-gpu/src/pipeline/make.rs (`BOGDY_PRELOAD_CARD_TENTHS`), crates/bogdy-gpu/src/pipeline/created.rs (`BOGDY_DRAWN_CAP`) (ideas only; own implementation, V2.8) | vodka-rdna 5db0808 (bounded paging wait, shed), f48ed06 and 626d01d (preload stops at a share of the card's budget), DRAWN_CAP | VGLALALA and contributors | GPL-3.0 | 5db0808; f48ed06; 626d01d |
| crates/bogdy-gpu/src/barriers.rs (`BOGDY_ALIAS_INIT`), crates/bogdy-gpu/src/host.rs (`BOGDY_LINE_WAIT_UNLOCK`) (ideas only; own implementation, V2.8) | mothercore (ALIAS_INIT; issue #15, submission lock across the line wait) | mothercore authors | GPL-3.0 | - |
| V2.8 wave A, ideas read and not taken as code: Dagorhir (AGPL-3.0) and vkd3d-proton (LGPL-2.1) were read for the hang study only; no code of either is in this repository | - | - | - | - |
| crates/bogdy-gpu/src/fgpause.rs (`BOGDY_FG_PAUSE_SPEED`, idea only; own implementation, V2.7) | vodka-rdna v1.4.1 (`LARP_FG_PAUSE_SPEED`) | VGLALALA | GPL-3.0 | v1.4.1 |
| shaders/replace-amd/002e93a6cc2aa355, 0e64f14fae060d04, 559d9f0184e15fe3, 96ccb14ef981fd85, dbdbf36298727135 `.compute.hlsl` (group barrier before the shared tile read, V2.8), crates/bogdy-shader/tests/shadow_ray_tile_sync.rs | larp #313 | Sophia (TaylorIsBlue) | GPL-3.0-or-later | 5c252054e |
| crates/bogdy-gpu/src/rt/hold.rs (`BOGDY_RT_HOLD_FRAMES`, idea only; own implementation, V2.8) | vodka-rdna aa1e59c (from port-gellhorn 387dc775) and 55f401a | VGLALALA; port-gellhorn authors | GPL-3.0 | aa1e59c, 55f401a |
| crates/bogdy-gpu/src/dlssfg/hold.rs (`BOGDY_FSR_FG_HOLD_FRAMES`, idea only; own implementation, V2.8) | clancy-larp 7ec7b57 (idea of vodka-AMD 80ed268) | their authors | GPL-3.0 | 7ec7b57 |
| crates/bogdy-gpu/src/fsrfg_proxy.rs (no AMD swap chain when frame generation is fixed off, idea only, V2.8) | vodka-rdna 001fa6e (#322/#162) | hombx | GPL-3.0 | 001fa6e |
| crates/bogdy-gpu/src/rt.rs (`BOGDY_RT_SCRATCH_BARRIERS`, idea only; own implementation, V2.8) | Revive #82 | VictoryX-dev; Szabolcs05 | GPL-3.0 | 6c60b42 |
| crates/bogdy-shader/src/emit/bitcode/opt.rs (`BOGDY_AMD_WAVE_GUARDS`, idea only; own implementation, V2.8) | larp-amd 9fc9808c, via Revive 15e0e1b (#132) | iceboerg00 | GPL-3.0 | 9fc9808c |
| crates/bogdy-shader/src/emit/lower.rs (`BOGDY_WAVE32_LANE_MASK`, idea only; own implementation, V2.8) | vodka-rdna c5b65d7, from larpcity/larp#2257 | LiquidChrist; popgirl993 | GPL-3.0 | c5b65d7 |
| crates/bogdy-shader/src/emit/by_hash.rs, crates/bogdy-shader/src/emit/lower.rs (`BOGDY_FIRE_HELPERS`, V2.8) | idea only, no code taken: Dagorhir c2516b3 (`fire_list`); the program hashes and the helper-lane fix are facts, the code is ours | Dagorhir authors | AGPL-3.0 (not copied) | c2516b3 |
| crates/bogdy-gpu/src/pipeline/make.rs (`BOGDY_AMD_LEAVE_OUT_FROGSWATER` program list, V2.8) | the program list from the vodka-rdna issue #331 report (no code) | its reporter and the vodka-rdna maintainers | GPL-3.0 | issue #331 |
| crates/bogdy-gpu/src/fsr.rs (`BOGDY_UPSCALER_PAUSE_RESET`, idea only; own implementation, V2.8) | clancy-larp e942f82 (`CLANCY_UPSCALER_PAUSE_RESET`) | ka1qux | GPL-3.0 | e942f82 |
| crates/bogdy-gpu/src/pipeline/make/meshwarm.rs (`BOGDY_MESH_WARM`, idea only; own implementation, V2.8) | clancy-larp f3a455a (`CLANCY_MESH_WARM`) | ka1qux | GPL-3.0 | f3a455a |
| crates/bogdy-gpu/src/heappass.rs, crates/bogdy-gpu/src/draw.rs (`BOGDY_HEAP_PASS_HELPERS`, idea only; own implementation, V2.8) | vodka-rdna v1.4.1-pre.4 (heap pass helper threads) | VGLALALA | GPL-3.0 | c5764df |
| apps/bogdy/src/subrender_order.rs (`BOGDY_SUBRENDER_ORDER`, idea only; own implementation, V2.8: long render phases taken first, two threads kept in the title's order) | clancy-larp (render-phase take order) | clancy-larp contributors | GPL-3.0-or-later | c36dc89, 43b986f |
| apps/bogdy/src/phase_queue.rs, crates/bogdy-game/src/hooks.rs `PhaseJobs` (`BOGDY_PHASE_QUEUE_WAIT`, `BOGDY_LIGHTING_FIRST`, V3.1: a full render job ring waits for room; lighting taken first) | Jarvis-69/vodka-rdna2-21x9 | Edynu | GPL-3.0-or-later | 5ef57496, cf1d4470, c13de056 |
| crates/bogdy-gpu/src/rt.rs (`BOGDY_RT_FULL_TLAS`, V3.1: on Radeon the TLAS is rebuilt whole instead of refit; adapted) | skuza-oss/vodka c7ea370 (after skuza-oss/vodka#3699 by Vados2343) | skuza-oss/vodka contributors; Vados2343 | GPL-3.0 | c7ea370 |
| crates/bogdy-gpu/src/rt.rs, crates/bogdy-gpu/src/barriers.rs (`BOGDY_RT_BUILD_STAGE_BARRIER`, idea only; own implementation, V3.1: the barrier after RT builds waits only for the RT and compute stages) | vodka-rdna PR #394 | VGLALALA and contributors | GPL-3.0 | PR #394 |
| crates/bogdy-gpu/src/sparse.rs (`BOGDY_RT_DEFER_UNMAP`, V3.1: RT chunks are not mapped to NULL while their buffer lives) | Jarvis-69/vodka-rdna2-21x9 4c4bb6e4 (from MiniXS 2.2.0-rc.8 #687) | Edynu (Jarvis-69); MiniXS authors | GPL-3.0-or-later | 4c4bb6e4 |
| crates/bogdy-gpu/src/poolheap.rs (`BOGDY_ALIAS_HEAP_MAX_MB`, idea only; own implementation, V3.1: alias pool heaps of at most 512 MB) | vodka-rdna PR #441; Zalthor c020da7 | Zalthor | GPL-3.0 | PR #441; c020da7 |
| crates/bogdy-gpu/src/pipeline/make.rs (`BOGDY_MESH_CONSERVATIVE`, V3.1, idea of our PR #334) | VIctory Bogdy PR #334 | hombagay | GPL-3.0 | PR #334 |
| scripts/ENV_AMD.ps1, scripts/default-settings.ini, crates/bogdy-hle/src/settings.rs, linux/env_amd.sh (host ray tracing off, HUD-less frame generation, the Bogdy generator on RX 9000), crates/bogdy-gpu/src/fsrfg.rs, dlssfg.rs (HUD-less picture at the window's size) (3.1.1) | VIctory Bogdy PRs #491, #495, #503, #536 | HombaGay | GPL-3.0 | PRs #491, #495, #503, #536 |
| `BOGDY_PREMAKE_HEAPS` on 12 GB cards, the 5 s log counters, docs of `BOGDY_FG_OWN_MULTI_MIN_FPS` (3.1.1) | VIctory Bogdy PRs #517, #518, #519 | Habluer | GPL-3.0 | PRs #517, #518, #519 |
| crates/bogdy-gpu (DRED names the programs of a list outside the failed submission, V3.1) | VIctory Bogdy PR #399 | swifter | GPL-3.0 | PR #399 |
| crates/bogdy-gpu/src/indirect.rs (`BOGDY_INDIRECT_SPLIT_V30`), crates/bogdy-gpu/src/shader_cache.rs and apps/bogdy/src/translate/prepare.rs (translations kept across updates), V3.1 | VIctory Bogdy PRs #349 and #338 | Rarted | GPL-3.0 | PR #349; PR #338 |
| crates/bogdy-hle/src/modules/gameinput (lost pad reports sent again, pad freed after a crash), V3.1 | VIctory Bogdy PR #115 | OddPenguin | GPL-3.0 | PR #115 |
| crates/bogdy-gpu/src/overlay/perf.rs (F9 words through the catalog), locales/fr.json (French), V3.1 | VIctory Bogdy PRs #106, #108 and #112 | Katana | GPL-3.0 | PR #106; PR #108; PR #112 |
| crates/bogdy-gpu/src/shader_cache.rs, crates/bogdy-pipeline/src/cache.rs (a failed write never keeps a failed translation), crates/bogdy-shader/src/emit/by_hash.rs (sun tile edits) | Whiskey v0.1.1 | frizzynero (nerofrizzy) | GPL-3.0-or-later | v0.1.1 |
| shaders/replace-amd-lod-depth (13 LOD crossfade pixel programs, depth reject instead of discard; `BOGDY_LOD_DEPTH_REJECT`, off), V3.1 | VIctory Bogdy PR #403 (#303) | DominickDuh | GPL-3.0 | PR #403 |
| shaders/replace-amd-lod-depth (form `AMD_VARIANT_LOD_WHOLE`, folder `lod-whole`, `BOGDY_RDNA3_LOD_WHOLE`), V3.1 Deluxe | the same sources (PR #403); which programs hang and that no form of rejection is safe: issues #490, #303, #421 | DominickDuh; quiet_orbit; panvarg | GPL-3.0 | PR #403 |
| shaders/replace-amd/002e93a6cc2aa355, 07c93bfb77fecebb, 0e64f14fae060d04, 96ccb14ef981fd85, b1eb5db361c10621, c07823591d4c66c0, dbdbf36298727135 `.compute.hlsl` (shadow atlas byte layout, slot ballot reuse), crates/bogdy-shader/tests/shadow_atlas.rs, V3.1 Deluxe | VIctory Bogdy PR #502 (#278, #37) | HombaGay | GPL-3.0 | 50da8e48 |
| crates/bogdy-gpu/src/shader_pack.rs (`BOGDY_SHADER_PACK`, idea only; own implementation, V2.8) | vodka-rdna cache-v06 shader packfile | VGLALALA | GPL-3.0 | 42518f3; e7b9ed7 |
| crates/bogdy-hle/src/world.rs, crates/bogdy-hle/src/modules/gameinput/record.rs, crates/bogdy-hle/src/modules/gameinput/script.rs (`w`, `until-world`, `shot`, `mark`, `done`), scripts/ROUTE_TEST.ps1 (method), scripts/route-test-example.txt (V2.8 repeatable test route; ours records the joined pad and keeps the frame CSV untouched) | vodka-rdna repeatable test route (`LARP_INPUT_RECORD`, `test-route.ps1`) | VGLALALA and contributors | GPL-3.0 | c3326b5, 14f0cd4, 9d43c75, 8dda648 |
| shaders/replace-amd (12 programs, `AMD_VARIANT_HIT_GUARD`, `BOGDY_RT_HIT_GUARD`, V2.8) | vodka-rdna guarded replacement shaders (committed-hit reads behind the hit test), after skuza-oss/vodka#3699 by Vados2343 and LiquidChrist's analysis | VGLALALA; Vados2343; LiquidChrist | GPL-3.0 | 14e5066 |
| shaders/replace-amd/02737aba304c298a.compute.hlsl (`AMD_VARIANT_HIT_GUARD`, V2.8) | skuza-oss/vodka "Guard triangle-only ray query reads across replacement shaders" (#3699) | skuzadev; Vados2343; LiquidChrist | GPL-3.0-or-later | d6710c4 |
| crates/bogdy-gpu/src/pipeline/compiler_guard.rs, crates/bogdy-gpu/d3d12ma/seh_guard.c | larp-amd AMD compiler guard, via upstream bbd26617 (v1.2.3) | iceboerg00 | GPL-3.0 | fdfe2bd |
| crates/bogdy-gpu/src/host.rs (scheduling and hitch counters), crates/bogdy-shader/src/emit/by_hash/whole.rs (megafist-dragon rule, BOGDY #468) | recompdev fork | recompdev; megafist-dragon | GPL-3.0 | v0.1.0; 94e3ef88 |
| crates/bogdy-gpu/src/pipeline/manifest.rs | larp `pipeline/manifest.rs` (gamingwithhomie69) | gamingwithhomie and contributors | GPL-3.0-or-later | - |
| crates/bogdy-gpu/src/submitahead.rs, crates/bogdy-gpu/src/queue.rs (`Ahead`) | upstream PR #5706 | upstream contributors | GPL-3.0-or-later | PR #5706 |
| crates/bogdy-hle/src/modules/gameinput/taps.rs | upstream | upstream contributors | GPL-3.0-or-later | a5be5808 |
| crates/bogdy-game/src/prompts/hook.rs (`InMemory::parse` refuses a wrapping address span, V2.8) | upstream larp `fix(prompts): refuse an in-memory movie address whose span wraps` | amazedturnip | GPL-3.0-or-later | 41387cbdd |
| apps/bogdy/src/mods.rs | upstream `apps/*/src/mods.rs` (the `mods\` loader only) | upstream contributors | GPL-3.0 | - |
| VIctory V2.5 incorporates GPL work from the RDNA/AMD upstream base: crates/bogdy-gpu/src/pipeline/make.rs (AMD leave-out list), crates/bogdy-gpu/src/draw.rs, crates/bogdy-gpu/src/shadow.rs (zeros for unset views, views cut to their copy), crates/bogdy-gpu/src/heaps.rs and prio.rs (zero heaps, residency priorities), crates/bogdy-gpu/src/pipeline (pipeline family) | upstream RDNA/AMD base | upstream contributors | GPL-3.0 | - |
| crates/bogdy-gpu/assets/bogdy-vi-wordmark.rgba, crates/bogdy-gpu/assets/splash-wordmark.png, packaging/bogdy-menu-theme/ (lettering drawn by scripts/art/overlay_brand.py and scripts/art/splash_brand.py; no font file ships) | Inter Bold | The Inter Project Authors | SIL OFL 1.1 | - |
| crates/bogdy-ultrawide/ | VI-Ultrawide (outcome/VI-Ultrawide), see crates/bogdy-ultrawide/CREDITS.txt | outcome (LICENSE: PicaroDL) | MIT (crates/bogdy-ultrawide/LICENSE) | v0.1.11, b97f616 |
| crates/bogdy-hle/src/crashguard.rs, crates/bogdy-hle/src/recguard.rs, apps/bogdy/src/hair.rs (V2.6, AMD only; switches renamed `BOGDY_CHILD_GUARD`, `BOGDY_RECORD_GUARD`, `BOGDY_AMD_HAIR_SUN_SHADOW`) | a GPL-3.0-or-later fork of larp-frontier (CuddlyBlanket), files crates/larp-hle/src/crashguard.rs, crates/larp-hle/src/recguard.rs and apps/larp/src/hair.rs; the record-set guard was originally written for GIMZZY larp V4 (GPL-3.0-or-later) | the fork's authors; CuddlyBlanket; GIMZZY | GPL-3.0-or-later | engine source v0.6.3 (e605cbd) |
| crates/bogdy-gpu/src/host.rs (submission list reserve) | skuza-oss/vodka 68bff35, adapted from akaydesu (skuza-oss/vodka#4159) | skuza and contributors; akaydesu | GPL-3.0 | v0.8.0 |
| crates/bogdy-gpu/src/tablefill.rs (`will_write`/`written` fast path) | skuza-oss/vodka aba9afc | skuza and contributors | GPL-3.0 | v0.8.0 |
| crates/bogdy-gpu/src/mips.rs, mips/cpu_mip_tests.rs (`BOGDY_MIP0_ONCE`, `cpu_mip0`) | skuza-oss/vodka 3377e4e, adapted from EmanuelErnesto in larp-more-better#219 (9e8c02b) | skuza and contributors; EmanuelErnesto | GPL-3.0 / GPL-3.0-or-later | v0.8.0 |
| crates/bogdy-gpu/src/mips.rs, mips/*_tests.rs (per-slice completion masks) | skuza-oss/vodka a39824e, from fantastic-candy (skuza-oss/vodka#2764, 60dae47) | skuza and contributors; fantastic-candy | GPL-3.0 / GPL-3.0-or-later | v0.8.0 |
| crates/bogdy-hle/src/modules/dstorage.rs (`BOGDY_DSTORAGE_DIRECT_MIP`, `check_file_range`) | skuza-oss/vodka 7971c01, adapted from EmanuelErnesto in larp-more-better#219 (1b361fb) | skuza and contributors; EmanuelErnesto | GPL-3.0 / GPL-3.0-or-later | v0.8.0 |
| crates/bogdy-gpu/src/shadow.rs, crates/bogdy-gpu/src/watch.rs (reusable refresh lists, FastSet/FastMap ranges) | skuza-oss/vodka b867175, selective port of Finesse9x (skuza-oss/vodka#4270, 71c72d6) | skuza and contributors; Finesse9x | GPL-3.0 | v0.8.0 |
| crates/bogdy-gpu/src/list/thin.rs (`BOGDY_THIN_STEAL_SMALLEST`, `claim_pending`) | skuza-oss/vodka 86f9bf3 (steal-smallest part only) | skuza and contributors | GPL-3.0 | v0.8.0 |
| crates/bogdy-gpu/src/resource.rs (`BOGDY_LAYOUT_CACHE`, layout shards) | skuza-oss/vodka a389ba2, adapted from joshdude/PengVIn (9293224) | skuza and contributors; joshdude | GPL-3.0 / GPL-3.0-or-later | v0.8.0 |
| crates/bogdy-hle/src/pengvin/ (atpool.rs, watchdog.rs, constheap.rs, scenequeue.rs), apps/bogdy/src/hooks.rs (`render_pool_floor`), crates/bogdy-formats/src/xma.rs (`Bands`, band tables once per rate) (V2.8, AMD only; switches `BOGDY_AT_POOL_GROW`, `BOGDY_HOLD_WATCHDOG`, `BOGDY_CONST_HEAP_OVERFLOW`, `BOGDY_SCENE_QUEUE`) | PengVIn (Radicle rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b), files crates/pengvin-loader/src/at_pool.rs, watchdog.rs, constant_heap.rs and pool_sizes.rs at bd66bedc; community patches 973e0a694e (scene queue, by alien) and a428b146a9 (XMA tables, by sn0w), unmerged there and re-done here; the watchdog hold credited there to the pengvin-linux-nvidia branch Kowalski (9220ec9, ee05f0e, 6898c7a), its 300 s check found by Sqaarf. Nothing taken from the parts PengVIn's THIRD-PARTY.md marks as Hufflez's (no licence) | PengVIn; alien; sn0w; Kowalski branch authors; Sqaarf | GPL-3.0-or-later | bd66bedcb0c3 (2026-12-19) |
| crates/bogdy-hle/src/pengvin/poolfull.rs (`BOGDY_POOL_FULL_RETURN`, V3.1 Deluxe, AMD only) | larp-more-better `apps/larp/src/poolfull.rs` and its table in `crates/larp-game/src/hooks.rs` | larp-more-better contributors | GPL-3.0 | - |
| crates/bogdy-hle/src/pengvin/cbufguard.rs (`BOGDY_CBUF_GUARD`), jobcontexts.rs (`BOGDY_JOB_CONTEXTS`) and the interior bounds of titleguards.rs (`BOGDY_TITLE_GUARDS`) (V3.1 Deluxe, AMD only) | PengVIn `crates/pengvin-game/src/x3d_fixes.rs`, there ported from mythical-larp and VIne-xmem; the job contexts' call from larp-more-better `jobpool.rs` | PengVIn contributors and those authors | GPL-3.0-or-later | - |
| crates/bogdy-hle/src/pengvin/jobworkers.rs (`BOGDY_JOB_IDLE_FIRST`), spinfixes.rs (`BOGDY_SPIN_FIXES`), cullarea.rs (`BOGDY_CULL_AREA_F64`), phoneexposure.rs (`BOGDY_PHONE_EXPOSURE`) (V3.1 Deluxe, AMD only) | PengVIn `job_workers.rs`, `spin_fixes.rs`, `cull_area.rs`, `phone_exposure.rs`; the original spin fixes from larp-more-better | PengVIn contributors; larp-more-better contributors | GPL-3.0-or-later / GPL-3.0 | - |
| crates/bogdy-gpu/src/overlay/splash.rs (`BOGDY_SPLASH`, 3.1.1 Deluxe: the start picture's composition and timing, done again; the emblem is VIctory Bogdy's own) | PengVIn `splash.rs`, `splash_layout.rs` | PengVIn contributors | GPL-3.0-or-later | - |
| apps/bogdy/src/subrender.rs, crates/bogdy-game/src/subrender.rs (`BOGDY_TITLE_ASYNC`, V3.1 Deluxe: context numbers, async slots and state records for the title's own async compute with more than five recording threads) | PengVIn `crates/pengvin-game/src/recording_threads` | PengVIn contributors | GPL-3.0 | - |
| crates/bogdy-gpu/src/host.rs (`DredGate`, `fail_after`, DRED retry; V3.0 `BOGDY_DRED_GATE`) | vodka-rdna 502b252, after skuza-oss/vodka 03bb7da and 2839869 (with their unit tests) | skuzadev; vodka-rdna maintainers | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/barriers.rs, host.rs (`card_copy_before/after`, V3.0 `BOGDY_CARD_COPY_BARRIERS`) | vodka-rdna 6a711dc (barrier part only, not the Rain fix), after skuza-oss/vodka's falling rain fix | skuzadev; vodka-rdna maintainers | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/rt.rs (V3.0 `BOGDY_RT_SCOPED_BARRIERS`, `BOGDY_RT_UNSUBMITTED_GUARD`) | vodka-rdna 48db7fe and 5544554, after skuza-oss/vodka 60e4ffd and 07bf934 (#3295) | skuzadev; vodka-rdna maintainers | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/pager.rs (V3.0 `BOGDY_PAGER_READ_HOLD`) | vodka-rdna 10d6e2a, after skuza-oss/vodka c21b51c (#4232); same fix as larp #368 | v8816; vodka-rdna maintainers | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/slotfree.rs, submitahead.rs (V3.0 `BOGDY_SLOT_TWO_PHASE`) | vodka-rdna e8b3277, after skuza-oss/vodka 8df4d24 | skuzadev; vodka-rdna maintainers | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/host.rs (fence `u64::MAX` = device lost, relay worker), draw.rs and indirect.rs (direct Dispatch clamp to 65,535; three more split indirect passes) | skuza-oss/vodka d0ac26f (larp #369) and 8df4d24; vodka-rdna 02c46ad after skuza-oss/vodka #4224 (larp #426) | skuzadev; VGLALALA; Vukolak; CoverRat | GPL-3.0 | V3.0 |
| crates/bogdy-hle/src/settings.rs (V3.0 `BOGDY_DEFER_UPSCALER_RESET`) | vodka-rdna 3c38fcc (`LARP_DEFER_UPSCALER_RESET`), adapted to our rows | lalatarkas | GPL-3.0 | V3.0 |
| crates/bogdy-gpu/src/cardmem.rs, crates/bogdy-hle/src/settings/menu.rs (V3.0 `BOGDY_UPSCALER_VRAM_REFUSE`) and make.rs (`BOGDY_AMD_LEAVE_OUT_FROGSWATER=3`) | ideas and data only, no code: skuza-oss/vodka issue #3340 (hodenbaer), vodka-rdna issues #346 and #340 | their reporters | GPL-3.0 | V3.0 |

Portions ported from a GPL-3.0-or-later fork of larp-frontier (CuddlyBlanket),
engine source v0.6.3 (e605cbd), files crates/larp-hle/src/crashguard.rs,
crates/larp-hle/src/recguard.rs and apps/larp/src/hair.rs.
The record-set guard was originally written for GIMZZY larp V4 (GPL-3.0-or-later).
Modified for VIctory Bogdy (renamed crates and switches, AMD only). GPL-3.0-or-later.

Short references such as "upstream #1234" or "upstream 94e3ef8" left in comments point to pull requests and
commits of the base programs above.

Contributions: framepace (pull requests #152-#158 to ByBogdy/victory-bogdy: comparison sampler fix and its tests,
input script world/repeat steps), kept with their authorship in the Git history.

V3.0 open-source publication: the whole source (engine, launcher, Bogdy Menu) is published at
git.victorybogdy.com/victory-bogdy under the licences stated in each repository. The engine runs on Windows and,
through Proton (vkd3d-proton, Valve and contributors, LGPL-2.1; umu-launcher, GPL-3.0; none of them is bundled or
linked), on Linux; `linux/` is the project's own port of the Windows start scripts, built on the upstream vodka
`linux/` scripts credited above. The binary-only SDK files of AMD (FidelityFX), Intel (XeSS) and Microsoft (DirectX
Agility SDK, the Microsoft shader compiler that `linux/setup.sh --install-compiler` fetches from Microsoft, checked by
SHA-256) are not in the source repository and are never modified; their licence texts are in `packaging/licenses/`.
Code of GPL-2.0 projects (RPCS3, Dolphin, PCSX2) is never taken, only ideas; Xenia (BSD-3-Clause) may be adapted
with credit in the entry that uses it.

The whole program is distributed under the GNU General Public License, version 3 only (SPDX: GPL-3.0-only; see
LICENSE). Several of the programs it is based on state "GPL-3.0" without "or any later version", so the whole is
not offered under a later version. Copyright and license notices inside the source files are kept as received.
The notices of the permissive-licence code compiled into the program (Rust crates, libdeflate, Opus, D3D12 Memory
Allocator, VI-Ultrawide) are reproduced in THIRD_PARTY_NOTICES.txt.
Bundled third-party libraries keep their own licenses: third-party/libdeflate-1.27 (MIT), third-party/opus-1.5.2 (BSD),
crates/bogdy-gpu/d3d12ma (D3D12 Memory Allocator, MIT), crates/bogdy-gpu/d3d12ma/agility-1.620.2 (DirectX Agility SDK
1.620.2 headers d3d12.h, d3dcommon.h, d3d12sdklayers.h and dxgiformat.h, unchanged, Microsoft, MIT).
The release package also ships, unchanged, files of Microsoft (DirectX Agility SDK), AMD (FidelityFX SDK / FSR),
Intel (XeSS SDK), SDL 3 and, when included, Bogdy Menu (MIT); their licences are in the package's licenses\ folder
and listed in licenses\THIRD-PARTY.txt. The Visual C++ runtime is not included (licenses\VCRedist-NOTICE.txt).

## Sources of ported code (moved here from source comments)

- `crates/bogdy-formats/src/bcpack.rs`: state. See @wish131400's single-block streams (larpcity/bogdy#1855) and
- `crates/bogdy-formats/src/bcpack.rs`: @SergeAx's fast-bcpack decoder (skuza-oss/vodka#470).
- `crates/bogdy-formats/src/bcpack/tests.rs`: (larpcity/bogdy#1855), via @SergeAx in skuza-oss/vodka#470, GPL-3.0-or-later.
- `crates/bogdy-formats/src/bcpack/tests.rs`: SergeAx/vodka @ f099b08011fc508d6c58969e36fb8616b28046ce, crates/bogdy-formats/src/bcpack.rs#L50-L62
- `crates/bogdy-formats/src/texture.rs`: Each thick slab repeats the whole chain (oVolkra, VODKA #991,
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#4123). Thin layouts have one depth slice per slab.
- `crates/bogdy-formats/src/texture.rs`: Multi-threaded row-band detile for large (>= 16 MiB) mips (`larpcity/bogdy#3635`).
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#3845. Per 16-slice slab, addrlib places one 64 KiB
- `crates/bogdy-formats/src/texture.rs`: Altroo's compiled addrlib case on larpcity/bogdy#4123. Coordinates
- `crates/bogdy-gpu/src/cardmem.rs`: (LarpCity PR #5691.)
- `crates/bogdy-gpu/src/cardmem.rs`: LarpCity PR #5691: the streaming pressure.
- `crates/bogdy-gpu/src/descriptor/host.rs`: VGLALALA/bogdy-rdna 1d86ea3. Keep the original flags and slot tracking:
- `crates/bogdy-gpu/src/dlss.rs`: Adapted from ZerefDragnee1l's LarpCity #1558. The title can leave the
- `crates/bogdy-gpu/src/fillclose.rs`: Adapted from SnakeD's larpcity/bogdy #5409 (07309a08, GPL-3.0-or-later).
- `crates/bogdy-gpu/src/heaps.rs`: Isolate the buffer part of iguessrob's LarpCity #4574, following Fr4nzz's
- `crates/bogdy-gpu/src/heaps.rs`: (LarpCity PR #5691: HEAP on a large card, SMALL_CARD_HEAP under 10 GiB.)
- `crates/bogdy-gpu/src/host.rs`: Only GPU work is joined (Xyzstk, larpcity/bogdy#3392). Each CardRange
- `crates/bogdy-gpu/src/host/card_compare_tests.rs`: The two declaration densities from Xyzstk's larpcity/bogdy#3392.
- `crates/bogdy-gpu/src/mips.rs`: does not stall on D3D12MA::CreateResource (larpcity #3092).
- `crates/bogdy-gpu/src/mips/maintenance.rs`: Adapted from MrHumanRebel's BOGDY #947 (LarpCity #5698, 660b25f9,
- `crates/bogdy-gpu/src/ownedslab.rs`: Owned-copy slab placement defaults on (VGLALALA, bogdy#1634).
- `crates/bogdy-gpu/src/ownedslab.rs`: 4 MiB copy heaps whose freed ranges are placed again, cleared first
  (`BOGDY_COPY_SLAB_REUSE`), from the idea and measurements of VODKA v0.7.7 (not its code).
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
- `crates/bogdy-hle/src/modules/dstorage.rs`: V2.8, the title's Submit wakes the workers only when it added reads or
  reads still wait (`submit_wakes`). Adapted from vodka-rdna b9378de (skuzadev, GPL-3.0), itself after recompdev/tequila
  v0.3.0 49973e7 (GPL-3.0) and larp-more-better (GPL-3.0-or-later).
- `crates/bogdy-gpu/src/host.rs`: V2.8, DRED off by default on AMD (`BOGDY_AMD_DRED`), as Clancy 1.10 7011a6a did for
  the frame rate it cost (idea only; own code: the one start after a device removal records it).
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
- `crates/bogdy-shader/src/structure.rs`: the ITE memo's largest size of 2^18 slots (4 MiB) follows Project ReVIve #97
  (64adf28, GPL-3.0); own code (V2.8).
- `crates/bogdy-ultrawide/CREDITS.txt`: VODKA's ultrawide support (launcher: Graphics > Ultrawide, or BOGDY_ULTRAWIDE=1)
- `shaders/replace/0aa7934094794dbf.compute.hlsl`: Adapted from iws322112, LarpCity #183 via lucasreis1, bogdy-rdna #51.
- `shaders/replace-amd/0aa7934094794dbf.compute.hlsl`: the same program, copied for the AMD set (V2.5; used only under Wine).
