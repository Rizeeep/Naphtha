//! The warm manifest: for each title pipeline made in an earlier run of the
//! same build, the name of its blob on disk (`super::blobs::name`), so that a
//! start after the first passes over a pipeline made only for its blob
//! (`super::make`, `Pending::make`) without translating its shaders or
//! describing its host pipeline (`HostPipeline::new`) to learn that name.
//!
//! Ported from upstream (upstream `pipeline/manifest.rs`,
//! GPL-3.0-or-later) and adapted to BOGDY's shader-cache identity and runtime
//! switches. Per-identity storage adapted from a contributor
//! (upstream #1314).
//!
//! A blob's name is a hash of the host description, which follows from the
//! title pipeline's key only for one build of everything between them: the
//! executable (translator, root signatures, the host's description of the
//! state), the translation's settings ([`translation_settings`]), the
//! screen effects left out (`crate::shader_cache::postfx_asked`), the
//! shader replacements, the static samplers' places (`super::samplers`), the
//! host's D3D12 runtime and the environment's switches. The file holds a hash
//! of all of them ([`Parts`]); each identity has its own file and its header
//! must still match. A name with this run's own sampler places is never
//! kept ([`note`]). A pipeline passed over by the manifest still has its blob
//! checked on disk (`super::blobs::on_disk`), so a missing or deleted blob is
//! made as before.
//!
//! Each `warm-manifest-v2-<identity>.bin` beside the blobs holds [`MAGIC`], the
//! identity (32 bytes), then records in strictly increasing key order. Each
//! record pairs a 16-byte title pipeline key with a 16-byte blob name. The
//! final 32 bytes are the BLAKE3 digest of the header and all records. A
//! damaged manifest is discarded in full because even an incorrect name can
//! refer to a usable blob for a different pipeline. When entries change,
//! `super::blobs::save_created` publishes the whole file by atomic rename.
//!
//! `BOGDY_WARM_MANIFEST` (read as `bogdy_core::switch::word_in` reads a word):
//! unset, empty, `1`, `on`, `true` or `yes` on; `0`, `off`, `false` or `no`
//! off; `verify` makes each pipeline the manifest would pass over anyway and
//! warns of an entry whose name differs. Any other value warns and is on.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use bogdy_shader::emit::Strips;

const FILE_PREFIX: &str = "warm-manifest-v2-";
/// Keep a few configurations across upgrades without accumulating a file per executable forever.
const KEEP_MANIFESTS: usize = 8;
const MAGIC: &[u8; 8] = b"VICMAN02";
/// The first of the identity's parts: a change of the format or of what a
/// name follows from changes it.
const VERSION: &[u8] = b"warm-manifest-v2";
const IDENTITY: usize = 32;
const HEADER: usize = MAGIC.len() + IDENTITY;
const RECORD: usize = 32;

/// Variables of these names change nothing a blob's name follows from:
/// runtime knobs, logging, UI/presentation toggles, stall and crash
/// diagnostics, and this switch itself.
const RUNTIME_ONLY: &[&str] = &[
    // Profile storage is independent of pipeline descriptions. The actual
    // post-processing settings are hashed separately in identity_now.
    "BOGDY_DATA_DIR",
    // Audio only (dsp.rs): no pipeline description reads them.
    "BOGDY_REVERB_BYPASS",
    "BOGDY_REVERB_BYPASS_GAIN",
    // The two guards only recover a fault of the title in the loader: no pipeline follows from them.
    "BOGDY_SCRIPT_GUARD",
    "BOGDY_PARACHUTE_GUARD",
    // Nulls of the title's own code, and the one safe start after a loss: no pipeline follows from either.
    "BOGDY_TITLE_GUARDS",
    // The title's own code only (bogdy-hle's pengvin fixes): no pipeline follows from them.
    "BOGDY_CBUF_GUARD",
    "BOGDY_CULL_AREA_F64",
    "BOGDY_JOB_CONTEXTS",
    "BOGDY_JOB_IDLE_FIRST",
    "BOGDY_PHONE_EXPOSURE",
    "BOGDY_POOL_FULL_RETURN",
    "BOGDY_SPIN_FIXES",
    "BOGDY_SAFE_AFTER_LOSS",
    // Frame generation's choice (the settings row, and whether AMD's swap chain is made): no pipeline description
    // reads it, and a safe start sets it. In the identity it cost that start its prepared list.
    "BOGDY_FRAME_GENERATION",
    "BOGDY_UPLOAD_ARENA_SHARED",
    "BOGDY_UPLOAD_ARENA_AHEAD",
    "BOGDY_HEAP_GROW_ONE",
    "BOGDY_UPLOAD_HEAP_RETAIN",
    "BOGDY_HOST_RAM_FLOOR_MB",
    // V2.6 8 GB step-down ladder: a runtime decision only.
    "BOGDY_VRAM_LADDER",
    "BOGDY_ASYNC_RESIDENT",
    "BOGDY_MIPS_READ_POOL",
    "BOGDY_TEXTURE_ALLOC_INFO_CACHE",
    "BOGDY_TEXTURE_AT_CACHE",
    "BOGDY_TEXHEAP_FAST_SEARCH",
    "BOGDY_CARD_HEAP_MB",
    "BOGDY_TEX_BLOCK_MB",
    "BOGDY_RECORD_PRIORITY",
    "BOGDY_TITLE_PRIORITY_MAX",
    "BOGDY_AUDIO_LOGICAL_CAP",
    "BOGDY_AUDIO_TIMING",
    "BOGDY_MIXER_CADENCE",
    "BOGDY_THIN_PRIORITY",
    "BOGDY_THIN_CORES",
    "BOGDY_THIN_THREADS",
    "BOGDY_THIN_EARLY_PRIORITY",
    "BOGDY_THIN_LARGEST_FIRST",
    // V2.8 CPU ports: submit's take order, mip 0 detiled once, plain
    // reads into mip buffers, kept texture layouts; no pipeline changes.
    "BOGDY_THIN_STEAL_SMALLEST",
    "BOGDY_MIP0_ONCE",
    "BOGDY_DSTORAGE_DIRECT_MIP",
    "BOGDY_LAYOUT_CACHE",
    "BOGDY_THIN_TRACE_MS",
    "BOGDY_PSO_BIND_TRACE_US",
    "BOGDY_PSO_PREBIND",
    "BOGDY_BG_ECORES",
    "BOGDY_PIPELINE_BANNER",
    "BOGDY_REFUSAL_PARK",
    "BOGDY_D3D12_BACKGROUND",
    "BOGDY_EXPOSURE_WAIT",
    "BOGDY_ALLOCATOR_PER_LIST",
    // When a command allocator is let go (issue #41, Wine): no pipeline depends on it.
    "BOGDY_ALLOCATOR_RECYCLE",
    // Execution only: read while the engine runs, none reaches a pipeline's
    // description or a shader's translation (threads, locks, presentation and
    // frame-generation pacing, memory budgets and placement, audio, input,
    // logging). As larp #6640 and #6448.
    "BOGDY_AMD_FSR_AUTOEXPOSURE", "BOGDY_AMD_FSR_PREEXPOSURE", "BOGDY_AMD_FSR_MASKS",
    "BOGDY_AMD_WORKER_CAP", "BOGDY_VIEW_STRIPES", "BOGDY_FSR_FG_PROXY", "BOGDY_FSR_HUDLESS",
    "BOGDY_FSR_FG_PACING_TUNING", "BOGDY_ANTILAG_WITH_FG", "BOGDY_FG_EVEN_START",
    "BOGDY_FG_PACE_MADE", "BOGDY_FG_TAKE_DUE", "BOGDY_FG_SHOWN_METER", "BOGDY_CARD_WAIT",
    "BOGDY_CARD_WAIT_BOUND_S", "BOGDY_DSTORAGE_WORKERS", "BOGDY_DSTORAGE_PRIORITY",
    "BOGDY_VRAM_GUARD", "BOGDY_VRAM_TARGET_PCT", "BOGDY_AMD_VRAM_PCT", "BOGDY_WRITERS",
    "BOGDY_CORES", "BOGDY_CORE_THREADS", "BOGDY_PRIORITY_BOOST", "BOGDY_COPY_ON_GRAPHICS",
    "BOGDY_WHOLE_GEOMETRY", "BOGDY_GPU_UPLOAD", "BOGDY_COLD_SKIP", "BOGDY_MEM_LOG",
    "BOGDY_AUDIO_ASYNC", "BOGDY_AUDIO_BUFFER_MS", "BOGDY_AUDIO_PRIORITY", "BOGDY_HAPTICS_GAIN_DB",
    "BOGDY_HAPTICS_LOG", "BOGDY_DUALSENSE", "BOGDY_HIDE_PAD_CURSOR", "BOGDY_PAD_EFFECTS_LOG",
    "BOGDY_PAD_SECONDS",
    // V2.6 AMD: memory layout and the title's settings block only.
    "BOGDY_AMD_VRAM_LEAN", "BOGDY_AMD_NIGHT", "BOGDY_AMD_F10_SHADOWS",
    // V2.8 AMD: the PS5 preset only raises fields of the title's settings block.
    "BOGDY_PRESET_PS5",
    // V3.0: whether the launcher's silence turns the PS5 preset off (settings only).
    "BOGDY_PRESET_PS5_STRICT",
    // A wait after the window visibility dispatch (issues #49-#51, #62): no pipeline depends on it.
    "BOGDY_AMD_NIGHT_BARRIER",
    // V2.6 TEST3 AMD: two timestamps a frame on the graphics queue (a log line); no pipeline changes.
    "BOGDY_AMD_GPU_SPAN",
    // V2.6 TEST3 AMD: guards and a patch in the title's own code; no pipeline changes.
    "BOGDY_CHILD_GUARD", "BOGDY_RECORD_GUARD", "BOGDY_AMD_HAIR_SUN_SHADOW",
    // V2.8 AMD: title fixes ported from PengVIn, patches in the title's own code; no pipeline changes.
    "BOGDY_AT_POOL_GROW", "BOGDY_HOLD_WATCHDOG", "BOGDY_CONST_HEAP_OVERFLOW", "BOGDY_SCENE_QUEUE",
    // V2.6 AMD stutter: a thread's priority and when empty heaps are made; no pipeline changes.
    "BOGDY_THIN_SUBMIT_BOOST", "BOGDY_PREMAKE_HEAPS", "BOGDY_FG_PREWARM",
    // Scheduling and input switches do not change a PSO (hodenbaer #1201).
    "BOGDY_PIPELINE_WORKERS",
    "BOGDY_PIPELINE_RECOVERY",
    "BOGDY_NV_COMPILER_PRIO",
    "BOGDY_LAZY_PIPELINES",
    "BOGDY_LAZY_DRAWN_REPLAY",
    "BOGDY_IN_WORLD_PIPELINE_WORKERS",
    "BOGDY_HITCH_MS",
    "BOGDY_RR_PREWARM_SR",
    "BOGDY_RR_FRESH_FRAMES",
    "BOGDY_PRELOAD",
    "BOGDY_KEEP_GRAPHICS_PIPELINES",
    "BOGDY_DRIVER_CACHE_TRIM", "BOGDY_KEEP_MIN_FREE_MB",
    "BOGDY_TILES_AFTER_COPIES", "BOGDY_COMPILER_GUARD",
    // Resource placement and which thread records the same command lists.
    "BOGDY_SHADOW_SLABS", "BOGDY_COPY_SLAB", "BOGDY_DEFER_LISTS",
    // V2.6 AMD: copies' heaps whose freed ranges are placed again (placement only).
    "BOGDY_COPY_SLAB_REUSE",
    // V2.7 AMD: how long retired host objects are held (lifetimes only).
    "BOGDY_RETIRE_HOLD",
    // V2.7 AMD: when a swap chain that is never resized ends the run (presentation only).
    "BOGDY_SWAPCHAIN_RETRY_MAX",
    // V2.7 AMD: a card wait counted again after a suspend of the PC (a watchdog's clock only).
    "BOGDY_CARD_WAIT_RESUME_S",
    // V2.7 AMD: how often the SDL pad thread wakes with no pad listed (input polling only).
    "BOGDY_IDLE_BACKOFF",
    // V2.7 AMD: which thread runs the title's save reads, quota queries and deletes (saves only).
    "BOGDY_ASYNC_SAVES",
    // V2.7 AMD (off by default): idle list scratch and command allocators freed under pressure (memory only).
    "BOGDY_IDLE_SCRATCH_FREE",
    // V2.7 AMD: where the lists' scratch (upload arena) is made, unset = as V2.6.0 (placement only).
    "BOGDY_AMD_UPLOAD_HEAP",
    // V2.7 AMD (off by default): lists with nothing to do skip the per-list submission steps (CPU only).
    "BOGDY_EMPTY_LIST_FAST",
    // V2.8 AMD (off by default): which threads make the heap pass's slots first (same descriptors; threads only).
    "BOGDY_HEAP_PASS_HELPERS", "BOGDY_HEAP_PASS_MIN",
    // V2.7 AMD (off by default): the title's 1-2 ms sleeps on a high-resolution timer (timing only).
    "BOGDY_HIRES_SLEEP",
    // V2.7 AMD (off by default): two barrier calls before a list constants copy made one (same barriers).
    "BOGDY_CONST_BARRIER_MERGE",
    // V2.7 AMD: a log line every 30 s, and frame generation paused at camera speed (presentation only).
    "BOGDY_FSR_CHECK_LINE",
    "BOGDY_FG_PAUSE_SPEED",
    "BOGDY_FSR_FG_PROXY_HUDLESS",
    // V2.8 wave C (presentation, frame generation and memory only; no pipeline follows from them).
    "BOGDY_FG_ADAPT",
    "BOGDY_FG_ADAPT_MIN_BASE",
    "BOGDY_FG_ADAPT_HOLD_MS",
    "BOGDY_FG_ADAPT_MAX_HZ",
    "BOGDY_FG_PACING_CHECK",
    "BOGDY_FG_POOL_TRIM",
    "BOGDY_FG_HYBRID_SPIN",
    "BOGDY_D3D12MA_TIGHT",
    "BOGDY_BENCH_DRED",
    "BOGDY_FRAME_LATENCY",
    "BOGDY_HEAP_NOT_ZEROED",
    "BOGDY_VRAM_BUDGET_EVENT",
    "BOGDY_FSR_FG_ASYNC",
    "BOGDY_FSR_INPUT_FIT",
    // V2.7 AMD: the pipeline blobs also kept in one file read whole (how they are read only; same names and blobs).
    "BOGDY_PIPELINE_PACK",
    // V2.8 AMD (off by default): translated shaders kept in one pack file (same keys, same bytes; how they are stored only).
    "BOGDY_SHADER_PACK",
    "BOGDY_KEEP_DRAWN_PIPELINES",
    "BOGDY_KEEP_WORLD_LOAD",
    "BOGDY_KEPT_MIPS_MB",
    "BOGDY_KEEP_QUAD",
    "BOGDY_TEX_KEEP_RECENT",
    "BOGDY_TEX_KEEP_FLOOR_MB",
    // V2.6 AMD: which kept textures a trim drops and the guard's steps; no pipeline changes.
    "BOGDY_TEX_KEEP_HOT",
    // V2.7 AMD (off by default): how much free space the kept textures' trim asks; no pipeline changes.
    "BOGDY_AMD_TRIM_RESERVE_MB",
    // V2.7 AMD (off by default): when empty card buffer heaps are released (memory only).
    "BOGDY_EMPTY_HEAP_RELEASE_S",
    // V2.7 AMD (off by default): which kept textures a trim drops first (order only, no pipeline changes).
    "BOGDY_AMD_KEPT_GHOSTS",
    // V2.7 AMD (off by default): card buffer heaps made ahead on a thread of their own (memory only).
    "BOGDY_CARD_HEAP_AHEAD",
    "BOGDY_PRESSURE_AT_TARGET",
    "BOGDY_NO_SPEED_DROP",
    // V2.4 A/B switches: scheduling and storage, never what a pipeline is.
    "BOGDY_DSTORAGE_BURST",
    "BOGDY_DSTORAGE_STORE_BATCH",
    "BOGDY_THIN_QUANTUM",
    "BOGDY_THIN_BACKS",
    // V2.4 CPU test switches: thread priorities, a worker's pause and a log line.
    "BOGDY_THIN_BOOST",
    "BOGDY_THIN_REWRITE_BOOST",
    "BOGDY_THIN_SLOW_MS",
    "BOGDY_DSTORAGE_YIELD_MS",
    // V2.4 list work: empty draws and dispatches are not translated (AMD; no pipeline or shader changes).
    "BOGDY_SKIP_EMPTY_DRAWS",
    "BOGDY_HEAP_RELEASE_THREAD",
    // V2.5 memory switches: where card buffers live and what the system keeps resident; no description follows.
    "BOGDY_ZEROED_HEAPS", "BOGDY_HEAP_SPARE_SECS", "BOGDY_RESIDENCY_PRIORITY", "BOGDY_ZERO_RETRY",
    "BOGDY_DETILE_POOL",
    // Diagnostic sampling profiler: reads threads, changes nothing a pipeline is.
    "BOGDY_PROFILE",
    "BOGDY_PROFILE_US",
    "BOGDY_PROFILE_THREADS",
    // V2.7 frame measuring: a CSV file and log fields; no pipeline changes.
    "BOGDY_FRAME_CSV",
    "BOGDY_FRAME_BREAKDOWN",
    // Frame pacing and memory reporting (upstream vodka 0.7.3).
    "BOGDY_FRAME_RATE",
    "BOGDY_MEM_LOG",
    "BOGDY_DSTORAGE_PREFETCH_MB",
    "BOGDY_DSTORAGE_PREFETCH_RECORD",
    "BOGDY_DSTORAGE_PREFETCH_MIN_FREE_MB",
    "BOGDY_QUAD_PREWARM",
    "BOGDY_QUAD_VARIANT_WAIT",
    "BOGDY_PIPELINE_WAIT_MS",
    "BOGDY_PIPELINE_HOLD_PRIORITY",
    // V2.5 A/B switches (off by default): which pipelines the workers make and when.
    "BOGDY_PIPELINE_FAMILY",
    "BOGDY_KEEP_COMPUTE",
    "BOGDY_PIPELINE_HOLD",
    // V2.7 AMD (off by default): the listed compute pipelines made at the start and kept; no description follows.
    "BOGDY_AMD_LOAD_ALL_COMPUTE",
    // V2.5: a common limit for the worker pools by physical cores (threads only).
    "BOGDY_THREAD_CAP",
    // Inert (V2.7 audit): no code reads it, so it does nothing. It stays listed so
    // that a launcher, script or user that still sets it keeps the same identity
    // (a name left out of this list joins the identity and would ask for a new
    // PREPARE).
    "BOGDY_PIPELINE_BLOBS_MEMORY_MB",
    "BOGDY_WORKER_STACK_MB",
    "BOGDY_LOG",
    "BOGDY_CARD_TIMES",
    // Private recording paths, sample position and pacing have no effect
    // on translated title shaders or the pipeline descriptions they use.
    "BOGDY_CAPTURE",
    "BOGDY_CAPTURE_FULLRES",
    "BOGDY_CAPTURE_WORLD",
    "BOGDY_CAPTURE_WORLD_EVERY",
    "BOGDY_CAPTURE_FRAMES",
    "BOGDY_REPLAY_CAPTURE",
    "BOGDY_REPLAY_AFTER",
    "BOGDY_REPLAY_LIVE",
    "BOGDY_REPLAY_UNPACED",
    "BOGDY_TABLE_REPLAY_CAPTURE",
    "BOGDY_TABLE_REPLAY_AFTER",
    "BOGDY_TRACY_FINE",
    "BOGDY_TRACY_WAIT",
    "BOGDY_WARM_MANIFEST",
    "BOGDY_STALL_S",
    "BOGDY_STACKS",
    "BOGDY_STACKS_AT_KILL",
    "BOGDY_TITLE_WATCHDOG",
    "BOGDY_SUBMIT_AHEAD",
    // V3.1 (T1): runtime-only switches.
    "BOGDY_SUBMIT_AHEAD_AFTER_TDR",
    // 3.1 Deluxe: when a submission's lists are sent, the same pipelines.
    "BOGDY_SUBMIT_AHEAD_SPLIT",
    "BOGDY_SUBMIT_EARLY",
    "BOGDY_CACHE_PURGE_AFTER_TDR",
    "BOGDY_FENCE_BYTES_UNIQUE",
    "BOGDY_RT_DEFER_UNMAP",
    // V3.1 (T2): RT build switches, the same pipelines.
    "BOGDY_RT_FULL_TLAS",
    "BOGDY_RT_SERIAL_BUILDS",
    "BOGDY_RT_BUILD_STAGE_BARRIER",
    "BOGDY_HIDE_PIPELINE_BANNER",
    "BOGDY_GAME_LANGUAGE",
    "BOGDY_WEATHER_FIX",
    "BOGDY_VSYNC",
    "BOGDY_NO_TEARING",
    "BOGDY_PERF_OVERLAY",
    "BOGDY_PANEL_SCALE",
    // V3.1 Deluxe: the start picture.
    "BOGDY_SPLASH",
    // V3.1 Deluxe: where the F9 panel stands, and the thread F10 is drawn by.
    "BOGDY_PANEL_SHIFT",
    "BOGDY_F10_WORKER",
    "BOGDY_OVERLAY_THEME",
    "BOGDY_DLSS_PRESET",
    "BOGDY_XESS_FG",
    // Which title patches are applied for the picture's shape; no description follows from it.
    "BOGDY_ULTRAWIDE",
    // Input and prompts. Keep these exact so an unrelated new switch
    // still participates in the identity by default.
    "BOGDY_MOUSE_RAW_THREAD",
    "BOGDY_INPUT_SCRIPT",
    // V2.8 repeatable route (scripts/ROUTE_TEST.ps1): the route recorded, and where `done` is written.
    "BOGDY_INPUT_RECORD",
    "BOGDY_INPUT_SCRIPT_OUT",
    "BOGDY_CONTROLS",
    "BOGDY_PROMPTS",
    // The keyboard and mouse layer off (controller only, issue #2): input only, no shader depends on it.
    "BOGDY_MNK",
    "BOGDY_MNK_BINDINGS",
    "BOGDY_DS_TRIGGERS",
    "BOGDY_DS_TRIGGER_STRENGTH",
    "BOGDY_DS_TRIGGER_STRENGTH_L",
    "BOGDY_DS_TRIGGER_STRENGTH_R",
    "BOGDY_DS_LEFT_AIM",
    "BOGDY_MNK_RADIO_KEYS",
    "BOGDY_DS_TRIGGER_RUMBLE",
    "BOGDY_DS_HAPTICS",
    "BOGDY_DS_LIGHTBAR",
    "BOGDY_DS_TOUCHPAD",
    "BOGDY_DS_SDL",
    // Store entitlements, the DirectStorage cap and queue/thread layout.
    "BOGDY_OWNED",
    "BOGDY_DSTORAGE_CACHE_GB",
    "BOGDY_INFLATE_CACHE_MB",
    "BOGDY_INFLATE_STATS",
    "BOGDY_ARENA_KEEP",
    "BOGDY_SUBRENDER_WORKERS",
    "BOGDY_ASYNC_COMPUTE",
    "BOGDY_ASYNC_OVERLAP",
    "BOGDY_TITLE_ASYNC",
    "BOGDY_HEAP_DIRECT",
    "BOGDY_OBJECT_DIRECT",
    "BOGDY_BARRIER_MERGE",
    "BOGDY_SHED_DXIL",
    "BOGDY_COMPACT_TEXTURES",
    "BOGDY_COMPACT_TIMING",
    "BOGDY_GPU_DETILE",
    "BOGDY_DLSS_KEEP_SR",
    "BOGDY_DLSS_BIAS_MASK",
    "BOGDY_MMCSS_RELAY",
    "BOGDY_ALIAS_TILED",
    "BOGDY_ALIAS_SHARE",
    "BOGDY_ALIAS_OWN",
    "BOGDY_ALIAS_WHOLE",
    "BOGDY_ALIAS_SHARE_MIN",
    "BOGDY_LATEWARP_PATH",
    "BOGDY_JOIN_WAKE",
    "BOGDY_WAIT_SPIN_US",
    "BOGDY_XMEM_SHARDS",
    "BOGDY_CORES_DOMAIN_MIN",
    "BOGDY_DSP_FMA",
    "BOGDY_ITE_MEMO_LOG2",
    "BOGDY_PRIORITY_CLASS",
    // Which recording thread takes which render phase (measured): no pipeline follows from it.
    "BOGDY_SUBRENDER_ORDER",
    "BOGDY_PHASE_QUEUE_WAIT",
    "BOGDY_LIGHTING_FIRST",
    "BOGDY_PIPELINE_STUCK_S",
    "BOGDY_DSTORAGE_ADAPTIVE",
    "BOGDY_DSTORAGE_STAGING_MB",
    "BOGDY_STAGING_IDLE_MS",
    "BOGDY_PREPARE_DRAWN",
    "BOGDY_PREPARE_WARMUP",
    // Crash diagnostics: a run with them on keeps the warm manifest.
    "BOGDY_D3D12_DRED",
    "BOGDY_D3D12_DEBUG",
    "BOGDY_D3D12_GBV",
    "BOGDY_XESS_REACTIVE",
    // V2.5 stability: which draws run, how a crash is reported; no translation or key.
    "BOGDY_AMD_LEAVE_OUT",
    // What a draw binds for a view with no host copy, and the size of a vertex or index view.
    "BOGDY_ZERO_UNSET_VIEWS",
    "BOGDY_CUT_INPUT_VIEWS",
    // How an unhandled exception is reported: the small dump beside the crash log.
    "BOGDY_CRASH_MINIDUMP",
    // V2.5, NVIDIA only, experimental (`crate::nvonly`): memory placement, a
    // slot's hold, residency order and the cores of a compile; none reaches
    // a pipeline's description or a shader's translation.
    "BOGDY_NV_ALIAS_SHARE_BY_NEED",
    "BOGDY_NV_HOLD_FREED_VIEWS",
    "BOGDY_NV_DLSSG_RELEASE_WHEN_OFF",
    "BOGDY_NV_RESIDENCY_PRIORITY",
    "BOGDY_NV_PRELOAD_L3",
    // V2.6, NVIDIA only: diagnostics (DRED, memory watch).
    "BOGDY_NV_DRED",
    "BOGDY_NV_WATCH",
    "BOGDY_NV_REMOVAL_DUMP",
    "BOGDY_NV_PSO_LEAN",
    "BOGDY_NV_PSO_LEAN_MAX",
    "BOGDY_NV_NIGHT",
    // V2.7 loader: whether an image's header values are checked before use; no pipeline changes.
    "BOGDY_LOADER_STRICT",
    // V2.8 stability (wave A): crash data, no pipeline changes.
    "BOGDY_AMD_DRED",
    // Descriptor slots' reuse and sampler descriptors (not part of a pipeline).
    "BOGDY_SLOT_HOLD_INFLIGHT",
    "BOGDY_SAMPLER_SANITIZE",
    // Paging waits and empty heaps given back (no pipeline changes).
    "BOGDY_PAGING_HEARTBEAT",
    "BOGDY_PAGING_SHED",
    // Host barriers of pooled textures (recorded per list, not in a pipeline).
    "BOGDY_ALIAS_INIT",
    "BOGDY_ALIAS_SYNC_ALL",
    // Submission lock and the drawn-pipelines list's length.
    "BOGDY_LINE_WAIT_UNLOCK",
    "BOGDY_DRAWN_CAP",
    // V2.8 stability (wave B): which dispatches and frames run, barriers, resets; no pipeline changes.
    "BOGDY_RT_HOLD_FRAMES",
    "BOGDY_FSR_FG_HOLD_FRAMES",
    "BOGDY_GUARD_RT_DISPATCH",
    // V3.0 hangs (#323, #342): whether three indirect dispatches run in parts; no pipeline changes.
    "BOGDY_INDIRECT_SPLIT_V30",
    "BOGDY_RT_SCRATCH_BARRIERS",
    "BOGDY_AMD_LEAVE_OUT_FROGSWATER",
    "BOGDY_UPSCALER_PAUSE_RESET",
    "BOGDY_MESH_WARM",
    // 3.1 Deluxe: which made pipelines are kept; none is described another way.
    "BOGDY_PIPELINE_UNSEEN",
    // V2.8: whether the AMD-only refusal also shows a message box; the program ends before a pipeline exists.
    "BOGDY_NO_DIALOG",
    // V3.0 (T2, CPU): which thread records and presents, how lists of barriers are
    // prepared, what is counted and logged; no pipeline description reads them.
    "BOGDY_CPU_PROFILE",
    "BOGDY_FG_WAITABLE_DRAIN",
    "BOGDY_FG_WORKER",
    "BOGDY_BARRIER_LIST_FAST",
    "BOGDY_ALLOC_COUNT",
    "BOGDY_ALLOC_END_STATS",
    "BOGDY_MIMALLOC_STATS",
    // V2.8 (fence of the title's lists): when an unlanded list is given up; no pipeline changes.
    "BOGDY_LIST_FENCE_GIVE_UP",
    // V3.0 T4 ports: failure reports, barriers, slot and pager reuse, RT ordering, upscaler changes in F10.
    "BOGDY_DRED_GATE",
    "BOGDY_CARD_COPY_BARRIERS",
    "BOGDY_UPSCALER_VRAM_REFUSE",
    "BOGDY_DEFER_UPSCALER_RESET",
    "BOGDY_RT_SCOPED_BARRIERS",
    "BOGDY_RT_UNSUBMITTED_GUARD",
    "BOGDY_PAGER_READ_HOLD",
    "BOGDY_SLOT_TWO_PHASE",
    // V3.0 T1 (memory): fence early path, pressure, trim, hold bytes, FG reserve, census; no pipeline reads them.
    "BOGDY_LIST_FENCE_EARLY",
    "BOGDY_LIST_FENCE_ALARM_MB",
    // Audit A #1: the early path's pressure, and a given-up list's late submission dropped.
    "BOGDY_LIST_FENCE_EARLY_PRESSURE",
    "BOGDY_LIST_FENCE_LATE_SKIP",
    // fix/v30-fence-batches: the early path past its stale bound, and what is due let go in batches.
    "BOGDY_LIST_FENCE_EARLY_STALE",
    "BOGDY_LIST_FENCE_RELEASE_BATCH",
    // V3.1 T3 (VRAM): list fence object cap, alias heap split, placed texture eviction; no pipeline reads them.
    "BOGDY_LIST_FENCE_CAP_MB",
    "BOGDY_MEMORY_RETREAT",
    "BOGDY_VRAM_GUARD_ROOM",
    "BOGDY_COPIES_AT_TARGET",
    "BOGDY_LIST_FENCE_CAP_OBJECTS",
    "BOGDY_ALIAS_HEAP_MAX_MB",
    "BOGDY_HOLD_REAL_BYTES",
    "BOGDY_PRESSURE_REUSABLE",
    "BOGDY_PRESSURE_KEEP_NEAR",
    "BOGDY_TRIM_REACTIVE",
    "BOGDY_FG_VRAM_RESERVE_MB",
    "BOGDY_TEX_CENSUS",
    // V3.0 T5: a test tool that writes the settings schema.
    "BOGDY_WRITE_SCHEMA",
    // V3.0 T7 (candidate C): frame generation past 2x (FSR's numGeneratedFrames, the engine's own warp and
    // its least base rate); read at present time, no title pipeline description reads them.
    "BOGDY_FSR_FG_GENERATED",
    "BOGDY_FG_OWN_MULTI",
    "BOGDY_FG_OWN_MULTI_MIN_FPS",
];
/// Nor do those with these prefixes.
const RUNTIME_ONLY_PREFIXES: [&str; 4] = ["BOGDY_PRELOAD_", "BOGDY_LOG_", "BOGDY_FRAME_WARP", "BOGDY_CORE_V3"];

/// `BOGDY_WARM_MANIFEST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    Verify,
}

/// The words `BOGDY_WARM_MANIFEST` takes.
const WORDS: [&str; 9] = ["0", "off", "false", "no", "1", "on", "true", "yes", "verify"];

/// `BOGDY_WARM_MANIFEST`'s mode: on unless an off word or `verify`; a value
/// that is none of [`WORDS`] warns and is on.
fn parse_mode(value: Option<&OsStr>) -> Mode {
    let Some(raw) = value else { return Mode::On };
    let lossy = raw.to_string_lossy();
    let said = lossy.trim();
    if said.is_empty() {
        return Mode::On;
    }
    match WORDS.iter().copied().find(|w| w.eq_ignore_ascii_case(said)) {
        Some("0" | "off" | "false" | "no") => Mode::Off,
        Some("verify") => Mode::Verify,
        Some(_) => Mode::On,
        None => {
            tracing::warn!(
                "BOGDY_WARM_MANIFEST: {raw:?} is none of {}; ignored",
                WORDS.join(", ")
            );
            Mode::On
        }
    }
}

/// What `Pending::make` does with a pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Warm {
    /// Describes and makes it as without a manifest (`blobs::unless_on_disk`).
    Normal,
    /// Passes it over: its blob is on disk under the name the manifest has.
    Skip,
    /// Describes it as without a manifest and checks the name against it.
    Verify,
}

/// What `Pending::make` does with a pipeline made only for its blob
/// (`warming`), given whether the manifest has a name for it (`listed`) and
/// whether a blob of that name is on disk.
pub(crate) fn warm_decision(mode: Mode, warming: bool, listed: bool, on_disk: bool) -> Warm {
    if !warming || !listed || !on_disk {
        return Warm::Normal;
    }
    match mode {
        Mode::Off => Warm::Normal,
        Mode::On => Warm::Skip,
        Mode::Verify => Warm::Verify,
    }
}

/// Pipelines passed over by the manifest, and entries `verify` found wrong.
pub(crate) static SKIPPED: AtomicU64 = AtomicU64::new(0);
pub(crate) static MISMATCHED: AtomicU64 = AtomicU64::new(0);

type Entries = HashMap<[u8; 16], [u8; 16]>;

struct Loaded {
    mode: Mode,
    path: PathBuf,
    identity: [u8; IDENTITY],
    state: Mutex<State>,
    trimmed: Once,
}

struct State {
    entries: Entries,
    /// Changed since the file was read or written.
    dirty: bool,
}

static MANIFEST: OnceLock<Loaded> = OnceLock::new();
/// One save at a time, in the order their contents were taken.
static FLUSHING: Mutex<()> = Mutex::new(());

fn state(loaded: &Loaded) -> std::sync::MutexGuard<'_, State> {
    loaded.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads the manifest of this build, if it is on (`make::listed`, before
/// the listed pipelines are queued; until then every pipeline is made as
/// without one). Hashes the executable, on the calling thread.
pub(crate) fn load() {
    if MANIFEST.get().is_some() {
        return;
    }
    let mode = parse_mode(std::env::var_os("BOGDY_WARM_MANIFEST").as_deref());
    if mode == Mode::Off {
        tracing::info!("pipeline warm manifest: off (BOGDY_WARM_MANIFEST)");
        return;
    }
    let Some(dir) = super::blobs::entries_dir() else {
        tracing::debug!("pipeline warm manifest: off, the pipelines' blobs are not kept on disk");
        return;
    };
    let began = std::time::Instant::now();
    let Some(identity) = identity_now(dir) else { return };
    let (loaded, found) = load_from(dir, identity, mode);
    let count = state(&loaded).entries.len();
    if MANIFEST.set(loaded).is_err() {
        return;
    }
    let ms = began.elapsed().as_millis() as u64;
    if count > 0 {
        tracing::info!(
            entries = count,
            file = found,
            ?mode,
            ms,
            "pipeline warm manifest: loaded, pipelines with a blob on disk are passed over undescribed"
        );
    } else {
        tracing::info!(file = found, ?mode, ms, "pipeline warm manifest: no entries");
    }
}

fn manifest_path(dir: &Path, identity: &[u8; IDENTITY]) -> PathBuf {
    let hex = blake3::Hash::from_bytes(*identity).to_hex();
    dir.join(format!("{FILE_PREFIX}{hex}.bin"))
}

/// Rebuild missing or invalid manifests from the usual pipeline descriptions.
/// Leave both forms of unchecked v1 manifest untouched for downgrades.
fn load_from(dir: &Path, identity: [u8; IDENTITY], mode: Mode) -> (Loaded, &'static str) {
    let path = manifest_path(dir, &identity);
    let read = match std::fs::read(&path) {
        Ok(bytes) => decode(&bytes, &identity).ok_or("invalid manifest"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err("none"),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "pipeline warm manifest: not read, written anew");
            Err("unreadable")
        }
    };
    let (entries, found) = match read {
        Ok(entries) => {
            // A fully warm configuration can run for months without a
            // checkpoint. Count a successful load for retention too, once
            // per process. Read-only caches remain usable.
            if path.symlink_metadata().is_ok_and(|m| m.is_file())
                && let Ok(file) = File::options().write(true).open(&path)
            {
                let _ = file.set_modified(std::time::SystemTime::now());
            }
            (entries, "current")
        }
        Err(reason) => (Entries::new(), reason),
    };
    let state = Mutex::new(State { entries, dirty: false });
    (Loaded { mode, path, identity, state, trimmed: Once::new() }, found)
}

/// The mode of a loaded manifest; [`Mode::Off`] without one.
pub(crate) fn mode() -> Mode {
    MANIFEST.get().map_or(Mode::Off, |loaded| loaded.mode)
}

/// The blob's name the manifest has for the title pipeline with `key`.
pub(crate) fn expected(key: &str) -> Option<String> {
    let loaded = MANIFEST.get()?;
    let key = hex16(key)?;
    let name = *state(loaded).entries.get(&key)?;
    Some(to_hex(&name))
}

/// The title pipeline with `key` was made, loaded or passed over under the
/// blob's name `name` (`blobs::take_last_name`). A key or name that is not
/// 32 lower-case hex digits is not kept. A name that holds this run's own
/// static sampler places (`run_own`, `super::samplers::take_run_own`) is not
/// kept either, and drops the key's entry: a later run never reads that blob,
/// and would pass the pipeline over for an older one of another name.
pub(crate) fn note(key: &str, name: Option<String>, run_own: bool) {
    let Some(loaded) = MANIFEST.get() else { return };
    let mut state = state(loaded);
    if described_into(&mut state.entries, key, name.as_deref(), run_own) {
        state.dirty = true;
    }
}

/// [`note`] in `entries`; whether that changed them.
fn described_into(entries: &mut Entries, key: &str, name: Option<&str>, run_own: bool) -> bool {
    if run_own {
        return hex16(key).is_some_and(|key| entries.remove(&key).is_some());
    }
    name.is_some_and(|name| note_into(entries, key, name))
}

/// Puts `key`'s `name` in `entries`; whether that changed them.
fn note_into(entries: &mut Entries, key: &str, name: &str) -> bool {
    let (Some(key), Some(name)) = (hex16(key), hex16(name)) else { return false };
    entries.insert(key, name) != Some(name)
}

/// Drops the entry of the title pipeline with `key`.
pub(crate) fn forget(key: &str) {
    let (Some(loaded), Some(key)) = (MANIFEST.get(), hex16(key)) else { return };
    let mut state = state(loaded);
    if state.entries.remove(&key).is_some() {
        state.dirty = true;
    }
}

/// `verify`: whether the name the pipeline with `key` was described under
/// (`actual`) is the one the manifest has; a mismatch is counted and said.
pub(crate) fn verified(key: &str, expected: &str, actual: Option<&str>) -> bool {
    if actual == Some(expected) {
        return true;
    }
    let n = MISMATCHED.fetch_add(1, Ordering::Relaxed);
    if n < 16 {
        tracing::warn!(
            pipeline = key,
            expected,
            actual = actual.unwrap_or("none"),
            "pipeline warm manifest: an entry names another blob than the pipeline's (BOGDY_WARM_MANIFEST=verify), it is replaced"
        );
    }
    false
}

/// An executable change can rebuild the manifest entirely from existing
/// blobs. Neither new blob writes nor new title creations are required.
pub(super) fn waiting() -> bool {
    MANIFEST.get().is_some_and(|loaded| state(loaded).dirty)
}

/// Writes the manifest if it changed (`blobs::save_created`): the number of
/// entries written, `None` without a manifest or a change. A failed write
/// is tried again at the next save.
pub(crate) fn flush() -> Option<io::Result<usize>> {
    flush_loaded(MANIFEST.get()?)
}

fn flush_loaded(loaded: &Loaded) -> Option<io::Result<usize>> {
    let _one = FLUSHING.lock().unwrap_or_else(|e| e.into_inner());
    let entries: Vec<([u8; 16], [u8; 16])> = {
        let mut state = state(loaded);
        if !state.dirty {
            return None;
        }
        state.dirty = false;
        state.entries.iter().map(|(k, v)| (*k, *v)).collect()
    };
    let count = entries.len();
    let bytes = encode(&loaded.identity, entries);
    match write_whole(&loaded.path, &bytes) {
        Ok(()) => {
            loaded.trimmed.call_once(|| trim_manifests(&loaded.path));
            tracing::debug!(
                entries = count,
                skipped = SKIPPED.load(Ordering::Relaxed),
                mismatched = MISMATCHED.load(Ordering::Relaxed),
                "pipeline warm manifest: written"
            );
            Some(Ok(count))
        }
        Err(e) => {
            state(loaded).dirty = true;
            Some(Err(e))
        }
    }
}

/// Retention only needs to recognize our own files. Reuse also requires the digest.
fn matches_header(header: &[u8; HEADER], identity: &[u8; IDENTITY]) -> bool {
    header.starts_with(MAGIC) && header[MAGIC.len()..] == identity[..]
}

/// Verify the entire snapshot before trusting any mapping.
fn decode(bytes: &[u8], identity: &[u8; IDENTITY]) -> Option<Entries> {
    let (body, digest) = bytes.split_last_chunk::<{ blake3::OUT_LEN }>()?;
    let (header, payload) = body.split_first_chunk::<HEADER>()?;
    let (records, tail) = payload.as_chunks::<RECORD>();
    if !matches_header(header, identity) || !tail.is_empty() || blake3::hash(body).as_bytes() != digest {
        return None;
    }
    let mut entries = Entries::with_capacity(records.len());
    let mut previous = None;
    for record in records {
        let (key, name) = record.split_first_chunk::<16>()?;
        if previous.is_some_and(|last| last >= key) {
            return None;
        }
        previous = Some(key);
        entries.insert(*key, name.try_into().ok()?);
    }
    Some(entries)
}

/// The file of `entries` (in sorted order, so that one content is one file).
fn encode(identity: &[u8; IDENTITY], mut entries: Vec<([u8; 16], [u8; 16])>) -> Vec<u8> {
    entries.sort_unstable();
    let mut bytes = Vec::with_capacity(HEADER + entries.len() * RECORD + blake3::OUT_LEN);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(identity);
    for (key, name) in entries {
        bytes.extend_from_slice(&key);
        bytes.extend_from_slice(&name);
    }
    let digest = blake3::hash(&bytes);
    bytes.extend_from_slice(digest.as_bytes());
    bytes
}

/// Writes `bytes` to a temporary name beside `path`, renamed over it when
/// whole: the file under `path` is always a whole one.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = File::create(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_data()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Best effort after the first successful publication. Keep this file and
/// the most recently used others. Never walk blob buckets or touch the
/// older formats, temporary files, links or a file whose header doesn't match.
fn trim_manifests(current: &Path) {
    let Some(dir) = current.parent() else { return };
    let Ok(files) = std::fs::read_dir(dir) else { return };
    let mut others: Vec<_> = files.flatten().filter_map(|file| {
        let name = file.file_name();
        let hex = name.to_str()?.strip_prefix(FILE_PREFIX)?.strip_suffix(".bin")?;
        let identity = *blake3::Hash::from_hex(hex).ok()?.as_bytes();
        let path = file.path();
        if path == current || path != manifest_path(dir, &identity) || !file.file_type().ok()?.is_file() {
            return None;
        }
        Some((file.metadata().ok()?.modified().ok()?, path, identity))
    }).collect();
    if others.len() < KEEP_MANIFESTS {
        return;
    }
    others.sort_unstable();
    let mut kept = 1;
    for (modified, path, identity) in others.into_iter().rev() {
        let mut header = [0; HEADER];
        if File::open(&path).and_then(|mut f| f.read_exact(&mut header)).is_err()
            || !matches_header(&header, &identity)
        {
            continue;
        }
        if kept < KEEP_MANIFESTS {
            kept += 1;
            continue;
        }
        // Another process may have replaced this manifest during the scan.
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.modified().ok() == Some(modified)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 32 lower-case hex digits as 16 bytes; `None` for anything else.
fn hex16(text: &str) -> Option<[u8; 16]> {
    let digits = text.as_bytes();
    if digits.len() != 32 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0u8; 16];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks_exact(2)) {
        *byte = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(bytes)
}

fn to_hex(bytes: &[u8; 16]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(32), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

/// What a blob's name follows from, beyond the title pipeline's key.
#[derive(Clone)]
struct Parts {
    /// The blobs' folder (adapter, driver and PIX mode, or vkd3d-proton's host).
    dir: Vec<u8>,
    /// The executable's hash: the translator, the host's description of a
    /// pipeline and every other compiled part.
    exe: [u8; 32],
    /// The translation's settings ([`translation_settings`]); its sources
    /// are in [`Parts::exe`].
    translation: [u8; 32],
    /// The screen effects left out (`crate::shader_cache::postfx_asked`):
    /// given by the settings file, not the environment, they change the
    /// translation of the programs they strip and drop their replacements.
    postfx: Strips,
    diagnostics: bool,
    /// The shader replacements (`crate::shader_replace::identity`).
    replacements: [u8; 32],
    /// What the static samplers' places in a name are this run
    /// (`super::samplers::identity`): the list's, none, or this run's own.
    samplers: &'static [u8],
    /// The static samplers' raise (`crate::sampler::static_aniso_identity`):
    /// empty while `BOGDY_AMD_STATIC_ANISO` is off, and then left out of the
    /// identity, which stays every other run's.
    static_aniso: Vec<u8>,
    /// V3.0: the static samplers' fixed bias (`crate::mip_bias::static_identity`):
    /// empty while `BOGDY_MIP_BIAS_STATIC` is off, and then left out of the
    /// identity, which stays every other run's.
    static_mip_bias: Vec<u8>,
    /// The loaded D3D12 runtime's modules: path and bytes.
    modules: [Vec<u8>; 2],
    /// The `BOGDY_` and `VKD3D_` variables that may change a description.
    env: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Parts {
    fn identity(&self) -> [u8; IDENTITY] {
        let mut hash = blake3::Hasher::new();
        let mut part = |bytes: &[u8]| {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        };
        part(VERSION);
        part(&self.dir);
        part(&self.exe);
        part(&self.translation);
        let postfx = self.postfx;
        part(&[postfx.vignette, postfx.gradient, postfx.dof, postfx.heat_haze].map(u8::from));
        part(&[u8::from(self.diagnostics)]);
        part(&self.replacements);
        part(self.samplers);
        if !self.static_aniso.is_empty() {
            part(&self.static_aniso);
        }
        if !self.static_mip_bias.is_empty() {
            part(&self.static_mip_bias);
        }
        for module in &self.modules {
            part(module);
        }
        part(&(self.env.len() as u64).to_le_bytes());
        for (key, value) in &self.env {
            part(key);
            part(value);
        }
        *hash.finalize().as_bytes()
    }
}

/// This run's identity, `None` (no manifest) if the executable cannot be read.
fn identity_now(dir: &Path) -> Option<[u8; IDENTITY]> {
    let exe = match exe_hash() {
        Ok(exe) => exe,
        Err(e) => {
            tracing::warn!(error = %e, "pipeline warm manifest: off, the executable cannot be read");
            return None;
        }
    };
    // Key the same active shadow variant as the pipeline workers. Without a
    // selected adapter there is no reliable replacement identity to reuse.
    crate::host::host()?;
    let parts = Parts {
        dir: dir.as_os_str().as_encoded_bytes().to_vec(),
        exe,
        translation: translation_settings(),
        // The settings file is read before the title runs (`bogdy_hle::settings::load`),
        // so before its first pipeline loads the manifest (`make::listed`).
        postfx: crate::shader_cache::postfx_asked(),
        diagnostics: cfg!(feature = "diagnostics"),
        replacements: crate::shader_replace::identity(),
        // After the host is made: its device primes the samplers.
        samplers: super::samplers::identity(),
        static_aniso: crate::sampler::static_aniso_identity(),
        static_mip_bias: crate::mip_bias::static_identity(),
        modules: [module("d3d12.dll"), module("D3D12Core.dll")],
        env: blob_env(std::env::vars_os()),
    };
    Some(parts.identity())
}

/// The settings a translation runs with, matching `crate::shader_cache::build`.
fn translation_settings() -> [u8; 32] {
    translation_settings_for(bogdy_shader::emit::host_float_bits())
}

fn translation_settings_for(float_bits: u32) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(&bogdy_shader::emit::loop_limit().to_le_bytes());
    crate::descriptor::host::probe_view_limit();
    hash.update(&bogdy_shader::emit::view_heap_limit().to_le_bytes());
    hash.update(&bogdy_shader::emit::view_title_limit().to_le_bytes());
    hash.update(&[u8::from(bogdy_shader::emit::host_uses_wave32())]);
    hash.update(&bogdy_shader::emit::host_max_wave().to_le_bytes());
    hash.update(&float_bits.to_le_bytes());
    crate::shader_cache::hash_amd_settings(&mut hash);
    hash.update(&[u8::from(bogdy_shader::emit::host_nvidia())]);
    hash.update(&bogdy_shader::emit::shader_opt().to_le_bytes());
    hash.update(&(bogdy_shader::SWITCHES.len() as u64).to_le_bytes());
    for name in bogdy_shader::SWITCHES {
        hash.update(&(name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        match std::env::var_os(name) {
            Some(value) => {
                let value = value.as_encoded_bytes();
                hash.update(&[1]);
                hash.update(&(value.len() as u64).to_le_bytes());
                hash.update(value);
            }
            None => {
                hash.update(&[0]);
            }
        }
    }
    *hash.finalize().as_bytes()
}

fn exe_hash() -> io::Result<[u8; 32]> {
    let file = File::open(std::env::current_exe()?)?;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(file)?;
    Ok(*hash.finalize().as_bytes())
}

/// The loaded module `name`: its path and the bytes of its file, or that it
/// is not loaded.
fn module(name: &str) -> Vec<u8> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    const ROOM: usize = 32_768;
    let mut out = name.as_bytes().to_vec();
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a terminated name; no reference is taken.
    let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if handle.is_null() {
        out.extend_from_slice(b": not loaded");
        return out;
    }
    let mut path = vec![0u16; ROOM];
    // SAFETY: a module's handle and a buffer of the length given.
    let length = unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), ROOM as u32) } as usize;
    let Some(path) = path.get(..length).filter(|p| !p.is_empty() && p.len() < ROOM) else {
        out.extend_from_slice(b": no path");
        return out;
    };
    let path = PathBuf::from(OsString::from_wide(path));
    out.extend_from_slice(b": ");
    out.extend_from_slice(path.as_os_str().as_encoded_bytes());
    match module_bytes(&path) {
        Ok(identity) => {
            out.push(1);
            out.extend_from_slice(&identity);
        }
        Err(e) => {
            out.push(0);
            out.extend_from_slice(format!(" unreadable {:?}", e.kind()).as_bytes());
        }
    }
    out
}

/// The bytes of the file at `path`, hashed: a replaced module changes this
/// even when its size and modification time are put back.
fn module_bytes(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(&mut file)?;
    Ok(*hash.finalize().as_bytes())
}

/// Whether the variable `key` may change what a pipeline is described as.
fn affects_blobs(key: &OsStr) -> bool {
    let key = key.to_string_lossy().to_ascii_uppercase();
    (key.starts_with("BOGDY_") || key.starts_with("VKD3D_"))
        // translation_settings_for already hashes the selected pass mask.
        // For example, RX 9070 auto and an explicit "on" emit the same DXIL.
        && key != "BOGDY_AMD_FAST_FP"
        && !RUNTIME_ONLY.contains(&key.as_str())
        && !RUNTIME_ONLY_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

/// Those of `vars` that [`affects_blobs`], sorted by name and value.
fn blob_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut env: Vec<_> = vars
        .filter(|(key, _)| affects_blobs(key))
        .map(|(key, value)| (key.as_encoded_bytes().to_vec(), value.as_encoded_bytes().to_vec()))
        .collect();
    env.sort();
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts() -> Parts {
        Parts {
            dir: b"F:/cache/pipelines/blobs".to_vec(),
            exe: [1; 32],
            translation: [2; 32],
            postfx: Strips::default(),
            diagnostics: false,
            replacements: [3; 32],
            samplers: b"title places",
            static_aniso: Vec::new(),
            static_mip_bias: Vec::new(),
            modules: [b"d3d12.dll: C:/w/d3d12.dll".to_vec(), b"D3D12Core.dll: not loaded".to_vec()],
            env: vec![(b"BOGDY_X".to_vec(), b"1".to_vec())],
        }
    }

    #[test]
    fn should_change_the_identity_only_when_the_static_mip_bias_is_on() {
        let base = parts();
        let mut on = parts();
        on.static_mip_bias = b"static mip bias -0.5000".to_vec();
        assert_ne!(base.identity(), on.identity());
        let mut other = on.clone();
        other.static_mip_bias = b"static mip bias -0.2500".to_vec();
        assert_ne!(on.identity(), other.identity());
        // Off (empty), the identity is the same as without the field.
        let mut off = parts();
        off.static_mip_bias = Vec::new();
        assert_eq!(base.identity(), off.identity());
    }

    #[test]
    fn should_change_the_identity_only_when_static_aniso_is_on() {
        let base = parts();
        let mut on = parts();
        on.static_aniso = b"static aniso wrap at least 16 skip ".to_vec();
        assert_ne!(base.identity(), on.identity());
        let mut other = on.clone();
        other.static_aniso = b"static aniso wrap at least 8 skip ".to_vec();
        assert_ne!(on.identity(), other.identity());
        // Off, the identity is the one written before the field existed.
        let mut hash = blake3::Hasher::new();
        let mut part = |bytes: &[u8]| {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        };
        part(VERSION);
        part(&base.dir);
        part(&base.exe);
        part(&base.translation);
        let postfx = base.postfx;
        part(&[postfx.vignette, postfx.gradient, postfx.dof, postfx.heat_haze].map(u8::from));
        part(&[u8::from(base.diagnostics)]);
        part(&base.replacements);
        part(base.samplers);
        for module in &base.modules {
            part(module);
        }
        part(&(base.env.len() as u64).to_le_bytes());
        for (key, value) in &base.env {
            part(key);
            part(value);
        }
        assert_eq!(base.identity(), *hash.finalize().as_bytes());
    }

    #[test]
    fn a_host_float_mode_changes_the_translation_identity() {
        assert_ne!(translation_settings_for(0), translation_settings_for(1));
        assert_ne!(translation_settings_for(1), translation_settings_for(0b111));
        assert_eq!(translation_settings_for(0b101), translation_settings_for(0b101));
    }

    #[test]
    fn every_part_changes_the_identity() {
        type Flip = fn(&mut Parts);
        let flips: [(&str, Flip); 16] = [
            ("dir", |p| p.dir.push(b'2')),
            ("exe", |p| p.exe[31] ^= 1),
            ("translation settings", |p| p.translation[0] ^= 1),
            ("depth of field left out", |p| p.postfx.dof = true),
            ("vignette left out", |p| p.postfx.vignette = true),
            ("dark edges left out", |p| p.postfx.gradient = true),
            ("heat haze left out", |p| p.postfx.heat_haze = true),
            ("diagnostics", |p| p.diagnostics = true),
            ("replacements", |p| p.replacements[5] ^= 1),
            ("samplers refused", |p| p.samplers = b"this run's places"),
            ("samplers unordered", |p| p.samplers = b"unordered"),
            ("d3d12", |p| p.modules[0].push(b'!')),
            ("d3d12core", |p| p.modules[1] = b"D3D12Core.dll: C:/w/D3D12Core.dll".to_vec()),
            ("env value", |p| p.env[0].1 = b"2".to_vec()),
            ("env added", |p| p.env.push((b"VKD3D_CONFIG".to_vec(), b"fault".to_vec()))),
            ("env split", |p| p.env[0] = (b"BOGDY_X1".to_vec(), Vec::new())),
        ];
        let base = parts().identity();
        assert_eq!(base, parts().identity(), "deterministic");
        let mut seen = std::collections::HashSet::from([base]);
        for (name, flip) in flips {
            let mut p = parts();
            flip(&mut p);
            assert!(seen.insert(p.identity()), "{name} did not change the identity");
        }
    }

    #[test]
    fn the_environment_leaves_out_runtime_knobs() {
        let vars = [
            "BOGDY_UPLOAD_ARENA_SHARED", "BOGDY_UPLOAD_ARENA_AHEAD", "BOGDY_HEAP_GROW_ONE", "BOGDY_UPLOAD_HEAP_RETAIN",
            "BOGDY_ASYNC_RESIDENT", "BOGDY_MIPS_READ_POOL", "BOGDY_TEXTURE_ALLOC_INFO_CACHE", "BOGDY_TEXHEAP_FAST_SEARCH",
            "BOGDY_CARD_HEAP_MB", "BOGDY_TEX_BLOCK_MB", "BOGDY_COMPACT_TIMING", "BOGDY_COMPACT_TEXTURES",
            "BOGDY_PRELOAD", "BOGDY_PRELOAD_FLUSH_S", "BOGDY_KEEP_GRAPHICS_PIPELINES", "BOGDY_KEEP_DRAWN_PIPELINES",
            "BOGDY_KEEP_WORLD_LOAD", "BOGDY_QUAD_PREWARM", "BOGDY_QUAD_VARIANT_WAIT", "BOGDY_PIPELINE_BLOBS_MEMORY_MB",
            "BOGDY_PIPELINE_WAIT_MS", "BOGDY_PIPELINE_HOLD_PRIORITY", "BOGDY_WORKER_STACK_MB", "BOGDY_LOG",
            "BOGDY_LOG_FILE", "BOGDY_CARD_TIMES", "BOGDY_WARM_MANIFEST", "BOGDY_HIDE_PIPELINE_BANNER",
            "BOGDY_GAME_LANGUAGE", "BOGDY_WEATHER_FIX", "BOGDY_VSYNC", "BOGDY_NO_TEARING", "bogdy_log", "PATH", "BOGDYX",
            "BOGDY_SHADER_REPLACE", "VKD3D_CONFIG", "BOGDY_PRELOADX", "Bogdy_Pipeline_Blobs",
        ];
        let env = blob_env(vars.iter().rev().map(|k| (OsString::from(k), OsString::from("v"))));
        let names: Vec<&[u8]> = env.iter().map(|(k, _)| k.as_slice()).collect();
        assert_eq!(names, [&b"BOGDY_PRELOADX"[..], b"BOGDY_SHADER_REPLACE", b"Bogdy_Pipeline_Blobs", b"VKD3D_CONFIG"]);
    }

    #[test]
    fn runtime_changes_reuse_entries_but_description_inputs_do_not() {
        let base = parts();
        let bytes = encode(&base.identity(), vec![(name(1), name(2))]);
        let with = |key: &str| {
            let mut changed = base.clone();
            changed.env.extend(blob_env([(OsString::from(key), OsString::from("1"))].into_iter()));
            decode(&bytes, &changed.identity())
        };
        for key in [
            "BOGDY_NO_TEARING", "BOGDY_PERF_OVERLAY", "BOGDY_PANEL_SCALE", "BOGDY_OVERLAY_THEME", "BOGDY_DLSS_PRESET",
            "BOGDY_XESS_FG", "Bogdy_Input_Script", "BOGDY_PROMPTS", "BOGDY_MNK", "BOGDY_MNK_BINDINGS", "BOGDY_DS_TRIGGERS",
            "BOGDY_DS_TRIGGER_STRENGTH", "BOGDY_DS_TRIGGER_RUMBLE", "BOGDY_DS_HAPTICS", "BOGDY_DS_LIGHTBAR",
            "BOGDY_DS_TOUCHPAD", "BOGDY_DS_SDL", "BOGDY_OWNED", "BOGDY_DSTORAGE_CACHE_GB", "BOGDY_SUBRENDER_WORKERS",
            "BOGDY_ASYNC_COMPUTE", "BOGDY_ASYNC_OVERLAP", "BOGDY_TITLE_ASYNC", "BOGDY_HOST_RAM_FLOOR_MB", "BOGDY_RECORD_PRIORITY", "BOGDY_TEXTURE_AT_CACHE",
            "BOGDY_TITLE_PRIORITY_MAX", "BOGDY_AUDIO_LOGICAL_CAP", "BOGDY_AUDIO_TIMING",
            "BOGDY_MIXER_CADENCE", "BOGDY_PIPELINE_RECOVERY", "BOGDY_PIPELINE_FAMILY",
            "BOGDY_KEEP_COMPUTE", "BOGDY_PIPELINE_HOLD", "BOGDY_AMD_LOAD_ALL_COMPUTE", "BOGDY_THREAD_CAP",
            "BOGDY_PIPELINE_WORKERS", "BOGDY_IN_WORLD_PIPELINE_WORKERS", "BOGDY_PRELOAD_THREADS", "BOGDY_PRELOAD_CPU",
            "BOGDY_CONTROLS", "BOGDY_NV_COMPILER_PRIO", "BOGDY_LAZY_PIPELINES", "BOGDY_LAZY_DRAWN_REPLAY",
            "BOGDY_DATA_DIR", "BOGDY_TILES_AFTER_COPIES", "BOGDY_COMPILER_GUARD", "BOGDY_AMD_FAST_FP",
            "BOGDY_SHADOW_SLABS", "BOGDY_COPY_SLAB", "BOGDY_DEFER_LISTS", "BOGDY_COPY_SLAB_REUSE", "BOGDY_RETIRE_HOLD",
            "BOGDY_SWAPCHAIN_RETRY_MAX", "BOGDY_CARD_WAIT_RESUME_S", "BOGDY_IDLE_BACKOFF", "BOGDY_ASYNC_SAVES", "BOGDY_DLSS_BIAS_MASK", "BOGDY_ALIAS_SHARE", "BOGDY_ALIAS_OWN", "BOGDY_ALIAS_WHOLE", "BOGDY_ALIAS_SHARE_MIN", "BOGDY_IDLE_SCRATCH_FREE", "BOGDY_AMD_UPLOAD_HEAP", "BOGDY_EMPTY_LIST_FAST", "BOGDY_HEAP_PASS_HELPERS", "BOGDY_HEAP_PASS_MIN", "BOGDY_HIRES_SLEEP", "BOGDY_CONST_BARRIER_MERGE", "BOGDY_FSR_CHECK_LINE", "BOGDY_FG_PAUSE_SPEED", "BOGDY_FSR_FG_PROXY_HUDLESS", "BOGDY_EMPTY_HEAP_RELEASE_S", "BOGDY_AMD_KEPT_GHOSTS", "BOGDY_CARD_HEAP_AHEAD", "BOGDY_PIPELINE_PACK",
            "BOGDY_THIN_THREADS", "BOGDY_THIN_EARLY_PRIORITY", "BOGDY_THIN_LARGEST_FIRST", "BOGDY_THIN_TRACE_MS",
            "BOGDY_THIN_BOOST", "BOGDY_THIN_REWRITE_BOOST", "BOGDY_THIN_SLOW_MS", "BOGDY_DSTORAGE_YIELD_MS",
            "BOGDY_THIN_SUBMIT_BOOST", "BOGDY_PREMAKE_HEAPS", "BOGDY_FG_PREWARM",
            "BOGDY_THIN_STEAL_SMALLEST", "BOGDY_MIP0_ONCE", "BOGDY_DSTORAGE_DIRECT_MIP", "BOGDY_LAYOUT_CACHE",
            "BOGDY_SKIP_EMPTY_DRAWS",
            "BOGDY_PROFILE", "BOGDY_PROFILE_US", "BOGDY_PROFILE_THREADS",
            "BOGDY_FRAME_CSV", "BOGDY_FRAME_BREAKDOWN",
            "BOGDY_DRIVER_CACHE_TRIM", "BOGDY_KEEP_MIN_FREE_MB", "BOGDY_INFLATE_CACHE_MB", "BOGDY_INFLATE_STATS", "BOGDY_ARENA_KEEP",
            "BOGDY_CAPTURE", "BOGDY_CAPTURE_FULLRES", "BOGDY_CAPTURE_WORLD", "BOGDY_CAPTURE_WORLD_EVERY",
            "BOGDY_CAPTURE_FRAMES",
            "BOGDY_REPLAY_CAPTURE", "BOGDY_REPLAY_AFTER", "BOGDY_REPLAY_LIVE", "BOGDY_REPLAY_UNPACED",
            "BOGDY_TABLE_REPLAY_CAPTURE", "BOGDY_TABLE_REPLAY_AFTER",
            "BOGDY_RR_FRESH_FRAMES", "BOGDY_PSO_BIND_TRACE_US", "BOGDY_PSO_PREBIND", "BOGDY_REFUSAL_PARK",
            "BOGDY_AMD_WORKER_CAP", "BOGDY_AMD_FSR_MASKS", "BOGDY_VIEW_STRIPES", "BOGDY_FSR_FG_PROXY",
            "BOGDY_FSR_HUDLESS", "BOGDY_FSR_FG_PACING_TUNING", "BOGDY_ANTILAG_WITH_FG",
            "BOGDY_FG_EVEN_START", "BOGDY_FG_PACE_MADE", "BOGDY_FG_TAKE_DUE",
            "BOGDY_FG_SHOWN_METER", "BOGDY_CARD_WAIT", "BOGDY_CARD_WAIT_BOUND_S",
            "BOGDY_DSTORAGE_WORKERS", "BOGDY_DSTORAGE_PRIORITY", "BOGDY_VRAM_GUARD",
            "BOGDY_VRAM_TARGET_PCT", "BOGDY_AMD_VRAM_PCT", "BOGDY_WRITERS", "BOGDY_CORES",
            "BOGDY_CORE_THREADS", "BOGDY_PRIORITY_BOOST", "BOGDY_COPY_ON_GRAPHICS",
            "BOGDY_WHOLE_GEOMETRY", "BOGDY_GPU_UPLOAD", "BOGDY_COLD_SKIP", "BOGDY_MEM_LOG",
            "BOGDY_AUDIO_ASYNC", "BOGDY_AUDIO_BUFFER_MS", "BOGDY_AUDIO_PRIORITY",
            "BOGDY_HAPTICS_GAIN_DB", "BOGDY_HAPTICS_LOG", "BOGDY_DUALSENSE",
            "BOGDY_HIDE_PAD_CURSOR", "BOGDY_PAD_EFFECTS_LOG", "BOGDY_PAD_SECONDS",
            "BOGDY_D3D12_DRED", "BOGDY_D3D12_DEBUG", "BOGDY_D3D12_GBV",
            "BOGDY_AMD_LEAVE_OUT", "BOGDY_ZERO_UNSET_VIEWS", "BOGDY_CUT_INPUT_VIEWS",
            "BOGDY_CRASH_MINIDUMP",
            "BOGDY_LOADER_STRICT",
            "BOGDY_RT_HOLD_FRAMES",
            "BOGDY_FSR_FG_HOLD_FRAMES",
            "BOGDY_GUARD_RT_DISPATCH",
            "BOGDY_INDIRECT_SPLIT_V30",
            "BOGDY_RT_SCRATCH_BARRIERS",
            "BOGDY_AMD_LEAVE_OUT_FROGSWATER",
            "BOGDY_UPSCALER_PAUSE_RESET",
            "BOGDY_MESH_WARM",
            "BOGDY_PIPELINE_UNSEEN",
            "BOGDY_INPUT_RECORD",
            "BOGDY_INPUT_SCRIPT_OUT",
            // V3.0 (T2): CPU switches; the aggressive profile must not cost the warm pipelines.
            "BOGDY_CPU_PROFILE", "BOGDY_FG_WAITABLE_DRAIN", "BOGDY_FG_WORKER", "BOGDY_BARRIER_LIST_FAST",
            "BOGDY_ALLOC_COUNT", "BOGDY_ALLOC_END_STATS", "BOGDY_MIMALLOC_STATS", "BOGDY_SUBMIT_AHEAD",
            "BOGDY_SUBMIT_AHEAD_SPLIT", "BOGDY_SUBMIT_EARLY",
            "BOGDY_LIST_FENCE_GIVE_UP",
            // 3.1 Deluxe: a safe start sets it (safestart.rs), and must find the prepared list.
            "BOGDY_FRAME_GENERATION",
            "BOGDY_DRED_GATE",
            "BOGDY_CARD_COPY_BARRIERS",
            "BOGDY_UPSCALER_VRAM_REFUSE",
            "BOGDY_DEFER_UPSCALER_RESET",
            "BOGDY_RT_SCOPED_BARRIERS",
            "BOGDY_RT_UNSUBMITTED_GUARD",
            "BOGDY_PAGER_READ_HOLD",
            "BOGDY_SLOT_TWO_PHASE",
        ] {
            let entries = with(key).unwrap_or_else(|| panic!("{key} invalidated the manifest"));
            assert_eq!(entries.get(&name(1)), Some(&name(2)));
        }
        for key in [
            "BOGDY_INPUT_SCRIPT_2", "BOGDY_DS_UNKNOWN", "BOGDY_MIP_BIAS", "BOGDY_SHADER_REPLACE", "BOGDY_DLSS_INT8",
            "BOGDY_MODS_DIR", "BOGDY_NO_MODS",
            "BOGDY_CAPTURE_UNKNOWN", "BOGDY_CAPTURE_WORLD_UNKNOWN", "BOGDY_CAPTUREX",
            "BOGDY_REPLAY_UNKNOWN", "BOGDY_TABLE_REPLAY_UNKNOWN",
            "BOGDY_MIXER_CADENCE_UNKNOWN", "BOGDY_PIPELINE_RECOVERY_UNKNOWN",
            "BOGDY_MFG_UNLOCKER", "BOGDY_RT", "BOGDY_AMD_GLASS_PREPASS", "VKD3D_CONFIG",
            // V2.8: the guarded RT replacements are other pipelines (a new PREPARE when asked for).
            "BOGDY_RT_HIT_GUARD",
            // V3.1: PR #403's LOD crossfade programs are added pipelines (a new PREPARE when asked for).
            "BOGDY_LOD_DEPTH_REJECT",
            // V3.1 Deluxe: the same programs without any rejection.
            "BOGDY_RDNA3_LOD_WHOLE",
        ] {
            assert!(with(key).is_none(), "{key} must stay in the identity");
        }
    }

    #[test]
    fn retired_nvidia_switches_never_change_the_identity_of_a_prepared_cache() {
        // V2.8: the NVIDIA-only switches are gone from the engine; a stale one
        // left in a player's environment still invalidates nothing.
        const RETIRED: [&str; 10] = [
            "BOGDY_NV_ALIAS_SHARE_BY_NEED",
            "BOGDY_NV_HOLD_FREED_VIEWS",
            "BOGDY_NV_DLSSG_RELEASE_WHEN_OFF",
            "BOGDY_NV_RESIDENCY_PRIORITY",
            "BOGDY_NV_PRELOAD_L3",
            "BOGDY_NV_DRED",
            "BOGDY_NV_WATCH",
            "BOGDY_NV_REMOVAL_DUMP",
            "BOGDY_NV_PSO_LEAN",
            "BOGDY_NV_PSO_LEAN_MAX",
        ];
        let base = parts();
        let bytes = encode(&base.identity(), vec![(name(1), name(2))]);
        for key in RETIRED {
            assert!(!affects_blobs(OsStr::new(key)), "{key}");
            let mut changed = base.clone();
            changed.env.extend(blob_env([(OsString::from(key), OsString::from("1"))].into_iter()));
            assert!(decode(&bytes, &changed.identity()).is_some(), "{key} invalidated the manifest");
        }
    }

    #[test]
    fn runtime_knobs_never_name_a_description_input() {
        let inputs = bogdy_shader::SWITCHES.iter().copied().chain(["BOGDY_SHADER_REPLACE", "BOGDY_PIPELINE_BLOBS"]);
        for input in inputs {
            assert!(affects_blobs(OsStr::new(input)), "{input} is left out of the identity");
            assert!(!RUNTIME_ONLY.contains(&input), "{input} is listed as runtime-only");
        }
        for knob in RUNTIME_ONLY {
            assert!(!affects_blobs(OsStr::new(knob)), "{knob}");
        }
    }

    fn name(n: u8) -> [u8; 16] {
        [n; 16]
    }

    fn fixture(label: &str) -> io::Result<PathBuf> {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("bogdy-manifest-{label}-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir)?;
        Ok(dir)
    }

    #[test]
    fn shared_blob_directory_keeps_both_identities_across_a_b_a() -> io::Result<()> {
        let dir = fixture("shared")?;
        let identity = |mods: &str| {
            let mut p = parts();
            p.env = blob_env([(OsString::from("BOGDY_MODS_DIR"), OsString::from(mods))].into_iter());
            p.identity()
        };
        let a = identity("mods/a");
        let b = identity("mods/b");
        assert_ne!(a, b);
        for (id, blob) in [(a, name(2)), (b, name(3))] {
            let (loaded, _) = load_from(&dir, id, Mode::On);
            assert!(state(&loaded).entries.is_empty());
            assert!(flush_loaded(&loaded).is_none());
            *state(&loaded) = State { entries: Entries::from([(name(1), blob)]), dirty: true };
            assert_eq!(flush_loaded(&loaded).unwrap()?, 1);
        }
        for (id, blob) in [(a, name(2)), (b, name(3))] {
            let (loaded, _) = load_from(&dir, id, Mode::On);
            let listed = state(&loaded).entries.get(&name(1)).copied();
            assert_eq!(listed, Some(blob));
            assert_eq!(warm_decision(loaded.mode, true, listed.is_some(), false), Warm::Normal);
            assert_eq!(warm_decision(loaded.mode, true, listed.is_some(), true), Warm::Skip);
            assert!(flush_loaded(&loaded).is_none());
        }
        assert_eq!(std::fs::read_dir(&dir)?.count(), 2);
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn v1_is_never_imported_or_overwritten_even_when_publication_retries() -> io::Result<()> {
        let dir = fixture("rollback")?;
        let identity = parts().identity();
        let hex = blake3::Hash::from_bytes(identity).to_hex();
        let v1_paths = [dir.join("warm-manifest-v1.bin"), dir.join(format!("warm-manifest-v1-{hex}.bin"))];
        let mut v1 = b"VICMAN01".to_vec();
        v1.extend_from_slice(&identity);
        v1.extend_from_slice(&name(1));
        v1.extend_from_slice(&name(2));
        for path in &v1_paths {
            std::fs::write(path, &v1)?;
        }

        let (loaded, found) = load_from(&dir, identity, Mode::Verify);
        assert_eq!(found, "none");
        assert_eq!(loaded.path, dir.join(format!("warm-manifest-v2-{hex}.bin")));
        assert!(state(&loaded).entries.is_empty());
        assert!(flush_loaded(&loaded).is_none());
        *state(&loaded) = State { entries: Entries::from([(name(1), name(3))]), dirty: true };
        // Block the final rename after the temporary file was written.
        std::fs::create_dir(&loaded.path)?;
        assert!(flush_loaded(&loaded).unwrap().is_err());
        assert!(state(&loaded).dirty);
        assert_eq!(std::fs::read_dir(&dir)?.count(), 3);
        std::fs::remove_dir(&loaded.path)?;
        assert_eq!(flush_loaded(&loaded).unwrap()?, 1);
        let bytes = encode(&identity, vec![(name(1), name(3))]);
        for _ in 0..2 {
            let (again, found) = load_from(&dir, identity, Mode::On);
            assert_eq!(found, "current");
            assert_eq!(state(&again).entries.get(&name(1)), Some(&name(3)));
            assert!(flush_loaded(&again).is_none());
            assert_eq!(std::fs::read(&loaded.path)?, bytes);
        }
        for path in v1_paths {
            assert_eq!(std::fs::read(path)?, v1);
        }
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn damaged_manifest_rebuilds_from_new_descriptions_only() -> io::Result<()> {
        let dir = fixture("recovery")?;
        let id = parts().identity();
        let path = manifest_path(&dir, &id);
        std::fs::create_dir(&path)?;
        let (unreadable, _) = load_from(&dir, id, Mode::On);
        assert!(state(&unreadable).entries.is_empty());
        assert!(flush_loaded(&unreadable).is_none());
        std::fs::remove_dir(&path)?;
        let mut damaged = encode(&id, vec![(name(1), name(2)), (name(5), name(6))]);
        let mut truncated = damaged.clone();
        truncated.drain(HEADER + RECORD..HEADER + 2 * RECORD);
        damaged[HEADER + RECORD + 16] ^= 1;
        for bytes in [damaged, truncated, vec![0; HEADER - 1], encode(&[8; IDENTITY], vec![(name(1), name(3))])] {
            std::fs::write(&path, bytes)?;
            let (loaded, found) = load_from(&dir, id, Mode::On);
            assert_eq!(found, "invalid manifest");
            assert!(state(&loaded).entries.is_empty());
            let listed = state(&loaded).entries.contains_key(&name(1));
            assert_eq!(warm_decision(loaded.mode, true, listed, true), Warm::Normal);
            assert!(flush_loaded(&loaded).is_none());
            *state(&loaded) = State { entries: Entries::from([(name(1), name(4))]), dirty: true };
            assert_eq!(flush_loaded(&loaded).unwrap()?, 1);
            let (recovered, _) = load_from(&dir, id, Mode::On);
            assert_eq!(state(&recovered).entries, Entries::from([(name(1), name(4))]));
            assert!(flush_loaded(&recovered).is_none());
        }
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn publication_bounds_only_recognized_manifests() -> io::Result<()> {
        use std::time::{Duration, UNIX_EPOCH};
        let dir = fixture("retention")?;
        let old = |i: usize| manifest_path(&dir, &[i as u8; IDENTITY]);
        for i in 1..=KEEP_MANIFESTS + 1 {
            std::fs::write(old(i), encode(&[i as u8; IDENTITY], vec![]))?;
            let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64 * 60);
            File::options().write(true).open(old(i))?.set_modified(time)?;
        }
        let hex = blake3::Hash::from_bytes([92; IDENTITY]).to_hex();
        let untouched = [
            dir.join("warm-manifest-v1.bin"),
            dir.join(format!("warm-manifest-v1-{hex}.bin")),
            old(90),
            old(91).with_extension("123.tmp"),
        ];
        for path in &untouched {
            std::fs::write(path, encode(&[92; IDENTITY], vec![]))?;
            File::options().write(true).open(path)?.set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))?;
        }
        std::fs::create_dir(old(93))?;
        // The oldest file is still in use, without any new entries to save.
        let (warm, found) = load_from(&dir, [1; IDENTITY], Mode::On);
        assert_eq!(found, "current");
        assert!(flush_loaded(&warm).is_none());
        let (loaded, _) = load_from(&dir, [99; IDENTITY], Mode::On);
        state(&loaded).dirty = true;
        assert_eq!(flush_loaded(&loaded).unwrap()?, 0);
        assert!(loaded.path.is_file());
        for i in 1..=KEEP_MANIFESTS + 1 {
            assert_eq!(old(i).is_file(), i == 1 || i > 3, "file {i}");
        }
        assert!(old(93).is_dir());
        assert!(untouched.iter().all(|path| path.is_file()));
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn manifest_only_checkpoint_retries_after_a_write_error() -> io::Result<()> {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("bogdy-checkpoint-{}-{nonce}", std::process::id()));
        let entries = Entries::from([(name(1), name(2))]);
        let (loaded, _) = load_from(&dir, [7; IDENTITY], Mode::On);
        *state(&loaded) = State { entries: entries.clone(), dirty: true };
        // A file in the directory's place forces a real failed write.
        std::fs::write(&dir, b"occupied")?;
        assert!(flush_loaded(&loaded).unwrap().is_err());
        assert!(state(&loaded).dirty);
        std::fs::remove_file(&dir)?;
        assert_eq!(flush_loaded(&loaded).unwrap()?, 1);
        assert_eq!(decode(&std::fs::read(&loaded.path)?, &loaded.identity), Some(entries));
        assert!(!state(&loaded).dirty);
        assert!(flush_loaded(&loaded).is_none());
        std::fs::remove_file(&loaded.path)?;
        std::fs::remove_dir(dir)
    }

    #[test]
    fn v2_round_trips_deterministically_and_replaces_the_whole_file() -> io::Result<()> {
        let identity = [7u8; IDENTITY];
        let entries = vec![(name(1), name(2)), (name(3), name(4)), (name(5), name(6))];
        let bytes = encode(&identity, entries.clone());
        assert_eq!(bytes.len(), HEADER + 3 * RECORD + blake3::OUT_LEN);
        let (body, digest) = bytes.split_at(HEADER + 3 * RECORD);
        assert_eq!(&body[..MAGIC.len()], b"VICMAN02");
        assert_eq!(digest, blake3::hash(body).as_bytes());
        let expected: Entries = entries.iter().copied().collect();
        assert_eq!(decode(&bytes, &identity), Some(expected));
        assert_eq!(bytes, encode(&identity, entries.iter().rev().copied().collect()));
        assert_eq!(decode(&bytes, &[8u8; IDENTITY]), None);
        let empty = encode(&identity, vec![]);
        assert_eq!(decode(&empty, &identity), Some(Entries::new()));

        let dir = fixture("replace")?;
        let path = manifest_path(&dir, &identity);
        write_whole(&path, &bytes)?;
        write_whole(&path, &empty)?;
        assert_eq!(std::fs::read(&path)?, empty);
        assert_eq!(std::fs::read_dir(&dir)?.count(), 1, "no temporary file left");
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn any_damaged_byte_truncation_or_suffix_rejects_the_whole_snapshot() {
        let id = parts().identity();
        let mut bytes = encode(&id, vec![(name(1), name(2)), (name(3), name(4))]);
        for i in 0..bytes.len() {
            assert!(decode(&bytes[..i], &id).is_none(), "truncated to {i} bytes");
            bytes[i] ^= 1;
            assert!(decode(&bytes, &id).is_none(), "flipped byte {i}");
            bytes[i] ^= 1;
        }
        for n in 1..=RECORD {
            bytes.push(9);
            assert!(decode(&bytes, &id).is_none(), "{n} extra bytes");
        }
    }

    #[test]
    fn even_a_matching_digest_requires_a_v2_header_and_whole_sorted_unique_records() {
        let id = parts().identity();
        let check_invalid = |mut body: Vec<u8>| {
            let digest = blake3::hash(&body);
            body.extend_from_slice(digest.as_bytes());
            assert!(decode(&body, &id).is_none());
        };
        let mut body = encode(&id, vec![(name(1), name(2)), (name(3), name(4))]);
        body.truncate(HEADER + 2 * RECORD);
        let mut v1 = body.clone();
        v1[..MAGIC.len()].copy_from_slice(b"VICMAN01");
        check_invalid(v1);
        let mut torn = body.clone();
        torn.pop();
        check_invalid(torn);
        body[HEADER..HEADER + 16].copy_from_slice(&name(3));
        check_invalid(body.clone());
        body[HEADER..HEADER + 16].copy_from_slice(&name(5));
        check_invalid(body);
    }

    #[test]
    fn only_32_hex_digit_keys_and_names_are_kept() {
        let key = "0123456789abcdef0123456789abcdef";
        let name = "fedcba9876543210fedcba9876543210";
        assert_eq!(hex16(key).map(|b| to_hex(&b)).as_deref(), Some(key));
        let mut entries = Entries::new();
        assert!(note_into(&mut entries, key, name));
        assert!(!note_into(&mut entries, key, name), "the same entry is no change");
        for bad in [
            "",
            "abc",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789ABCDEF0123456789abcdef",
            "0123456789abcdef0123456789abcdeg",
        ] {
            assert_eq!(hex16(bad), None, "{bad:?}");
            assert!(!note_into(&mut entries, bad, name));
            assert!(!note_into(&mut entries, key, bad));
        }
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn a_name_of_this_runs_own_is_never_kept_and_drops_the_entry() {
        let key = "0123456789abcdef0123456789abcdef";
        let name = "fedcba9876543210fedcba9876543210";
        let later = "00112233445566778899aabbccddeeff";
        let mut entries = Entries::new();
        assert!(!described_into(&mut entries, key, Some(name), true));
        assert!(described_into(&mut entries, key, Some(name), false));
        assert!(!described_into(&mut entries, key, None, false));
        assert!(described_into(&mut entries, key, Some(later), true));
        assert!(entries.is_empty());
    }

    #[test]
    fn the_decision_passes_over_only_a_listed_blob_only_pipeline_on_disk() {
        for mode in [Mode::Off, Mode::On, Mode::Verify] {
            for warming in [false, true] {
                for listed in [false, true] {
                    for on_disk in [false, true] {
                        let expected = match (mode, warming && listed && on_disk) {
                            (Mode::On, true) => Warm::Skip,
                            (Mode::Verify, true) => Warm::Verify,
                            _ => Warm::Normal,
                        };
                        assert_eq!(warm_decision(mode, warming, listed, on_disk), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn the_switch_reads_off_verify_and_on() {
        let mode = |value: Option<&str>| parse_mode(value.map(OsStr::new));
        for off in ["0", "off", "OFF", " false ", "no", "No", "0\r"] {
            assert_eq!(mode(Some(off)), Mode::Off, "{off:?}");
        }
        assert_eq!(mode(Some("verify")), Mode::Verify);
        assert_eq!(mode(Some(" Verify")), Mode::Verify);
        for on in [None, Some("1"), Some(""), Some(" "), Some("on"), Some("TRUE"), Some("yes")] {
            assert_eq!(mode(on), Mode::On, "{on:?}");
        }
        for bogus in ["2", "disabled", "verify-all", "\"0\""] {
            assert_eq!(mode(Some(bogus)), Mode::On, "{bogus:?}");
        }
    }
}
