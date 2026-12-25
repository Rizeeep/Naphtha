//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. Planned:
//! `present` (swap chain).

mod submitzones;
mod submitahead;
mod submitearly;
mod gapwhy;
pub mod framewaits;
mod allocators;
mod emptywork;
mod askwhy;
mod asyncq;
mod texheap;
mod barriers;
mod byteviews;
mod cullfirst;
mod pix;
mod made;
mod hitchcpu;
// V2.7: the per-frame CSV and the frame line's window means (opt-in, off).
mod framecsv;
/// V2.8: the input script's `mark` (a segment of the frame CSV, `framecsv::mark`).
pub use framecsv::mark as frame_mark;
// V2.7: the hold of retired host objects (BOGDY_RETIRE_HOLD, AMD only) and the removal report's rings.
mod hangring;
#[cfg(test)]
mod dred_bench;
mod heaps;
mod refill;
mod sparse;
pub mod branding;
// VIctory Bogdy: the card pick (BOGDY_GPU_VENDOR) and the real vendor that gates AMD/NVIDIA paths.
mod adapter;
pub mod vendor;
mod cores;
pub use cores::{core_threads_main, core_threads_main_started, core_threads_title};

/// Whether a submission of the title is waiting now for its lists to be
/// translated by threads of ours (`BOGDY_DSTORAGE_YIELD_MS` reads it).
pub fn thin_submitting() -> bool {
    list::thin_submitting()
}
mod tdr;
// VIctory Bogdy V2.0: AMD Radeon Anti-Lag 2 (AMD path only).
pub mod antilag;
pub mod cardmem;
// V3.0 (T8): the new memory core (BOGDY_CORE_V3).
mod core3;
pub mod ladder;
mod hostmem;
// V2.7 AMD, opt-in `BOGDY_IDLE_SCRATCH_FREE`: idle list scratch and command allocators freed under pressure.
mod idlefree;
mod prio;
mod zeroretry;
mod poolheap;
mod ownedslab;
pub mod heapfeed;
/// V2.8 (`BOGDY_HEAP_PASS_HELPERS`, AMD, off by default): helper threads for the heap buffer views pass.
mod heappass;
/// What ends the host's render passes, counted.
#[cfg(feature = "diagnostics")]
mod passes;
pub mod pager;
/// After the card was lost: the report in short, and one start with the safest settings.
pub mod safestart;
pub mod pieces;
/// Streamed mip levels on the card, under handles (in the title's memory's place).
pub mod mips;
mod detile_gpu;
mod bufobj;
/// The title's freed view slots, held back from its pool while lists in flight can name them.
pub mod slotfree;
/// Diagnostics: what each host descriptor shows, and those that show a destroyed object.
mod shows;
/// Diagnostics: the slots a material's texture-index table names, by what each names.
#[cfg(feature = "diagnostics")]
pub mod tableslots;
pub mod bvh;
pub mod dlss;
pub mod dlssfg;
pub(crate) mod mip_bias;
pub mod ffx;
pub mod fsr;
mod fsr_exposure;
mod fsr_masks;
// V2.8 AMD: FSR inputs against the render size (FidelityFX-SDK #218).
mod fsr_inputs;
// V2.7 AMD: the 30 s "FSR check" line and the frame generation pause at speed.
mod fgpause;
// V2.8 AMD: adaptive frame generation (`BOGDY_FG_ADAPT`).
mod fgadapt;
// V2.8 AMD: the driver frame pacing conditions under AMD's swap chain (log).
mod fgpacing;
// V3.0 C: frame generation past 2x (`BOGDY_FSR_FG_GENERATED`, `BOGDY_FG_OWN_MULTI`; off).
mod fgmulti;
mod fsrcheck;
pub mod xess;
pub mod xefg;
mod fsrfg;
mod fsrfg_proxy;
pub(crate) mod hudless;
pub mod capture;
pub mod propio;
#[allow(dead_code)]
mod grano;
pub mod console;
pub mod copyback;
#[cfg(feature = "diagnostics")]
mod constcheck;
#[cfg(feature = "diagnostics")]
pub mod passrec;
#[cfg(feature = "diagnostics")]
mod copystat;
/// The diagnostics build's counting allocator, for the binary to wrap its
/// own in.
#[cfg(feature = "diagnostics")]
pub use copystat::Counting;
pub mod descriptor;
pub mod device;
mod draw;
/// DirectStorage recording prioritizes reads after the first expensive heap scan.
pub static HEAVY_SCENE_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
mod drivercache;
pub mod dxgi;
pub mod fence;
pub mod frame;
pub mod hdr;
mod finals;
pub mod cardzones;
mod fillclose;
mod formatviews;
mod halves;
mod host;
mod intel;
mod indirect;
pub mod list;
#[cfg(feature = "diagnostics")]
mod loopreport;
pub mod object;
pub mod overlay;
mod perf_flags;
pub mod cpuprofile;
pub mod allocrate;
pub mod threadcap;
pub mod pipeline;
mod primitive;
pub mod query;
mod quadtally;
pub mod queue;
mod queues;
pub mod regions;
mod residency;
pub mod resource;
pub mod root;
pub mod rootsize;
mod renderopt;
mod rt;
pub use rt::{off_overruled as rt_off_overruled, refit_every as rt_refit_every, refits_skipped_take as rt_refits_skipped_take, set_lite as rt_set_lite};
mod sampler;
mod samplerstats;
pub mod shader_cache;
pub mod shader_pack;
pub mod shader_replace;
pub mod sharpen;
mod memory;
mod shadow;
mod safecopy;
mod staging;
#[cfg(feature = "diagnostics")]
mod nullviews;
#[cfg(feature = "diagnostics")]
mod skinstat;
pub mod signature;
pub mod texevents;
#[cfg(feature = "diagnostics")]
mod pickwatch;
// `BOGDY_PROFILE=1`: a sampling profiler of the busiest threads (diagnostic, off).
pub mod prof;
// V2.6 TEST2: one log line when the run ends (memory, frame generation copies, heaps).
pub mod exitreport;
#[cfg(feature = "diagnostics")]
mod texlevels;
mod texture;
mod titleviews;
mod planes;
pub use planes::exposure_status;
mod stall;
#[cfg(feature = "diagnostics")]
pub use stall::ticks;
pub mod streamed;
pub mod tablefill;
mod vmcalls;
mod watch;
pub mod wcheap;
pub mod wcdemand;
#[cfg(feature = "diagnostics")]
mod writers;

pub use host::{
    crash_context, alt_enter, ask_display_mode, closes_game_window, display_mode_status, mesh_shader_support, on_background_thread,
    on_every_report, on_failure, on_frame_thread, on_report, on_window_gone, on_window_input,
    require_gameplay_device, run_exit_code, set_frame_threads, window_input,
};
pub use hostmem::title_wc_heap;
pub use titleviews::title_memory_view;
/// For the runtime's changes of mapping (`bogdy-hle` xmem): `f`, a call
/// that maps (`unmap` false) or takes away (true) a view of title memory,
/// timed with our own memory-map calls in diagnostics builds.
pub fn mapping_call<T>(unmap: bool, f: impl FnOnce() -> T) -> T {
    let _zone = if unmap {
        bogdy_tracy::zone!("title memory: unmap a view")
    } else {
        bogdy_tracy::zone!("title memory: map a view")
    };
    vmcalls::timed(f, |_| if unmap { vmcalls::Vm::Unmap } else { vmcalls::Vm::Map })
}
/// The runtime's memory-map calls other than mapping a view into a
/// placeholder and taking one away ([`mapping_call`]).
#[derive(Clone, Copy)]
pub enum MappingCall {
    /// Splitting a placeholder around a range before mapping a view there,
    /// or joining the placeholders a range lies over.
    Split,
}
/// For the runtime's other memory-map calls: `f`, a call of kind `kind`,
/// timed with our own memory-map calls in diagnostics builds; `ok` says
/// whether it did what it was asked (a split that failed is counted apart).
pub fn mapping_call_of<T>(kind: MappingCall, f: impl FnOnce() -> T, ok: impl FnOnce(&T) -> bool) -> T {
    let _zone = match kind {
        MappingCall::Split => bogdy_tracy::zone!("title memory: split a placeholder"),
    };
    vmcalls::timed(f, |r| match kind {
        MappingCall::Split if ok(r) => vmcalls::Vm::Split,
        MappingCall::Split => vmcalls::Vm::SplitFailed,
    })
}
/// Diagnostics, for the runtime's changes of mapping: counts `n` under
/// `what` (0 scattered mappings, 1 their pages, 2 their runs of addresses
/// that follow one another, 3 pages mapped where they are shown already,
/// 4 placeholder splits not made as the range was known to be one
/// placeholder, 5 of those mappings failing all the same).
pub fn mapping_note(what: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_note(what, n);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (what, n);
}
/// Where a change of title memory's mapping comes from ([`mapping_change`]).
#[derive(Clone, Copy)]
pub enum MappingOrigin {
    /// `XMemMapPhysicalPages` called by `XMemMapPhysicalPagesScatter`, page
    /// by page.
    Scatter,
    /// `XMemMapPhysicalPages` called by the title, returning to `at`; the
    /// title's image is at `image` (0 unknown).
    Title { at: usize, image: usize },
}
/// Diagnostics: one change of title memory's mapping from `origin`, mapping
/// (`map`) or clearing `pages` pages.
pub fn mapping_change(origin: MappingOrigin, map: bool, pages: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_change(origin, map, pages);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (origin, map, pages);
}
pub use watch::{
    ViewShort, kernel_write_begins, kernel_wrote, title_memory_reading, title_memory_remapped,
    title_memory_remapping,
    title_memory_view_again, title_memory_view_call, title_memory_view_cut, title_memory_view_short,
};

fn enabled_by_default(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|value| {
        let value = value.trim();
        value == "0" || value.eq_ignore_ascii_case("off")
    })
}
