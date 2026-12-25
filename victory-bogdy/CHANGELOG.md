# Changelog

All notable changes to VIctory Bogdy. Credits for the programs this one is based on, and for every piece of
ported code, are in [NOTICE.md](NOTICE.md); their own history stays in their repositories and in this
repository's Git history.

## [3.1.1] - 2026-12-23

**3.1.1 Deluxe.** AMD only. Meant to hang and close less often than V3.0 and V3.1; no hang is claimed as cured. The first
start prepares some shaders again. Quality is not lowered: textures, mips, distance, shadows, sharpness and FSR stay as they
were; the one exception is the RX 7000 repair below, whose cost to the picture is written there. An update keeps the
player's settings, but for two one-time changes to `settings.ini`, each with a copy: rows missing from a nearly empty file,
and `fsr_hudless = off` on an RX 9000. What is off by default below is there to be tested and is no gain of this version.
Not repaired: blurry textures after a long play, the slowdown after some hours and faded reflections.

In this project's tests on one PC (RX 9060 XT) it is smoother than V3.1.0, with fewer hitches and better worst moments; the
average frame rate hardly changes.

Taken over from pull requests of this project, read line by line: #491, #495, #502, #503 and #536 by HombaGay; #517, #518 and
#519 by Habluer. The RX 7000 programs build on #403 by DominickDuh. The credits of every ported piece are in NOTICE.md.

Player's notes: docs/releases/v3.1.1.en.md and v3.1.1.es.md.

### The changes one by one

### Added

- "Highest quality", a value of the image preset row (F10 and launcher, AMD): light, particles, skin, water, relief and
  shadows at high, reflections at medium, rendered at ultra quality, by the card's memory and generation. It only raises, it
  never changes settings.ini, and another value brings back what was there at the next start. It is a choice, never the
  default. It costs some smoothness. While FPS mode is on it raises nothing. The steps for other cards are estimates, and
  the log says so. Seen in the game on one RX 9060 XT 16 GB, by day, by night, indoors and in a car, without faults.
- First installs on Radeon RX 6000 and newer with more than 8.5 GB start with a sharper picture:
  FSR at ultra quality, ray tracing full, the title's own shadows (high) and motion blur, reflections at
  medium, 2x frame generation; 2560x1440, or 1920x1080 on a screen of 1080 lines or fewer; HDR when Windows has it on. Smaller, older or unknown cards get V3.1.0's picture. An existing settings.ini
  keeps its own. What it costs against V3.1.0's first settings has not been measured.
- Off by default, AMD, for tests, none measured in the game: `BOGDY_SUBMIT_AHEAD_SPLIT=1` lets submissions sent by
  submit ahead go to the card in groups as they are prepared; `BOGDY_ASYNC_OVERLAP=1` and `BOGDY_TITLE_ASYNC=1` for the
  compute queue, with a log line of the time both card queues work at once.
- With `BOGDY_CARD_TIMES=1` the log says why the card had nothing to run, by where the next submission was meanwhile.

### Changed (smoothness)

- AMD cards, on by default with submit ahead: the first translated lists of a submission go to a card with nothing to run
  while the rest are translated (`BOGDY_SUBMIT_EARLY`; `0` sends every submission whole, as V3.1.0). In this project's
  tests it gives fewer hitches and better worst moments, with nearly the same average frame rate.
  - What waits for a number of submissions (title lists taken for abandoned, the sweep's lag, reused copy memory, the
    hold) counts the title's calls and not their parts, so it lasts as long as before.
    Writes in place into the title's graphics heap and buffer objects wait for a call's last part, as for a whole call.
  - It turns itself off for the run, and the log says so, if a part ever goes out of order or the title sends a list
    that had been given up. It is off in the safe start after a loss of the card.

### Changed (memory)

- AMD, off by default (`BOGDY_LIST_FENCE_CAP_MB=auto`): what the world's loading lets go no longer waits for title lists
  opened in the menu and never sent. In V3.1 those lists hold a good part of the card's memory for a while after the
  loading. With the switch they are given up once a sixteenth of the card's budget waits (384 MB to 1 GB), with the checks of the object cap and only after 2,048 submissions. A
  list given up that the title sends after all is not drawn. The effect of the cap has not been measured in play.
- AMD, off by default (`BOGDY_PIPELINE_UNSEEN=release`): graphics pipelines never drawn on this PC (most of them) are made
  at the start and let go instead of being kept. Not measured. A first draw with one makes it again from its cached blob
  and waits for it; past 24 ms of such waits in a frame, world geometry is not drawn until a worker has made it, so it can cost smoothness and pop-in.
- AMD cards with a budget of 12 GiB or more, off by default (`BOGDY_VRAM_GUARD_ROOM=1`): the memory guard does not count
  the free room inside the texture heaps as used, so it does not empty the kept textures while there is room (#435). Its
  95% emergency line still goes by the raw use. Not measured in play. The guard's lines and the memory summary now say
  the free room of the texture and buffer heaps apart and how often the guard acted.
- The log names the layer's heaps whose creation took 20 ms or more (what it was for, size, thread, frame, where it was
  asked for), with a total when the game closes: to find the heap behind the long hitches. The card's copy of the
  title's own heap is not covered yet. No change of behaviour.
- The memory summary in the log also says the base frame rate, the PC's memory the card uses, what waits for title lists
  and which memory has grown most, and one warning is written when the base rate stays at half of the first ten minutes
  for a minute (#524). Log only. `BOGDY_MEMORY_RETREAT=1`, off by default and not measured in play: 30 s past the
  system's budget, memory is given back in order (what waits, empty heaps, compaction, kept textures), never resolution.
- Off by default (`BOGDY_COPIES_AT_TARGET=1`): a memory target under 80% of the budget also bounds the copies of title
  memory placed on the card (#456). It reaches whoever asks for less than 80%, the "8 GB" texture preset (75%) and the
  start script's `hang-retreat` (75%). What no longer fits is read from the PC's memory, which can lower the frame rate.
  Not measured in play.

### Changed

- A start picture ("by Bogdy") with a red loading bar, the shaders' count and the version, from the first picture until
  the game's own first screen; the loading card never shows beside it. `start_picture = off` or `BOGDY_SPLASH=0` leaves
  it out. Tried on the card outside the game, not yet in it. Composition after PengVIn's (NOTICE.md).
- The F10 menu, the F9 panel and the loading card are black, metal and dark red, with the BOGDY VI wordmark. No
  blur, no animation. What stands still on F9 is dimmer than its figures (OLED); `panel_shift` (off) moves it a
  few pixels every three minutes. F10 was tried in the game: its nine pages, and changes that stay saved.
- Spanish and French: the notes, states and key names F10 still said in English come from the catalogues.
- Bogdy Menu: the package brings the theme `victory_deluxe.ini`. A player who never chose a look starts with it;
  a chosen one is never touched. A version the launcher installed gets it only after a start from launcher 2.5.0
  or later has brought the player's own menu settings in.
- Experimental, off: `BOGDY_F10_WORKER=1` draws the F10 menu on a thread of its own.

### Fixed

- Ray tracing hangs (device lost, 0x887A0006) on Radeon cards from RDNA 2 on, aimed at #342 and #452 (first frame of the
  world with `host_ray_tracing = off`) and at the ones in missions, the bunker and the petrol station with ray tracing on.
  That these reads and loops are the cause is a deduction, for both groups, and weaker for the second, because V2.7 had the
  same unchecked reads. In this project's tests both versions lost the card at times when
  jumping straight to another area; the cause is not known. Missions, the bunker and the petrol station were not tried in those runs:
  - The thirteen replacement shaders that read a hit's instance, geometry and primitive without checking for a hit now use
    their corrected form by default (`BOGDY_RT_HIT_GUARD=0` goes back). V3.1.0 shipped that form turned off. With it, all 59
    ray programs of the AMD set read those only on a hit. Same picture.
  - Every ray loop of those 59 programs stops after 4095 candidates; 20 did before (`BOGDY_RT_CAND_CAP=0` removes the stop).
    A sun shadow ray it stops counts as shadowed, as one the game's own limit stops (the 20 `RTShadowTrace32` programs).
  - `host_ray_tracing = off` (settings.ini, F10 or `BOGDY_RT`) runs as the lowest ray-tracing preset also when the game is not
    started by our scripts. `VICTORY_RT_TRUE_OFF=1` keeps the full off. RDNA 1 is unchanged. The setting's text says so.
    Cost: whoever started the exe directly with it off now has the ray-tracing structures built, so that start uses more
    VRAM, RAM and GPU time than before (not measured; it matters most on 8 GB cards). Our start scripts already did this.
  - The pipelines of these programs change: a new PREPARE is needed.
- Closes of the game at places its own code has an answer for. AMD; only the one of #289 is on by default; most of them
  after PengVIn and larp-more-better (NOTICE.md). The #289 guard skips one early
  upload at every start on the test PC, where V3.1.0 starts too, so its log line does not mean a crash was avoided. The
  others were not seen to act; the log says so when one does:
  - On: constants uploaded before their ring exists (`+0x31f50`, #46, #289; `BOGDY_CBUF_GUARD`); `0` turns it off.
  - Off until a round in the game has passed, `1` turns each on: null interior bounds (`+0x50e7329`), a cleared object
    (`+0x4e5984b`, #514) and a list with no storage (`+0x4db9ad6`, #481), these three `BOGDY_TITLE_GUARDS`, which
    also cover the other places that read or write the same thing (`+0x4e59bca`, `+0x4e5978c`, `+0x7acf6`, `+0x4eee4ec`,
    `+0x4eee543`, `+0x4eee65a`, `+0x4eee682`, `+0x4eee6ed`, `+0x4db9b52`); at least 16
    parallel-for contexts in place of 3 (`+0x8f67e7`, half a MB; `BOGDY_JOB_CONTEXTS`), a full element pool that
    answers empty (`+0xc32642`, 0x80000003; `BOGDY_POOL_FULL_RETURN`) and job workers that say they
    are idle before their last look at the queues (`BOGDY_JOB_IDLE_FIRST`).
  - `BOGDY_TITLE_GUARDS=1` or `0` also turns on or off the constants', the contexts' and the element pool's guard where
    those have no value of their own.
- AMD, only with `BOGDY_ASYNC_COMPUTE=1` (still off by default): work a compute queue does not take now goes to the graphics
  queue, and barriers on compute lists keep valid layouts and accesses. Not yet measured in the game.
- Off by default, AMD: `BOGDY_SPIN_FIXES` (cheaper waits in three functions of the title, no gain measured),
  `BOGDY_CULL_AREA_F64` (steady near detail with a still camera) and `BOGDY_PHONE_EXPOSURE` (no step of brightness with the
  phone).
- `BOGDY_SCENE_QUEUE=1` (the title's scene queue out of `.data`) takes 32 MiB and not 128. It, `BOGDY_SCRIPT_GUARD` and
  `BOGDY_PARACHUTE_GUARD` stay off by default, as in V3.1.0.
- After a loss of the card, or a close after 20 s or more without a frame, one start with the safest settings known
  (`BOGDY_SAFE_AFTER_LOSS`, on, AMD): no submit ahead, the safe CPU profile, no reuse of copy memory, no true compute
  queue; after 0x887A0001 no frame generation either. Same picture quality, slower. Only the log says so, nothing on
  screen. The start after it has the settings it had before, and can be slower too when the loss had no name. That start uses the pipelines already prepared, also without frame
  generation: `BOGDY_FRAME_GENERATION` no longer asks for a new PREPARE.
- F10 and the settings list the launcher reads (`settings.schema.json`) said that "Early list release (MB)" was at 512
  by default (#432). It is off by default, as it always was: the text and the default shown now say so, in English,
  Spanish and French. A value of the player's own stays.
- The report of a lost card begins with a short block: reason, last program, card memory, the settings that matter
  and what the next start does. The DRED of the start after a loss names the program of every draw, indirect ones
  too, with nothing to turn on; if the loss had no name, the two next starts record it
  (they may run slower). It is read for every loss, also one found at a fence, a wait or a list that did not close.
- `crashes.log` says what is known of the address (`+0x23cf683`, the address of 16 reports, is the game's own
  watchdog after 30 s without a frame, not a bad write), and whether the card was already lost.
- A preparation that crashes writes `crashes.log` with the module and the pipelines being made (#433, #476).
- RX 7000 (RDNA 3) under Windows, DEVICE_HUNG while playing (#490, #303, #421): four pixel programs of the LOD
  crossfade (`271a87c54ac648a5`, `6590393ed93ff071`, `a5650efaef2741c6`, `b5640b1075483a54`) hang these cards when they
  reject pixels, so there they run in a form without any rejection, and the cables' pipeline
  (`d42a2d8a9d2c954a`) is made without conservative raster. Not a complete repair: nine more programs share the
  dither (`04c03f1fbca6e95a`, `1b76a3859a228436`, `26319e68357cef57`, `35625827a266650a`, `794198ca2f7c9b67`,
  `89069e131eabee03`, `b8df138593588098`, `d5bd4e47430e3b15`, `ef111e39488b7561`) and stay as they were, so hangs may
  remain; `BOGDY_RDNA3_LOD_WHOLE=all` covers them too. Cost to the picture, on those cards only and expected from the
  code, not seen yet: these objects change detail level at once instead of fading, and may flicker where both levels
  are drawn during the change; very thin distant detail may look slightly thicker (these programs lose the quad
  sample mask); the holes of the ropes and the carpet are filled; distant cables are slightly thinner.
  `BOGDY_RDNA3_LOD_WHOLE=0` and `BOGDY_MESH_CONSERVATIVE=1` go back. The log names any of these programs whose file
  is missing. The PRO W7000 cards of the same chips get this too (W7900, W7800, W7700, W7500 and W7500M; the ids are
  those AMD's Windows driver names), the integrated Radeon 700M does not. Every other card runs the same programs as
  before. Not yet run on an RX 7000 with this engine.
- RX 9000, new installs: the shipped `default-settings.ini` said `fsr_hudless = off`, and since V3.0 the file wins
  over `BOGDY_FSR_HUDLESS=1` from the start scripts, so FSR frame generation got the picture with the HUD in it. The
  row ships as `default` now. For a `settings.ini` that already says `off`, see the next entry.
- RX 9000: an `fsr_hudless = off` in `settings.ini` is set back to `default`, once (`settings.ini.bak-hudless`), so FSR
  frame generation gets the picture without the HUD. Earlier versions wrote that line by themselves, and it cannot be
  told from one a player chose: if you had chosen `off`, set it again and it stays.
- First installs started from the launcher (2.2 on) get the tested settings and the card's memory tier again. The
  launcher saved its old choices before the first start, so `settings.ini` already existed with a row or two and the
  start script left it at that: no 1440p output, 16x, texture distance or FSR 4 rows, and no lighter ray tracing on
  6 and 8 GB cards. The missing rows are now filled in once; every row that is there stays, one that says `default`
  too. The file as it was: `settings.ini.bak-first`. `VICTORY_KEEP_SETTINGS=1` leaves it alone.
  This also changes, once, an install already in use whose `settings.ini` still has only a few rows (V3.0 and V3.1.0
  never completed it): resolution, frame generation and ray tracing among others get the values for the card. The
  console names them; F10 changes each, and copying `settings.ini.bak-first` back undoes it for good. A file that
  cannot be written (read-only, in use) is left as it is, with a line in the console, and the game starts.
- `PLAY.cmd` / `JUGAR.cmd`: every PowerShell 7 found is tried before it is used. A 32-bit one, or the Store's copy that
  Windows refuses to start ("No applicable app licenses found"), is passed over, down to the verified portable copy.
- A start that forces a setting (`VICTORY_FORCE_<KEY>`, as the safe start does with frame generation) is obeyed by the parts
  that looked only at the old variables: AMD's swap chain, HDR10, the upscaler's hook, ultrawide and its output size.
- HDR10 and the upscaler follow `settings.ini` before `BOGDY_HDR` and `BOGDY_UPSCALER`; the variables count only while the
  file says `default`. `BOGDY_SETTINGS_SINGLE_SOURCE=0` keeps the old order.
- F5, F7 and F8 say on screen what they changed. F9 is also taken from the window's own message, and one press counts once
  (#459, whose cause is not known). Not yet seen in the game.
- First person switched off in a vehicle no longer stays on for the player on foot (#283).
- A key held since the pad was last used (a remapper, a stuck key) no longer turns the pad's icons into keys (#218, #285).
- A new `bindings.ini`, or one reset from F10, puts its letters where a US keyboard has them (AZERTY); a file that is there
  is not changed. More keys can be bound (F13 to F24, the number pad's operators, Pause).
- RX 9000: the experimental "Bogdy" frame generator runs when it is chosen; the start script's own variable turned it into
  FSR 2x before (#460; PR #491 by HombaGay). Still off unless chosen.
- `BOGDY_PREMAKE_HEAPS` (off by default) also works on 12 GB cards (PR #518), and the 5 s counters of the log are divided by
  the frames of those 5 s (PR #519), both by Habluer.
- `-Experiment hang-retreat`: a `vram_target` saved in `settings.ini` no longer beats the retreat (a lower one stays);
  the console names the target that applies, or says that your own `VICTORY_FORCE_VRAM_TARGET` wins.
- `VICTORY_FORCE_RESOLUTION`, `VICTORY_FORCE_ULTRAWIDE`, `VICTORY_FORCE_PICTURE_MODE` and `VICTORY_FORCE_SKIP_INTRO`
  now reach the output size, the console and the intro; before, only the menu row showed them.
- `skip_intro` in `settings.ini` wins over `VICTORY_SKIP_INTRO` in the start scripts too, as in the engine since V3.0.
- `host_ray_tracing = off` with a comment behind it is seen as off by the start guard.
- FSR frame generation through AMD's swap chain (RX 9000) is no longer given a HUD-less picture of another size
  than the window: with an output resolution above the window's (3840x2160 on a 2560x1440 monitor) it now
  generates from the window's picture, HUD included, as with `BOGDY_FSR_FG_PROXY_HUDLESS=0`; the log says so
  once. Such a run lost the device with DXGI_ERROR_INVALID_CALL at the first generated frame (#535).
- Ray-traced local shadows at `medium` and above, blocky on AMD cards (#278, #37, #64, #81, #117): the
  seven shadow atlas programs of `shaders/replace-amd` write and read the byte as the other set, the two translated
  writers and the tiled lighting do (`round(63 sqrt(v)) << 2 | class`). PR #502 by HombaGay. `low`, which
  the reports say avoids it, keeps its picture. Not yet looked at in the game; asks for a new PREPARE.

## [3.1.0] - 2026-12-21

AMD only. A steadier and smoother V3.0: same average fps and VRAM, fewer stutters. Measured on one PC (RX 9060 XT)
against V3.0.0, indicative only: 1% low +24%, frames of 65 ms or more -61%; average fps and VRAM the same.
Nothing in this release lowers textures, mips, LOD, draw distance, shadows, ray tracing, sharpness or FSR.

### Fixed (stability)

- Start-up hangs: the render job ring waits for room instead of dropping a job (BOGDY_PHASE_QUEUE_WAIT, on; a
  wait still going is written to the log every few seconds). After Jarvis 5ef57496.
- After a device loss (TDR) the next start clears the pipeline cache entries written in the last 3 minutes and
  pack-v1.bin (BOGDY_CACHE_PURGE_AFTER_TDR, on), and that one start runs without submit-ahead
  (BOGDY_SUBMIT_AHEAD_AFTER_TDR=keep keeps it). BOGDY_SUBMIT_AHEAD=0 in the settings file is now obeyed.
- DRED reports name the programs of a list outside the failed submission (PR #399).
- The list fence counts each waiting object's MB once (the log said "~56.6 M MB", #400).

### Fixed (VRAM)

- The list fence lets go of abandoned lists past one million objects (BOGDY_LIST_FENCE_CAP_OBJECTS), not only
  under memory pressure.
- Alias pool heaps are cut into pieces of at most 512 MB (BOGDY_ALIAS_HEAP_MAX_MB; idea from vodka-rdna
  PR #441), keeping every member on its own alignment.
- BOGDY_DEFER_UPSCALER_RESET on by default: changing the upscaler in F10 no longer swells the alias pool; the
  change applies at the next start.

### Added (experimental, off by default)

- Frame generator "Bogdy (experimental)" (rame_generator = bogdy): FSR's 2x plus the engine's own frames for
  3x/4x. Off unless chosen. Under a 30 fps base it goes to 2x with FSR and back over 33. Can show artifacts on
  edges and the HUD and does not lower input latency.
- BOGDY_LIGHTING_FIRST, BOGDY_RT_DEFER_UNMAP, BOGDY_RT_FULL_TLAS (after vodka c7ea370),
  BOGDY_RT_SERIAL_BUILDS, BOGDY_RT_BUILD_STAGE_BARRIER (idea from vodka-rdna #394), BOGDY_MESH_CONSERVATIVE
  (PR #334) and BOGDY_LOD_DEPTH_REJECT (PR #403): A/B switches for RDNA3/RDNA2 hangs and stutters, all off.

Credits for every port are in NOTICE.md (vodka, vodka-rdna, Jarvis, Whiskey, and the authors of PRs #399, #349,
#338, #115, #106, #108, #112, #403 and #334). The details follow.
### Fixed (diagnostics)

- With `BOGDY_D3D12_DRED=1`, the report of a device removal names the program of each command near where the card stopped, also in a list of an earlier submission. A removal found while checking fences (#342's crash-3, -5 and -6) has no submission's lists at hand, so the report said "no marker" for every command. Nothing changes when DRED is off. RUNTIME_ONLY (no new PREPARE).
### Added (A/B switch, default unchanged)

- `BOGDY_INDIRECT_SPLIT_V30=0`/`off`: the three indirect dispatches V3.0 runs in parts (trail map `0f303afc7d91c03a`, scattering `1a90e86251be0059` and `731a39171b568298`) run as the title made them, as in V2.7. For the hangs about 30 s after start (#323, #342): in their logs the GPU stops at an `ExecuteIndirect` under a second after the first of them runs in parts. Not tested on hardware. RUNTIME_ONLY (no new PREPARE).
### Added

- Updates keep the translated shaders whose output did not change. On a cache miss the engine looks for the
  entry of one of the last three builds this PC used (`shader-builds.txt` in the shader cache folder) and keeps
  it when the digest table shipped with the release (`shader-digests\*.vsd` beside the executable) names the
  same output for that program; only the programs whose output changed are translated again. The table is made
  at release time with `victory-amd.exe prepare-shaders <game> --digests <file>` (same executable, same switches
  as a start) and packed with `PACKAGE_AMD.ps1 -ShaderDigests <folder>`; it holds only hashes. Without a table
  for the build and the PC's settings, or for a program it does not name, nothing changes. Idea from vodka's
  per-profile output digests (skuza-oss/vodka v0.7.7); own implementation. The first update with this still
  translates once: earlier builds did not note their identity.

### Fixed (PlayStation pads, PR #115 by OddPenguin)

- PlayStation pads: a vibration or trigger report that did not reach the pad is sent again, after a pause that grows while the pad takes none. A lost "stop" left the motors running until the next vibration.
- DualSense: a weak trigger vibration at medium or weak strength no longer becomes a stiff trigger.
- A crash stops the pad's motors and frees its triggers, as a normal exit does.

### Fixed (F9 panel in Spanish, PR #106 by Katana)

- In Spanish, the F9 performance panel no longer shows English words: the VRAM target and DXGI budget, the render size, the frame generation rate, the VRAM pool legend and the "made in play" and "compiling" values come from the catalog. English is unchanged. Five catalog keys nothing read are removed. The Frame Warp lines of the PR are left out: V3.x has no Frame Warp.

### Added (French, PRs #108 and #112 by Katana)

- French catalog for the engine overlay and menus (locales/fr.json, fr-FR/BE/CA/CH); `language` takes `fr`; thousands are split with a space. The launcher test of #112 is not carried: V3.0 has no launcher offer table.

### Added (opt-in, default unchanged)

- `BOGDY_LOD_DEPTH_REJECT=1`: the AMD set adds the 13 LOD crossfade pixel programs of PR #403 (DominickDuh, #303), which drop the dither's pixels by a depth reject instead of `discard` (RX 7000 hangs in these draws). Off by default because the author warns very thin distant detail may draw slightly thicker. Identity: asks for a new PREPARE when turned on.

## [3.0.0] - 2026-12-20

3.0.0 also carries every change listed under 2.8.0, which was never released on its own. AMD only.

### Changed (defaults of this release)

- The defaults are the configuration that measured best against 2.7.0 in the player's tests (candidate C: higher
  average fps and 1% low, fewer stutters), so a start from the launcher gets it with no variables:
  `BOGDY_CPU_PROFILE=aggressive`, `BOGDY_RT_UNSUBMITTED_GUARD`, `BOGDY_PAGER_READ_HOLD` and `BOGDY_SLOT_TWO_PHASE`
  on, the proven memory core (V2.8's), FSR frame generation 2x through AMD's swap chain. Each can still be turned
  off (`BOGDY_CPU_PROFILE=safe`, `0` for the others).
- The new memory core (`BOGDY_CORE_V3`) is experimental and off by default: in the tests it held more of the
  card's memory and stuttered. `BOGDY_CORE_V3=1` (row "Memory core V3 (experimental)") turns it on.
- One source of settings: the launcher (2.2.0), the F10 menu and the Bogdy Menu (F2) read and write the same
  rows of `settings.ini`; a published launcher 2.0.0/2.1.0, which writes no settings.ini, has its choices forced
  for that start only (`VICTORY_FORCE_<KEY>`). A start is taken as the new launcher's when it carries
  `VICTORY_LAUNCHER_VERSION`.

### Added

- Picture: a texture LOD bias for every sampler with an upscaler (`mip_bias`, auto-soft by default), the
  "Claridad" image preset (clarity, clarity with trees), foliage rows, HDR10 calibration (paper white, peak) and
  the PS5 preset in the F10 menu.
- Memory: abandoned title lists are given up early through the list fence, the bytes counted are the real ones,
  and the pressure, trim and frame generation reserve keep textures sharp (`BOGDY_LIST_FENCE_EARLY`,
  `BOGDY_LIST_FENCE_ALARM_MB`, `BOGDY_FG_VRAM_RESERVE_MB`).
- CPU: FSR frame generation drains through the swap chain's waitable object, barrier-only lists take a fast path,
  and the aggressive profile adds a frame generation worker, work submitted ahead and an adaptive thread cap
  (a switch of its own always wins over the profile).
- A PowerShell 5.1 starter for the double-click start that fetches PowerShell 7 and Visual C++ when missing.
- Linux: how the Linux run works, how to add a switch, and a test that needs no Windows.
- Ports from vodka, vodka-rdna and larp-more-better (credits in NOTICE.md), below.

### Experimental (off by default)

- Frame generation past 2x (`BOGDY_FSR_FG_GENERATED`, `BOGDY_FG_OWN_MULTI`) stays experimental and off; no gain
  from it is claimed in this release.

### Fixed

- A device removal no longer loses DRED's breadcrumbs and page fault in the crash log when several threads fail at
  once: one thread walks DRED, the others wait for its report (`BOGDY_DRED_GATE`, on; vodka-rdna 502b252).
- Falling rain: copies into a list's constants on the card see a compute shader's writes just before
  (`BOGDY_CARD_COPY_BARRIERS`, on; vodka-rdna 6a711dc).
- A live upscaler change in F10 with VRAM near its target is held for the next start instead of risking a device
  loss (`BOGDY_UPSCALER_VRAM_REFUSE`, on; idea from vodka #3340).
- A fence reading `u64::MAX` is treated as a lost device; direct dispatches are clamped to 65,535 groups per axis
  and three more indirect passes are split (vodka d0ac26f, 8df4d24; vodka-rdna 02c46ad).
- After ray-tracing structure builds a global UAV wait orders what follows (`BOGDY_RT_SCOPED_BARRIERS=1` returns to
  the scoped wait; vodka-rdna 48db7fe).

- Traces bind only top levels of their own list or of submitted lists (`BOGDY_RT_UNSUBMITTED_GUARD`, on),
  shared 4 KiB pager slots stay out of reuse while a storage read writes them (`BOGDY_PAGER_READ_HOLD`, on), and
  freed view slots retire in two phases past the presents' queue (`BOGDY_SLOT_TWO_PHASE`, on) (vodka-rdna 5544554,
  10d6e2a, e8b3277; larp #368). All runtime only: no new PREPARE.

### Added (opt-in, off by default)

- `BOGDY_AMD_LEAVE_OUT_FROGSWATER=3`: leave out only the cable program `38ad582f523fd7cf` on RDNA 3 (vodka-rdna
  #346/#340); only the cable is missing.
- `BOGDY_DEFER_UPSCALER_RESET` (vodka-rdna 3c38fcc): every upscaler change in F10 waits for the next start.

## [2.8.0] - Not released (its changes ship in 3.0.0)

### Added

- Test tool, opt-in (nothing changes in normal play): a repeatable test route. `scripts\ROUTE_TEST.ps1` freezes a
  save at a start spot (`-Freeze`), records a route once (`-Record`, `BOGDY_INPUT_RECORD`: the pad the game reads,
  from the first in-game tick) and replays it any number of times (`-Runs N -Label A`) from a fresh copy of that save
  with crowds and traffic at 0%, closing the game when the route ends. The input script (`BOGDY_INPUT_SCRIPT`) gains
  `w<seconds>` (from the first in-game tick), `until-world`, `mark` (segments beside the frame CSV), `shot` (with
  `BOGDY_CAPTURE`) and `done` (`BOGDY_INPUT_SCRIPT_OUT`). Each run leaves `NN-<Label>.log/.frames.csv/.exit.json`
  that `Comparar-V28.ps1 -SkipSeconds 0 -DurationSeconds 0` measures over exactly the route. Method from vodka-rdna
  (credits in NOTICE.md).
- AMD, opt-in (`BOGDY_RT_HIT_GUARD=1`, part of the prepared-cache identity): thirteen ray-tracing replacement shaders
  read a committed hit's instance, geometry, primitive, front face and barycentrics only after testing that there is
  a hit (folder `hit-guard` of `shader-replace-amd`; with `BOGDY_RT_CAND_CAP=0`, `rt-uncapped-hit-guard`). DXR leaves
  those reads undefined without a hit; on an RX 9070 XT they lost the device in 14 of 100 world loads, none guarded
  (others' measurement). Same picture; the usual forms are byte-identical to before. Not tested in the game yet.

- AMD, opt-in: "PS5 preset (quality)" (`BOGDY_PRESET_PS5=1`/`on`, or `bogdy_preset = ps5` in settings.ini, a row
  kept out of the F10 menu; `0`/`off` in the variable wins over the file; launcher key `PRESET_PS5`). It raises,
  never lowers, 34 fields of the title's settings block (shadows, GI, lighting, water, hair, POM, vehicle/people
  texture limits, BVH ultra, ray-traced distant-light and moving shadows, full-rate shading). It never touches the
  upscaler, resolution, frame generation, texture streaming, weapon textures, volumetrics, time of day, map MSAA,
  async compute, motion blur, tree tessellation, reflections or mirrors. Order: file/launcher > ray-tracing preset >
  FPS mode > AMD night > PS5 preset (last); FPS mode's fields while it is on and the ray-traced fields below the full
  ray-tracing preset are left alone. Below about 12 GB of card memory it logs a warning and still applies. Not
  measured in the game yet (tests only). The table of values is translated from the "PS5 Pro" preset of
  larp-more-better (GPL-3.0); no code was taken.
- AMD, opt-in stability switches (wave A; runtime-only): `BOGDY_SLOT_HOLD_INFLIGHT` (dynamic descriptor slots given
  back while submissions are in flight wait for them), `BOGDY_PAGING_SHED` (empty card heaps let go after a long
  paging wait), `BOGDY_PRELOAD_CARD_TENTHS` (`1`-`9` or `auto`: preloaded graphics pipelines kept only under that
  share of the card's budget), `BOGDY_ALIAS_INIT` and `BOGDY_ALIAS_SYNC_ALL` (aliased render targets: initial
  DISCARD, SYNC_ALL from UNDEFINED), `BOGDY_LINE_WAIT_UNLOCK` (a late submission releases the submit lock before
  waiting for a full queue), `BOGDY_DRAWN_CAP` (the drawn-pipelines list names only the N drawn most recently). Hang
  reports gain a ring of the last 256 descriptor ranges given back and paging/queue wait counters; crash reports say
  how long the session ran.
- Opt-in shader, ray-tracing and frame-generation switches (wave B): `BOGDY_RT_HOLD_FRAMES`,
  `BOGDY_FSR_FG_HOLD_FRAMES`, `BOGDY_RT_SCRATCH_BARRIERS`, `BOGDY_UPSCALER_PAUSE_RESET`, `BOGDY_MESH_WARM`,
  `BOGDY_AMD_LEAVE_OUT_FROGSWATER` (RDNA 3, #222/#240; what those programs draw is missing) - all runtime-only;
  `BOGDY_AMD_WAVE_GUARDS` and `BOGDY_WAVE32_LANE_MASK` (translator switches: one more PREPARE; the lane mask applies
  only to the listed program b37565055f2f7d3b); `BOGDY_FIRE_HELPERS` (re-translates the two fire programs only).
- AMD, opt-in frame generation, VRAM and pacing switches (wave C; runtime-only): `BOGDY_FG_ADAPT` (+ `_MIN_BASE`,
  `_HOLD_MS`, `_MAX_HZ`: frame generation pauses under a base rate or past the display's top, following AMD's
  guidance), `BOGDY_FG_POOL_TRIM`, `BOGDY_FG_HYBRID_SPIN` (new name of `BOGDY_FSR_FG_PACING_TUNING`; a set new name
  wins over the old one, so `0` turns it off in the package), `BOGDY_FRAME_LATENCY`, `BOGDY_HEAP_NOT_ZEROED`,
  `BOGDY_VRAM_BUDGET_EVENT`, `BOGDY_FSR_FG_ASYNC`, `BOGDY_FSR_INPUT_FIT` (FidelityFX-SDK #218; the size check itself
  always logs), `BOGDY_SHADER_PACK` (translated shaders in one append-only pack file).
- Opt-in CPU switches (wave D; runtime-only): `BOGDY_XMEM_SHARDS`, `BOGDY_CORES_DOMAIN_MIN`, `BOGDY_DSP_FMA`,
  `BOGDY_PRIORITY_CLASS=above`, `BOGDY_HEAP_PASS_HELPERS` / `BOGDY_HEAP_PASS_MIN` (helper threads for the heap
  views pass), `BOGDY_SUBRENDER_ORDER` (measures and logs only; does not reorder yet); script switch
  `VICTORY_MIMALLOC_RELAXED=1`. `scripts\PGO_AMD.ps1` for a profile-guided build (not the release build).
- Input: prompt icons follow the device with hysteresis (another device takes over after 16 ms of use, never sooner
  than 400 ms after the last change; a stray report never flips them); `kbm`/`mnk` names for `BOGDY_PROMPTS`;
  `bindings.ini` gains `Version = 1`, keeps the secondary key when F10 reassigns the primary, and F10 warns about
  key conflicts; `LARP_MNK_BINDINGS` accepted and exported for TrueKeys (#65).
- AMD, opt-in fixes in the title's own code ported from PengVIn (runtime-only, build 1.0.2.1 only, every site
  byte-checked; not tested in the game yet): `BOGDY_HOLD_WATCHDOG=1` (diagnostic: the title's watchdog no longer
  ends the game after 30 s without a frame or a 300 s heartbeat, nor writes to address 0 at +0x23cf683, the
  signature of #240/#222; a real hang stays a hang), `BOGDY_CONST_HEAP_OVERFLOW=report|on` (the per-instance
  constant heap logs its lowest free count; `on` gives blocks from an overflow in a 256 MiB tail of the graphics
  regions when the heap is full instead of the title's silent garbage: freezes of seconds or device loss, larp
  #2737), `BOGDY_SCENE_QUEUE=1` (the title's scene queue moved out of `.data` into 128 MiB; entry 47,501 overwrote
  its cursor and corrupted `.data` in long cutscenes).

### Changed (on by default)

- AMD: hardware DRED (auto-breadcrumbs, page fault data, breadcrumb context) is recorded by itself on the one start
  after a device removal (a note in the pipelines folder), and otherwise stays off as in 2.7.0. The test packages had it
  on every start, and the presenting thread spent about 3 ms more CPU per frame (the D3D12 runtime records the
  breadcrumbs on the CPU for every command; Microsoft measured 2-5 % in AAA engines). `BOGDY_AMD_DRED=1` records it on
  every start, `=faults` page faults only, `=0` (or `BOGDY_D3D12_DRED=0`) never. Clancy 1.10 (7011a6a) also turned
  DRED off on AMD. `BOGDY_D3D12_DRED=0`/`off` no longer turns DRED on.
- AMD: the title's `atMemoryPool` holds 80,000 entries instead of 20,000 (2.9 MB more; it filled up within minutes in
  busy scenes and the title then wrote through a null pointer). Usage is logged once a minute
  (`BOGDY_AT_POOL_GROW=0` = 2.7.0). Ported from PengVIn.
- AMD, PS5 preset with VI-Ultrawide owning the render pools (a native render from `uw-options.ini`): the
  render-target heap is raised to at least 3,840 MiB and the transient pages to 896 MiB (from PengVIn's PS5 Pro
  sizing; the default path already gives 3,840 MiB and 2 GiB).
- XMA decoding: the scale factor band tables are made once per sample rate instead of for every decoder (after
  PengVIn patch a428b146a9; the prefix-code lookup was already a two-level table). Output unchanged.
- AMD: out-of-range sampler fields are clamped into range (`BOGDY_SAMPLER_SANITIZE=0` = 2.7.0); a valid sampler is
  unchanged bit for bit.
- The paging fence wait wakes every 50 ms, warns once after 1 s and counts long waits (`BOGDY_PAGING_HEARTBEAT=0` =
  2.7.0); it still waits until the texture is resident.
- D3D12MA is built with the Agility SDK 1.620.2 headers; its tight alignment is opt-in (`BOGDY_D3D12MA_TIGHT=1`): on, it
  also asks it for textures and drops the 4 KB small-alignment request, which changes the placing, with no measured
  gain. Off (the default) places as 2.7.0.
- AMD: the driver frame pacing conditions under AMD's swap chain are logged every 5 s on change
  (`BOGDY_FG_PACING_CHECK=0` turns it off; log only).
- The structuriser's memo defaults to 2^18 slots instead of 2^19 (`BOGDY_ITE_MEMO_LOG2`, 16-20); the output is
  identical.
- AMD: with `BOGDY_FRAME_GENERATION=off`/`0` in the environment, AMD's FSR frame generation swap chain is no longer
  made (`BOGDY_FSR_FG_PROXY=1` still forces it).
- `BOGDY_GUARD_RT_DISPATCH` (still off): a record it cannot bound now runs as it is instead of being dropped, guarded
  records no longer use up the list's thread budget, and the switch is runtime-only.
- Mixed install (#208): the Windows and Linux start scripts carry `# VICTORY-SCRIPT-SET: 2.8.0`; scripts of two
  versions in one folder stop the start with a message and exit code **32** (`VICTORY_MIXED_SCRIPTS_OK=1` skips the
  check, tests only).
- The published exe (`scripts\BUILD_AMD.ps1`) leaves out the debug/trace logging code (feature `release-logs`;
  `-KeepDebugLogs` keeps it). The log output is the same: a build without `diagnostics` already stopped at info.
- Every V2.8 translator change re-translates the shader cache once: installing 2.8.0 needs one PREPARE.
- CPU and streaming work from VODKA v0.8.0 (skuza-oss/vodka, GPL-3.0; runtime only, the shader cache keeps its
  identity, same picture): plain DirectStorage file reads go straight into held mip buffers
  (`BOGDY_DSTORAGE_DIRECT_MIP=0` = 2.7.0; 7971c01, from EmanuelErnesto's larp-more-better#219); a CPU-read mip 0 is
  detiled once per slice (`BOGDY_MIP0_ONCE=0` = 2.7.0; 3377e4e, same origin); console texture layouts are kept in
  bounded shards (`BOGDY_LAYOUT_CACHE=0` = 2.7.0; a389ba2, from joshdude/PengVIn); streamed mip completions are
  per-slice masks (a39824e, fantastic-candy, vodka#2764); shadow refreshes reuse their lists and hash ranges without
  SipHash (b867175, Finesse9x, vodka#4270); the table rewrite search stays out of every view write (aba9afc); the
  submission list vector is reserved from its cleared length (68bff35, akaydesu, vodka#4159). Opt-in for A/B:
  `BOGDY_THIN_STEAL_SMALLEST=1` (86f9bf3, without the part VODKA reverted). Not measured in the game yet.

### Removed

- AMD only: the NVIDIA code is gone (DLSS super resolution and frame generation, Streamline, DLSS 5 neural
  rendering, Ray Reconstruction, Reflex and Frame Warp, the sharpening pass on DLSS output, Aftermath, NVAPI and the
  NVIDIA-only helpers; 34 switch names retired). A PC with no AMD card ends at the start with a message in Spanish
  and English and exit code **25** (`BOGDY_NO_DIALOG` keeps it to the log and stderr, without the message box); a PC
  that only shows another maker's card while an AMD display device is present without its driver ends with exit
  code **22**. A Radeon listed under another maker's id is taken as AMD, and a hybrid laptop with an AMD adapter
  gets the AMD values in the start scripts.

### Fixed

- The five ray-traced shadow replacement shaders get a group barrier between the lane that writes the tile slot in
  group memory and the lanes that read it.
- CPU: the title's DirectStorage Submit no longer wakes all the reader threads when it added no read and none waits
  (adapted from vodka-rdna b9378de; credits in NOTICE.md).
- GPU crashes (#269, #268, #273, #266, #224, #242): an object the layer lets go (a buffer, a ray tracing structure, a
  list's indirect arguments) and a placed buffer heap released when its last piece went back now wait until every
  title command list that was open, and not yet submitted, at that moment has been submitted and has run. Before,
  such a list could reach memory already freed (#269: a page fault in a card heap released 134.8 ms earlier). This
  also holds with `BOGDY_RETIRE_HOLD` on (set by the AMD package), inside a submission's own window and for the idle
  sweep; none of the hold's early releases (memory pressure, age, size bounds) lets such an object go before that
  submission has finished. Released heaps are freed on a thread of their own. A list kept open for long keeps holding
  back what it may name, however long (past 512 submissions it is said once in the log; the count is in the removal
  report). The fence is cheap on the submitting thread: title lists are counted without a process-wide lock, what
  it lets go is queued in one batch after the measured pre-preparation window, the hold counts a reserved buffer at
  no bytes (not its virtual size), and from card memory pressure level 2 what the fence lets go waits only for its
  own submission. One info line every 5 s gives the lists out, the objects waiting, the hold and the pressure level.
  Runtime only.

## [2.7.0] - Unreleased

### Added

### Changed

### Deprecated

### Removed

### Fixed

### Security

## [2.6.0] - 2026-12-18

Released on 2026-12-18 from commit `15b36804`. The text below is the one written before the release.

Nothing below is measured in the game, except where an item says so. "Tests only" means the code compiles and passes unit tests or script simulations
with made-up adapter lists; it has not been seen on a real card. No FPS or VRAM figure is claimed: the VRAM and FPS
effect of every item is an estimate, not measured. Trees, foliage and level of detail are not touched by any of it.
Every new `BOGDY_*` switch is runtime-only: it does not change the pipeline cache, so no new PREPARE is needed for it
(except `BOGDY_AMD_STATIC_ANISO` and its `_SKIP`, off by default, which are part of the cache identity).

### Changed (on by default)
- AMD: `BOGDY_TEX_KEEP_HOT` and `BOGDY_COPY_SLAB_REUSE` are on by default again (`0`/`off`/`false`/`no` gives
  2.5.0), after a short time as opt-in. `BOGDY_TEX_KEEP_HOT`: the trims of the kept mip textures drop the ones never
  taken back before the ones the title asked for again, holding no more bytes than before, and (except with `order`)
  the VRAM guard steps the kept textures down a quarter every 30 frames instead of to its 256 MB floor at once; the
  steps never keep more than the floor plus the room left to 95% of the budget, and the guard still goes to the floor
  at once from 95%, after 120 frames or 2 s in a row over 90%, and with a budget under 12 GiB (tests only for these
  limits). `BOGDY_COPY_SLAB_REUSE`: the small host copies (up to 1 MiB) **that only the CPU writes and the card only
  reads** (buffer objects uploaded from title memory) go to 4 MiB heaps whose freed ranges are placed again (cleared
  by the CPU) once the host has destroyed the buffer and 16 more submissions than those started then have finished
  (card side only with GPU upload heaps, ReBAR/SAM). **Copies the card may write** (memory the GPU owns: a build's
  scratch, unordered-access destinations, indirect arguments and counts; and the copies in the PC's memory, which
  shaders may write) now always keep the 2.5.0 heaps of 16 MiB that never place a range twice, with the switch on too;
  before, with the switch, they went to the GPU upload heaps as well. The start line says the rule and the memory line
  (`BOGDY_MEM_LOG=1`) how many copies went to each kind of heap, and any copy in a reused range that shaders wrote
  anyway (a buffer object leaving its class), said once. Tests only for the new rule.
- Measured in the game on one RX 9060 XT 16 GB (driver 32.0.32031.5009, budget about 13.9 GB), before that rule:
  with `BOGDY_COPY_SLAB_REUSE` on, 8.8 and 2.0 frames of 65 ms or more a minute, against 32 to 51 without it; with both
  switches, no frame of 100 ms or more (2.8 a minute without), longest frame 58 ms (156 ms without), about 470 MB less
  VRAM than 2.5.0, trees judged fine by the tester. **The V2.6 FINAL hang is not fixed and its cause is not known.**
  With `BOGDY_COPY_SLAB_REUSE` on, both starts with the player in a car hung the card (`DXGI_ERROR_DEVICE_HUNG`; the
  one with DRED on stopped in a ray-tracing dispatch through `ExecuteIndirect`, a page fault at an address in no live
  allocation, where a ray-tracing tile heap had been freed lately); without it, the two starts in a car did not; with
  it, the two starts on foot did not. Two runs of each are too few to tell. In both hangs the reuse had not placed a
  single range again yet (`placed again 0`): the one thing it had changed there was the memory type of the copies of
  up to 1 MiB, the ones the card writes included. Keeping those out of it is a precaution, not a proven fix. The V2.5.0
  reference runs were on the older driver (32.0.32029.2010). This build has not been run in the game; until starts in
  a car are repeated with it, nothing can be said to fix the hang. Both switches are runtime-only: no new PREPARE.
  Nothing changes on NVIDIA, Intel or an unknown card, whatever the value.
- AMD, start scripts (`PLAY_AMD.ps1`, Linux `play.sh`): a safety net after a GPU hang. A start that ends in a GPU hang
  (the detection that turns DRED on for the next start) with `BOGDY_COPY_SLAB_REUSE` on (the engine's own log line;
  without it, the value the start had: on unless `0`/`off`/`false`/`no`) makes the next 3 starts run with
  `BOGDY_COPY_SLAB_REUSE=0`, over the caller's or the launcher's value; then the normal value comes back by itself. A
  hang with the reuse off (one of those 3 starts too) is not laid on it: the count is neither lengthened nor started
  again. Said in Spanish in the console and at the end of each such start's log; the count is
  `gpu-hang-slab-reuse-off.txt` in the logs folder (deleting it removes the net's pending starts).
  `VICTORY_HANG_FALLBACK=0` (`off`/`false`/`no`) turns the net off, for test runs: nothing read, written or changed.
  Without a hang nothing changes; nothing on NVIDIA, Intel or another card. Runtime-only: no new PREPARE. Not tried in
  game: script simulations only (Windows and Linux).
- Engine (diagnostics only, every card): a device removal's report also lists the card memory let go lately (each heap
  of placed buffers released, with its kind and generation as DRED names it, each release of the copy heaps that reuse
  ranges, and each send that maps chunks of reserved buffers to NULL), with the submissions started and finished at
  that moment, apart from the trail of pipeline creations that filled it in the V2.6 FINAL hang; and how many objects
  were let go at once while a title list closed after the last submission started may still have been unsubmitted, by
  type. Nothing else changes. Tests only (unit tests on WARP of when a reserved chunk's memory goes back; they do not
  reproduce the hang).
- AMD: `BOGDY_AMD_NIGHT_BARRIER` is on by default (`0`/`off`/`false`/`no` gives 2.5.0: no wait): a global barrier after
  each dispatch of the window culling program (hash a1f6cdf8874960a9), its compute writes ordered before later work on
  the queue, against the flickering windows and building lights at night (issues #49, #50, #51, #62, #135; PR #72 of the
  community). Seen in the game on one RX 9060 XT 16 GB (driver 32.0.32031.5009), with the TEST3 'V' base (`BOGDY_TEX_KEEP_HOT=1`,
  `BOGDY_COPY_SLAB_REUSE=1`, both on by default again): the building windows no longer flicker at night (they did without it). That run, 'V' plus the barrier: 28.7 fps at 6489
  draws, 1% low 23.3 fps (2.5.0: 16.9), 2.0 frames of 65 ms or more a minute, VRAM peak 11955 MB; the barrier's own cost
  is not measured apart. The cause is still the PR author's hypothesis, without a capture. It was on in the V2.6 FINAL
  hang; it is not shown to be needed for it (the TEST3 hang with `BOGDY_ASYNC_COMPUTE=1` was without it), but it is not
  ruled out as a part of it either: it has never run without the 'V' base, nor in a start in a car. Runtime-only: no new
  PREPARE. Nothing changes on NVIDIA, Intel or an unknown card, whatever the value.
- AMD: `BOGDY_CHILD_GUARD` (on; `0`/`off` turns it off): on the known build, a child entity that no longer exists
  (null vtable) is skipped instead of crashing with `0xc0000005 (read 0x28)`; a child with a vtable runs exactly as
  before. Ported code (NOTICE.md). Tests only.
- AMD: the anisotropy asked for in F10 (`anisotropy`, `BOGDY_ANISOTROPY`) also reaches the samplers the title makes with
  its own `CreateSampler`, with the same rule as the console's descriptions (plain anisotropic filters only, never
  below the title's). A descriptor, not a pipeline: no new PREPARE. One log line, `samplers: static (per pipeline
  stage) ... made (descriptors) ...`, counts the samplers by class and bias after the render phases are built and then
  at most every 60 s while the counts move. Tests only.
- F10: a title row left at default shows the value that runs when the ray-tracing preset, FPS mode or a night switch
  put one in (for example `AMD night (high)`), not the title's value from before. Only the text changes; what is
  written into the game is as before (also on NVIDIA with `BOGDY_NV_NIGHT`). Tests only.
- AMD with `BOGDY_AMD_NIGHT`: a row the file or the launcher decides (for example `rt_local_shadows = low` from the
  launcher 2.0.0 RX 9000 shadow switch) is still left alone, now with one log line
  `amd_night: <key> se queda en <value> (fichero o launcher)`.
- AMD: one log line at the first settings apply with the shadow, ray-tracing, `gi`, `rq` and `bvh` values as the title
  had them and as they run (`settings in force at the first apply`). Log only.
- F10: with XeSS or the game's TAAU the sharpening rows say they are not applied (XeSS is handed no sharpening), in
  English and Spanish; the `skip_intro` row's status line says that `off` now also keeps the game's own intro (#87;
  the row's description stays 2.5.0's).
- `BOGDY_SCRIPT_GUARD` takes `1`, `on`, `true` or `yes` like the other opt-in switches (before: only `1`).
- F10: the card maker and `BOGDY_AMD_F10_SHADOWS` are read once instead of for every row at every frame the menu is
  open.
- AMD, memory budget of 8.5 GiB or less: the 8 GB step-down ladder (`BOGDY_VRAM_LADDER`, `0` turns it off) is on. It
  decides a level from the card memory use and logs it. Only level 1 acts (it holds the unused kept textures to the
  VRAM guard's floor); levels 2 to 7 only write the log. On an 8 GB card the saving of level 1 is small by the code's
  own figures (estimated, not measured). Tests only.
- `BOGDY_REVERB_BYPASS_GAIN` defaults to `auto`: with the reverb bypass on (the launcher's sharpness profile sets it),
  the dry voice is levelled to the loaded response so a phone or TV is not quieter than through the real reverb. This
  changes the sound when the bypass is on (`off` is the old plain passthrough). Loud voices could clip: not checked
  with real audio. Tests only.
- Intel graphics (Arc, Iris, UHD) without a Radeon or GeForce of their own: the scripts export `BOGDY_GPU_VENDOR=INTEL`
  and set no AMD value. The GPU vendor requested by the launcher is now confirmed by the adapters present; with no
  adapter to go by (a virtual machine, Linux without tools to list them) the AMD or NVIDIA request is kept, as in 2.5.0.
- NVIDIA: `BOGDY_NV_WATCH` (log only) is on by default; it records the card memory of the last two minutes with a
  device removal. Nothing else on NVIDIA changes by default.
- Linux: `play.sh` no longer forces `REVERB_BYPASS=1` (the Windows scripts stopped in 2.5); Mesa's shader cache limit is
  10G on AMD and Intel (not NVIDIA); a warning when GPUs of different makers are present; the official Proton from Steam
  is found; short Steam Deck notes. Not tried on a Linux machine.
- `START_PACKAGE.cmd` no longer runs a `pwsh.exe` found in the current folder.
- With `BOGDY_EXPOSURE` above 0 on SDR, the highlights go through a soft shoulder instead of clipping to flat white
  (unchanged at the default exposure 0). Tests only.
- AMD: the ray queries of the AMD shader replacements (`shaders\replace-amd`) carry
  `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES`, as the translated programs already did: every structure the engine builds is
  triangles only (a procedural geometry is refused and answered 0 at prebuild), so the result is the same and the
  driver may take its triangle-only path. Gain not measured (possibly none). **AMD players PREPARE once again** (those
  replaced programs change); nothing changes on other cards.
- AMD, log only: one info line every 30 s, `quad sample mask (the title's 2x2 fade pattern) ...`: per frame, the draws
  drawn with the quad mask variant, drawn whole (no variant yet, or a variant with another geometry stage), not
  recorded, and how many had each one-pixel and two-pixel pattern. Counted per list, nothing drawn differently.
- AMD, start scripts (`PLAY_AMD.ps1`, Linux `play.sh`): a note in Spanish, with the names and MB, when other programs
  hold more than 1 GB of the card's own memory (a browser or Discord with hardware acceleration). Only a note: it never
  changes the environment or the arguments and never stops the start (any failure or more than 4 s on Windows, 3 s on
  Linux, says nothing). Windows reads its GPU counters, Linux the DRM clients' fdinfo (Linux not tried on a machine).
- `CHECK_DEPS_AMD.ps1`: the three XeSS DLLs are checked against the same pins as the package and the launcher (a missing
  or different file is only said: XeSS is optional and never fetched here), and a Visual C++ runtime older than 14.44
  (the copy beside the program first, else System32's) gives a warning; the start is not stopped.
- AMD: a borderless window keeps the aspect of the game's picture, not that of the framed window the swap chain was
  sized to first: a 2490x1371 client area no longer leaves a 2560x1410 band (the picture scaled into it) on a 2560x1440
  monitor. A picture of another aspect than the monitor's is still letterboxed, never stretched. Other cards unchanged.
  Tests only.
- AMD: one info line every 30 s while the host's ray tracing runs (`host rays, last 30 s: ...`): structures refused as
  larger than the title's range or in no range of ours, dispatches dropped before the host side was ready, views bound
  to the empty structure, builds refused by kind, the positions' pool and its refusals. Log only.

### Added (opt-in, all off by default)
- AMD: `BOGDY_RECORD_GUARD=report|on` (16-bit record-set overflow of long sessions: `report` only logs what it would do,
  `on` drops the oldest live records with the title's own functions) and `BOGDY_AMD_HAIR_SUN_SHADOW=1` (hair in the
  sun's tiled shadows with `rt_local_shadows` at Low; the local lights' shadows unchanged). Ported code (NOTICE.md).
  Tests only.
- AMD: `BOGDY_AMD_STATIC_ANISO=1|wrap|wrap+clamp` (with `BOGDY_AMD_STATIC_ANISO_SKIP=<hashes>`): the pipelines' static
  samplers get the anisotropy asked for in F10 (`1`: the anisotropic ones; `wrap` / `wrap+clamp`: also the plain
  trilinear ones wrapping or clamping in U and V); comparison, minimum, maximum, border, mirror and the title's -1.5
  bias sampler stay. It changes the root signatures, so it is part of the cache identity: a new PREPARE when it is
  turned on or changed. GPU cost not measured. Tests only.
- AMD: `BOGDY_AMD_NIGHT` (keeps local-light shadows from going to 0; `1` also raises night shadow and volumetric
  levels), `BOGDY_AMD_F10_SHADOWS` (those rows on the ray-tracing page of F10), `BOGDY_AMD_VRAM_LEAN` (small-card memory
  layout on a card above 8 GiB), `BOGDY_AMD_FSR_AUTOEXPOSURE=off`, `BOGDY_AMD_FSR_PREEXPOSURE=<value>`,
  `BOGDY_AMD_FSR_MASKS=off|reactive-only|tc-only` (which of the title's reactive and transparency/composition masks FSR
  is handed; unset = both, as 2.5.0). Tests only.
- Log: one line with the sharpening strength FSR and XeSS are actually handed (XeSS: none), at the first dispatch and
  when the F10 row changes it.
- NVIDIA (not tried on any NVIDIA card): `BOGDY_NV_DRED`, `BOGDY_NV_REMOVAL_DUMP` (small `device-removed.dmp`),
  `BOGDY_NV_PSO_LEAN` and `BOGDY_NV_PSO_LEAN_MAX` (fewer resident pipelines), `BOGDY_NV_NIGHT`, and the start scripts'
  `VICTORY_NV_SAFE_VRAM=1` (VRAM guard on, 85% target).
- All vendors: `BOGDY_THIN_SUBMIT_BOOST` (thread priority while a submission waits), `BOGDY_PREMAKE_HEAPS` (AMD, 12 GiB or
  more: empty card heaps made ahead), `BOGDY_FG_PREWARM` (AMD frame generation context made from the menus),
  `BOGDY_SCRIPT_GUARD` (two unchecked reads of the title's script interpreter, one build of the title only).
- `-Experiment hang-retreat` in `PLAY_AMD.ps1`: a 75% card memory target from a start that ended in a GPU hang until a
  clean one. A precaution, not a proven fix.
- Engine: `nv-profile --mb <n>` and `nv-profile --remove` (what the launcher 1.8.0 button "Optimize NVIDIA driver" runs;
  tests only, not tried on an NVIDIA card). Only `victory-amd.exe` and `bogdy.exe` are accepted.
- AMD: `BOGDY_ASYNC_COMPUTE=1` (`on`/`true`/`yes`) now puts the title's compute queues on a true D3D12 compute queue
  on an AMD card too (before, the variable did nothing there). Off by default on AMD; other cards unchanged (on unless
  `0`/`off`). Tests only; try it only if the GPU is the limit.
- AMD: `BOGDY_FG_PREWARM=1` also makes the frame generation context ahead with the layer's own FSR generation (no
  `BOGDY_FSR_FG_PROXY`, the usual AMD case), for the title's picture size; before, it only worked under AMD's swap
  chain. Not tried with the real runtime: making the context on another thread is assumed safe, as on the swap chain
  path. Tests only.
- AMD: `BOGDY_AMD_GPU_SPAN` (`1`/`on`/`true`/`yes`; never under Wine): two timestamps a frame on the graphics queue,
  in two tiny lists recorded once, and a line every 30 s with the card's span of a frame (first submission to the
  present's own). Nothing waits for the card. Off by default because it sends two more lists a frame. Tests only.
- More log lines for diagnosis (hitches, heap creation, frame generation context time, live pipeline count on NVIDIA;
  at the start the driver version, the card memory budget and the target; the pipeline blob counts at info, with the
  cause of each refusal code: driver changed, adapter changed or other).
- `scripts\CHECK_V26_CONTRACT.ps1`, the `bogdy-contract` crate and golden files made from 2.5.0: checks that the 2.5.0
  defaults of AMD and NVIDIA, the settings table and the cache classes did not change except as declared.

### Security
- `nvapi64.dll` is loaded from System32 only.
- `nv-profile` changes only one bit of one driver setting and creates no profile on `--remove`.
- `.gitignore` now also keeps keys, certificates, `.env*` files, `secrets/`, `*.bak` and `backups/` out of the repository.

### Known limits
- Intel is experimental and not tried on Intel hardware by this project.
- The NVIDIA items above exist because of device-loss reports; none has been run on an NVIDIA card.
- `docs/TEST_RESULTS.md` lists what was actually run and what was not.

## [2.2.0] - 2026-12-13

### Added
- AMD FidelityFX frame generation through a swap chain proxy (`BOGDY_FSR_FG_PROXY`), with its generated pictures
  counted in the performance overlay.
- Selective AMD pipeline startup that reuses the cached draw history.
- Engine Discord Rich Presence with its F10 row, and an option to skip the boot video (`VICTORY_SKIP_INTRO`).
- Ray tracing choice from the launcher accepted by the PLAY and PREPARE scripts.

### Changed
- Performance ports from other GPL-3.0 projects (listed in NOTICE.md) for pipeline waits, streaming and uploads.
- Source comments credit ported code through NOTICE.md; old alternative environment variable names were removed
  (only the `BOGDY_*` names are read).
- The source tree no longer carries the inherited launcher, Linux scripts, installer and mirror scripts; CI runs
  the Windows `cargo test` suite.
