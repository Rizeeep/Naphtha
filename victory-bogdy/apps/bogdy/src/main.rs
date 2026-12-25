//! `bogdy`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod agility;
// VIctory Bogdy: the handshake with Bogdy Menu (F2).
mod menu_exports;
mod menu_theme;
mod census;
mod copyback;
mod dibujo_exports;
mod first_person_fov;
mod hair;
mod heap_events;
mod hooks;
mod inspect;
mod mips;
mod mods;
mod phase_queue;
mod pieces;
mod run;
mod shader;
mod subrender;
mod subrender_order;
mod translate;
mod weather;

// `release-logs` removes every debug and trace call: a diagnostics or Tracy
// build exists to show them.
#[cfg(all(feature = "release-logs", any(feature = "diagnostics", feature = "tracy")))]
compile_error!("the `release-logs` feature cannot be combined with `diagnostics` or `tracy`");

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

/// The process's allocator: mimalloc v3 (3.3.2), whose per-thread heaps
/// keep the translation workers and the recording threads from queueing on
/// the system heap's locks. Only Rust's global allocator goes through
/// mimalloc; the title's CRT `malloc`, `XMemVirtualAlloc`, D3D12 and the
/// driver keep the system's heaps and `VirtualAlloc`.
/// V3.0 (T2): wrapped in `bogdy_gpu::allocrate::Tally`, which counts
/// allocations only with `BOGDY_ALLOC_COUNT=1` (one relaxed load otherwise).
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: bogdy_gpu::allocrate::Tally<mimalloc::MiMalloc> = bogdy_gpu::allocrate::Tally(mimalloc::MiMalloc);

#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: bogdy_gpu::Counting<mimalloc::MiMalloc> = bogdy_gpu::Counting(mimalloc::MiMalloc);

/// mimalloc commit tuning (ported code: see NOTICE.md): purge freed pages
/// after 200 ms instead of v3's 1000 ms and commit page memory on demand,
/// for a lower commit charge on low-spec machines. Enum ids of `mi_option_e` in the mimalloc v3 the
/// `mimalloc` 0.1.52 / `libmimalloc-sys` 0.1.49 crates build (their default;
/// no `v2` feature here), checked against `c_src/mimalloc/v3/include/mimalloc.h`:
/// `mi_option_purge_delay` = 15, `mi_option_page_commit_on_demand` = 40.
/// Recheck both when bumping `libmimalloc-sys` (v2 has no
/// `page_commit_on_demand`; its option list ends at 38).
#[cfg(windows)]
const MI_OPTION_PURGE_DELAY: i32 = 15;
#[cfg(windows)]
const MI_OPTION_PAGE_COMMIT_ON_DEMAND: i32 = 40;

#[cfg(windows)]
unsafe extern "C" {
    // Exported by the mimalloc library the `mimalloc` crate links (without
    // its `extended` feature the binding is not re-exported).
    fn mi_option_set_default(option: i32, value: std::ffi::c_long);
    // V3.0 (T2): the allocator's figures at the end of the run (public mimalloc API).
    fn mi_process_info(
        elapsed_msecs: *mut usize,
        user_msecs: *mut usize,
        system_msecs: *mut usize,
        current_rss: *mut usize,
        peak_rss: *mut usize,
        current_commit: *mut usize,
        peak_commit: *mut usize,
        page_faults: *mut usize,
    );
    fn mi_stats_print_out(
        out: Option<unsafe extern "C" fn(*const std::ffi::c_char, *mut std::ffi::c_void)>,
        arg: *mut std::ffi::c_void,
    );
}

/// V3.0 (T2): mimalloc's figures for the end of the run
/// (`bogdy_gpu::allocrate::set_end_stats`); with `BOGDY_MIMALLOC_STATS=1` its
/// full statistics follow.
#[cfg(windows)]
fn allocator_end_stats() -> String {
    let mut v = [0usize; 8];
    {
        let [a, b, c, d, e, f, g, h] = &mut v;
        // SAFETY: eight writable `size_t`s, as the function's signature asks.
        unsafe { mi_process_info(a, b, c, d, e, f, g, h) };
    }
    let mb = |b: usize| b as f64 / (1 << 20) as f64;
    let mut text = format!(
        "mimalloc: {:.0} s, user {:.1} s, system {:.1} s, rss {:.0} MB (peak {:.0}), commit {:.0} MB (peak {:.0}), \
         page faults {}",
        v[0] as f64 / 1e3,
        v[1] as f64 / 1e3,
        v[2] as f64 / 1e3,
        mb(v[3]),
        mb(v[4]),
        mb(v[5]),
        mb(v[6]),
        v[7]
    );
    let full_stats = bogdy_core::switches::var("BOGDY_MIMALLOC_STATS")
        .is_some_and(|s| matches!(s.trim(), "1" | "on" | "true" | "yes"));
    if full_stats {
        unsafe extern "C" fn gather(msg: *const std::ffi::c_char, arg: *mut std::ffi::c_void) {
            if msg.is_null() || arg.is_null() {
                return;
            }
            // SAFETY: mimalloc hands a NUL-terminated message, and our `String` back as `arg`.
            unsafe {
                let out = &mut *arg.cast::<String>();
                out.push_str(&std::ffi::CStr::from_ptr(msg).to_string_lossy());
            }
        }
        let mut full = String::new();
        // SAFETY: the callback only appends to `full`, which outlives the call.
        unsafe { mi_stats_print_out(Some(gather), std::ptr::from_mut(&mut full).cast()) };
        text.push_str("; statistics (BOGDY_MIMALLOC_STATS=1):\n");
        text.push_str(&full);
    }
    text
}

/// Sets mimalloc's defaults (the tuning above). Defaults
/// only: a `MIMALLOC_PURGE_DELAY` / `MIMALLOC_PAGE_COMMIT_ON_DEMAND`
/// environment variable marks its option initialised and still wins.
#[cfg(windows)]
fn tune_allocator() {
    // SAFETY: writes mimalloc's option table for valid v3 option ids only.
    unsafe {
        mi_option_set_default(MI_OPTION_PURGE_DELAY, 200);
        mi_option_set_default(MI_OPTION_PAGE_COMMIT_ON_DEMAND, 1);
    }
}

/// The build's identity (`build.rs` `build_id`), kept in the executable as
/// `BOGDY-BUILD-ID:<id>;` for the release script to check and logged at start.
#[used]
static BUILD_ID: &str = concat!("BOGDY-BUILD-ID:", env!("BOGDY_BUILD_ID"), ";");

#[derive(Parser)]
#[command(
    name = "bogdy",
    version,
    about = "VIctory Bogdy — Run an Xbox Series title natively on Windows"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Replay a private descriptor table trace on the CPU with the title closed.
    #[cfg(feature = "replay")]
    ReplayTables {
        /// Complete .vkt captured with BOGDY_TABLE_REPLAY_CAPTURE.
        capture: PathBuf,
        /// New directory for the verification report and timing samples.
        #[arg(long)]
        out: PathBuf,
        /// Even number of four-slot control blocks, from 2 through 64.
        #[arg(long, default_value_t = 12)]
        iterations: u32,
        /// Number of worker threads across independent recorded lanes.
        #[arg(long, default_value_t = 1)]
        workers: usize,
    },
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the game directory
    /// (`BOGDY_GAME_DIR`).
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`BOGDY_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Worker threads (default: every logical core; with --pipelines
        /// 3/4 of them, 2 to 24, fewer on low commit headroom).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// VIctory Bogdy launcher contract (scripts/PREPARE_AMD.ps1): the same as
    /// `prepare-shaders --pipelines` for the title in `BOGDY_GAME_DIR`.
    Prepare,
    /// Pre-warm the gameplay disk shader cache (`BOGDY_CACHE_DIR/shaders`)
    /// using the exact same host device limits and cache key as `bogdy run`.
    PrepareShaders {
        paths: Vec<PathBuf>,
        /// Also warm host D3D12 pipelines for each translated shader (alias for full).
        #[arg(long, conflicts_with = "prepare_mode")]
        pipelines: bool,
        /// Choose offline preparation. Without either flag, only translate shaders.
        #[arg(long, value_enum)]
        prepare_mode: Option<translate::PrepareMode>,
        /// Worker threads. Pipeline checks default to 3/4 of logical CPUs,
        /// capped at 24 (8 on AMD). Low memory can reduce concurrency.
        #[arg(long)]
        jobs: Option<usize>,
        /// Release step: translate every shader afresh and write this build's
        /// digest table for this PC's settings to the file. Shipped in
        /// `shader-digests/` beside the executable, it lets an update keep the
        /// cached translations whose output did not change.
        #[arg(long)]
        digests: Option<PathBuf>,
    },
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run {
        exe: PathBuf,
        /// What unimplemented imports do when called.
        #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
        unimplemented: Unimplemented,
        /// Disable host pass-through (everything must be implemented by us).
        #[arg(long)]
        strict: bool,
        /// Actually start the title. Without it, stop after binding.
        #[arg(long)]
        execute: bool,
        /// The console model the title sees (device type, memory).
        #[arg(long, value_enum, default_value_t = Console::SeriesX)]
        console: Console,
        /// Target in MB for lowering texture and geometry category budgets,
        /// relative to the console's streaming pool. The native total pool
        /// stays available for required loads. The title drops levels to fit
        /// the category targets.
        #[arg(long, value_name = "MB")]
        stream_budget: Option<u64>,
        /// The budget of the card's memory the layer goes by, in MB, in
        /// place of the system's where it is lower: for a card other
        /// programs share, or to run as a smaller card.
        #[arg(long, value_name = "MB")]
        card_budget: Option<u64>,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Show the paths the environment gives (`BOGDY_GAME_DIR`,
    /// `BOGDY_CACHE_DIR`, `BOGDY_DATA_DIR`) and check them.
    Config,
    /// V3.0: write the settings schema (`docs/settings-v3.md`), generated from the
    /// settings table, to a file (or print it), for the launcher and the package.
    SettingsSchema {
        out: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

fn main() -> Result<()> {
    #[cfg(windows)]
    tune_allocator();
    // V3.0 (T2): mimalloc's figures in the log at the end of the run.
    #[cfg(windows)]
    bogdy_gpu::allocrate::set_end_stats(allocator_end_stats);
    bogdy_core::logging::init();
    // The baseline launcher inspects this marker before starting a v3 binary
    // on older CPUs. Leave custom builds targeting a lower baseline alone.
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "bmi1",
        target_feature = "bmi2",
        target_feature = "f16c",
        target_feature = "fma",
        target_feature = "lzcnt",
        target_feature = "movbe",
        target_feature = "popcnt",
        target_feature = "sse4.2",
        target_feature = "cmpxchg16b",
    ))]
    std::hint::black_box("BOGDY-CPU:x86-64-v3;");
    // Logs the whole marker so link-time optimisation cannot drop its text.
    tracing::info!(build = std::hint::black_box(BUILD_ID), "bogdy build");
    bogdy_tracy::thread_name("bogdy-main");
    bogdy_tracy::wait_for_profiler();
    let cli = Cli::parse();
    let result = command(cli.command);
    if let Err(error) = &result
        && let Some((code, message)) = named_failure(error)
    {
        // As the standard library prints a returned error, then the code the scripts name.
        eprintln!("Error: {message}");
        // V2.8: no AMD card: the player also sees the message, not only the log.
        if code == bogdy_gpu::device::caps::EXIT_NOT_AMD {
            bogdy_gpu::vendor::show_amd_only_dialog();
        }
        std::process::exit(code);
    }
    result
}

/// Exit code: the game's executable is not a build the hook tables know
/// (`pieces::unknown_build_text`). The card's codes are
/// `bogdy_gpu::device::caps::EXIT_*` (20-22, and 24 for a swap chain that stays
/// stuck while the game runs, V2.7); `scripts/PLAY_AMD.ps1` names each.
pub(crate) const EXIT_UNKNOWN_BUILD: i32 = 23;

/// A start failure with its own exit code. Every other error ends with 1, as before.
#[derive(Debug)]
pub(crate) struct ExitWith {
    pub(crate) code: i32,
    pub(crate) message: String,
}

impl std::fmt::Display for ExitWith {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExitWith {}

/// V2.7: the failures the start scripts tell apart, with their message and
/// exit code: an [`ExitWith`], or a host device that could not be made,
/// explained by asking every card again (`bogdy run` and `bogdy prepare`).
/// `None`: the error ends as before.
fn named_failure(error: &anyhow::Error) -> Option<(i32, String)> {
    if let Some(named) = error.downcast_ref::<ExitWith>() {
        return Some((named.code, format!("{error:#}")));
    }
    let original = error
        .chain()
        .map(ToString::to_string)
        .find(|text| bogdy_gpu::device::caps::is_device_startup_message(text))?;
    let explained = bogdy_gpu::device::caps::explain_device_failure(&original)?;
    Some((explained.code, explained.message))
}

fn command(command: Command) -> Result<()> {
    match command {
        #[cfg(feature = "replay")]
        Command::ReplayTables { capture, out, iterations, workers } => {
            bogdy_gpu::tablefill::replay::run(&capture, &out, iterations, workers)
                .map_err(anyhow::Error::msg)
        }
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
        } => {
            // `BOGDY_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = std::env::var("BOGDY_VIEW_LIMIT").ok().and_then(|v| v.parse().ok()) {
                bogdy_hle::translate_as_host(n);
            }
            if pipelines {
                bogdy_loader::report_unhandled_crashes();
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::Prepare => prepare(),
        Command::PrepareShaders {
            paths,
            pipelines,
            prepare_mode,
            jobs,
            digests,
        } => {
            use translate::PrepareMode;
            // Include the faulting module in the launcher's current-run diagnostics.
            bogdy_loader::report_unhandled_crashes();
            let mode = prepare_mode.unwrap_or(if pipelines { PrepareMode::Full } else { PrepareMode::Fast });
            translate::prepare_shaders(paths, mode, jobs, digests)
        }
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            console,
            stream_budget,
            card_budget,
            title_args,
        } => {
            // Mods load before the title is mapped and started, as upstream's do.
            if execute {
                mods::start_ultrawide(exe.parent());
                mods::load_mods();
            }
            run::run(&exe, unimplemented, strict, execute, console, stream_budget, card_budget, &title_args)
        }
        Command::Config => show_config(),
        Command::SettingsSchema { out } => {
            let text = bogdy_hle::settings::settings_schema_json();
            match out {
                Some(path) => std::fs::write(&path, text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
                None => {
                    print!("{text}");
                    Ok(())
                }
            }
        }
    }
}

fn show_config() -> Result<()> {
    let cfg = bogdy_core::Config::load()?;
    let game = match &cfg.game_dir {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = bogdy_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

/// Paths given on the command line, or the game directory (`BOGDY_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let game = bogdy_core::Config::load()?.game_dir;
    anyhow::ensure!(game.is_some(), "no paths given and BOGDY_GAME_DIR is not set");
    Ok(game.into_iter().collect())
}

/// VIctory Bogdy: `bogdy prepare` (scripts/PREPARE_AMD.ps1): every shader of
/// the title translated with a pipeline each (upstream's `prepare-shaders
/// --pipelines`), then every pipeline the list of earlier runs names
/// (`<cache>/pipelines/created-pipelines.bin`, as in V2.1).
fn prepare() -> Result<()> {
    // Full by default; BOGDY_PREPARE_MODE=balanced|fast picks the lighter modes.
    let mode = match std::env::var("BOGDY_PREPARE_MODE").ok().as_deref().map(str::trim) {
        Some(m) if m.eq_ignore_ascii_case("fast") => translate::PrepareMode::Fast,
        Some(m) if m.eq_ignore_ascii_case("balanced") => translate::PrepareMode::Balanced,
        _ => translate::PrepareMode::Full,
    };
    translate::prepare_shaders(Vec::new(), mode, None, None)?;
    let done = bogdy_hle::modules::d3d12x::prepare_offline(|made, of| println!("prepare      {made} / {of} made"))
        .map_err(anyhow::Error::msg)?;
    println!(
        "prepared     {} listed, {} pipelines queued in {:.0} s: {} compiled, {} from their blob, {} with their blob \
         on disk already; translations {} made, {} from the cache",
        done.listed,
        done.queued,
        done.seconds,
        done.compiled,
        done.loaded,
        done.passed_over,
        done.translated,
        done.translations_cached
    );
    if done.warmed_up > 0 {
        println!(
            "warm-up      {} pipelines created again from their blob in {:.0} s (BOGDY_PREPARE_WARMUP=0 skips it)",
            done.warmed_up, done.warmup_seconds
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_name_a_failure_with_its_own_exit_code_and_leave_the_others() {
        let unknown = anyhow::Error::new(ExitWith { code: EXIT_UNKNOWN_BUILD, message: "not a known build".into() });
        assert_eq!(named_failure(&unknown), Some((23, "not a known build".to_owned())));
        let other = anyhow::anyhow!("reading game_scarlett_master.exe").context("prepare");
        assert_eq!(named_failure(&other), None);
        // The card's codes and the build's do not overlap, and none is 1 (every other error).
        let codes = [
            bogdy_gpu::device::caps::EXIT_CARD_LACKS_FEATURE,
            bogdy_gpu::device::caps::EXIT_D3D12_FILES,
            bogdy_gpu::device::caps::EXIT_NO_HARDWARE_CARD,
            EXIT_UNKNOWN_BUILD,
        ];
        assert_eq!(codes, [20, 21, 22, 23]);
    }
}
