//! 3.1.1 Deluxe, AMD only: what may go to a true D3D12 compute queue
//! (`BOGDY_ASYNC_COMPUTE=1`, `crate::queues`), and what that queue did.
//!
//! V2.6 let the title's compute lists run on such a queue on AMD cards and
//! the one run made with it lost the card after about 50 s (0x887A0005).
//! Reading the code found work no compute queue takes:
//! - the compare of card copies behind a compute submission with no list of
//!   its own open went out in a direct list (`crate::host` `card_before`);
//! - the direct queue's layouts became the compute queue's by adding 8,
//!   not 6: a texture in unordered access was said to be a copy source;
//! - layouts of targets and depth were said to be the common one, which
//!   the texture was not in;
//! - a barrier taking a depth texture out of unordered access draws its
//!   depth twin into it (`HostList::twin_out`): a draw in a compute list;
//! - barriers of ray-tracing structures alone lost their accesses, by bits
//!   that are other ones in the header, and global barriers came out with
//!   no access on a side, which D3D12 does not take.
//!
//! With [`strict`] each of these is right or goes to the graphics queue:
//! [`crate::barriers::refuses`] says, before a title barrier is recorded, whether a compute
//! list may hold it; if not, the title list goes on in a direct host list
//! (`crate::list` `to_graphics`) and `crate::host` sends that part to the
//! graphics queue, ordered as the title's queue orders it. [`run`] is the
//! last look: no list goes to a queue of another type.
//!
//! Other vendors' cards keep the path they had: [`strict`] is false there.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

/// Whether the title's compute runs on a true compute queue under the rules
/// here: `BOGDY_ASYNC_COMPUTE=1` on an AMD card.
#[inline]
pub(crate) fn strict() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::queues::async_compute() && crate::vendor::card_vendor() == Some(crate::vendor::AMD))
}

/// `BOGDY_ASYNC_OVERLAP=1` (off; only with [`strict`]): the waits between
/// the two queues that no hazard needs are left out.
/// - The layer's sends ahead of a graphics submission go in a call of their
///   own, so that a compute submission behind them does not stand behind
///   the title's graphics lists sent with them too.
/// - An upload into textures no list has been able to read yet does not
///   hold the graphics queue behind the compute work in the air.
#[inline]
pub(crate) fn overlap() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = strict() && crate::perf_flags::opt_in(bogdy_core::switches::var("BOGDY_ASYNC_OVERLAP").as_deref());
        if on {
            tracing::info!("host queues: waits no hazard needs are left out (BOGDY_ASYNC_OVERLAP=1)");
        }
        on
    })
}

const SYNC_NONE: u32 = D3D12_BARRIER_SYNC_NONE.0 as u32;
const SYNC_ALL: u32 = D3D12_BARRIER_SYNC_ALL.0 as u32;
const COMPUTE_SHADING: u32 = D3D12_BARRIER_SYNC_COMPUTE_SHADING.0 as u32;
const RAYTRACING: u32 = D3D12_BARRIER_SYNC_RAYTRACING.0 as u32;
/// The sync scopes a compute list has.
const SYNCS: u32 = (D3D12_BARRIER_SYNC_COMPUTE_SHADING.0
    | D3D12_BARRIER_SYNC_RAYTRACING.0
    | D3D12_BARRIER_SYNC_COPY.0
    | D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0
    | D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.0
    | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0
    | D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_SPLIT.0) as u32;

const COMMON: u32 = D3D12_BARRIER_ACCESS_COMMON.0 as u32;
const NO_ACCESS: u32 = D3D12_BARRIER_ACCESS_NO_ACCESS.0 as u32;
const UAV: u32 = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0 as u32;
const SRV: u32 = D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0 as u32;
const COPY_SOURCE: u32 = D3D12_BARRIER_ACCESS_COPY_SOURCE.0 as u32;
const COPY_DEST: u32 = D3D12_BARRIER_ACCESS_COPY_DEST.0 as u32;
/// The accesses a compute list has.
const ACCESSES: u32 = UAV
    | SRV
    | COPY_SOURCE
    | COPY_DEST
    | (D3D12_BARRIER_ACCESS_CONSTANT_BUFFER.0
        | D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0
        | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ.0
        | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE.0) as u32;

/// The accesses a compute list may have to a texture in `layout`; `None`
/// where such a list may not name the layout at all (targets, depth,
/// resolves, shading rate, video, the direct queue's own).
pub(crate) fn layout_accesses(layout: u32) -> Option<u32> {
    match D3D12_BARRIER_LAYOUT(layout as i32) {
        D3D12_BARRIER_LAYOUT_UNDEFINED => Some(0),
        D3D12_BARRIER_LAYOUT_COMMON | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COMMON => {
            Some(UAV | SRV | COPY_SOURCE | COPY_DEST)
        }
        D3D12_BARRIER_LAYOUT_GENERIC_READ | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_GENERIC_READ => Some(SRV | COPY_SOURCE),
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_UNORDERED_ACCESS => Some(UAV),
        D3D12_BARRIER_LAYOUT_SHADER_RESOURCE | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_SHADER_RESOURCE => Some(SRV),
        D3D12_BARRIER_LAYOUT_COPY_SOURCE | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_SOURCE => Some(COPY_SOURCE),
        D3D12_BARRIER_LAYOUT_COPY_DEST | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_DEST => Some(COPY_DEST),
        _ => None,
    }
}

/// A sync mask as a compute list has it: the shader stages it does not have
/// are its compute and ray-tracing ones, never less than was asked.
fn sync(asked: u32) -> u32 {
    if asked & SYNC_ALL != 0 {
        return SYNC_ALL;
    }
    let kept = asked & SYNCS;
    if asked & !SYNCS != 0 { kept | COMPUTE_SHADING | RAYTRACING } else { kept }
}

/// A global barrier as a compute list has it. D3D12 takes no NO_ACCESS in
/// one and any access before only with any after (`crate::barriers`
/// `global_takes`; V2.6 broke both), so a side of accesses only a graphics
/// queue has becomes any access behind or ahead of everything.
pub(crate) fn global(asked: [u32; 2], access: [u32; 2]) -> ([u32; 2], [u32; 2]) {
    let side = |i: usize| {
        let kept = if access[i] == NO_ACCESS { 0 } else { access[i] & ACCESSES };
        // Any access was asked, or none that is had here.
        if access[i] == COMMON && asked[i] != SYNC_NONE {
            (sync(asked[i]), COMMON)
        } else if kept == 0 || asked[i] == SYNC_NONE {
            (SYNC_ALL, COMMON)
        } else {
            (sync(asked[i]), kept)
        }
    };
    let (before, after) = (side(0), side(1));
    let after = if before.1 == COMMON { (after.0, COMMON) } else { after };
    ([before.0, after.0], [before.1, after.1])
}

/// One side of a texture barrier in a layout a compute list may name
/// ([`layout_accesses`]; `crate::barriers::refuses` kept the others out). A graphics
/// access in such a layout becomes every access the layout has here.
pub(crate) fn texture_side(asked: u32, access: u32, layout: u32) -> (u32, u32) {
    let held = layout_accesses(layout).unwrap_or(0);
    // Out of no layout, the sync is the wait for the texture that had the
    // memory before (`crate::barriers` `wait_for_the_memory`): it stays.
    if held == 0 || asked == SYNC_NONE || access == NO_ACCESS {
        return (sync(asked), NO_ACCESS);
    }
    let common = held == UAV | SRV | COPY_SOURCE | COPY_DEST;
    match access & held {
        0 if common => (sync(asked), COMMON),
        0 => (SYNC_ALL, held),
        kept => (sync(asked), kept),
    }
}

fn valid_sync(asked: u32) -> bool {
    asked == SYNC_ALL || asked & !SYNCS == 0
}

/// Whether a global barrier is one a compute list takes: the debug builds'
/// check of what is about to be recorded.
pub(crate) fn valid_global(asked: [u32; 2], access: [u32; 2]) -> bool {
    asked.iter().all(|&s| s != SYNC_NONE && valid_sync(s))
        && access.iter().all(|&a| a & !ACCESSES == 0)
        && (access[0] != COMMON || access[1] == COMMON)
}

/// [`valid_global`] for one side of a texture barrier in `layout`.
pub(crate) fn valid_texture_side(asked: u32, access: u32, layout: u32) -> bool {
    let Some(held) = layout_accesses(layout) else { return false };
    let common = held == UAV | SRV | COPY_SOURCE | COPY_DEST;
    valid_sync(asked)
        // NONE goes with no access.
        && (asked != SYNC_NONE || access == NO_ACCESS)
        // (COMMON is no bits: only the common layouts hold it.)
        && (access == NO_ACCESS || access & !held == 0 && (access != COMMON || common))
}

/// The legacy states a compute list may name.
pub(crate) const COMPUTE_STATES: u32 = 0x1 | 0x8 | 0x40 | 0x200 | 0x400 | 0x800 | 0x40_0000;

/// Whether a use in state `wanted` of a texture of the layer's own resting
/// in `rest` (`crate::host::HostList` `own_use`) takes a transition a compute
/// list may not record: it is moved, and either state has bits only the
/// graphics queue has (loaded handles rest in both shader reads, 0xC0).
pub(crate) fn own_refused(rest: u32, wanted: u32) -> bool {
    wanted & !rest != 0 && (rest | wanted) & !COMPUTE_STATES != 0
}

/// Why a compute list may not hold something, and how often it was met.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refused {
    /// A layout only a graphics queue has, before or after.
    Layout(u32),
    /// A depth texture into or out of unordered access: copied to or from
    /// its twin, the depth plane by a draw.
    DepthTwin,
    /// A target or depth texture with no unordered access, or one that is
    /// to be cleared as a target, taken into use out of no layout.
    TargetInit,
    /// The upscaler's dispatch: its passes and their states are AMD's or
    /// Intel's own and were made for a direct list.
    Upscaler,
    /// A copy that moves a texture of the layer's own out of a resting state
    /// only a graphics queue has ([`own_refused`]).
    OwnState,
}

impl Refused {
    fn place(self) -> usize {
        match self {
            Self::Layout(_) => 0,
            Self::DepthTwin => 1,
            Self::TargetInit => 2,
            Self::Upscaler => 3,
            Self::OwnState => 4,
        }
    }

    fn name(self) -> &'static str {
        [
            "a layout of the graphics queue",
            "a depth texture's twin",
            "a target's first use",
            "the upscaler",
            "a move of a texture resting in a graphics state",
        ][self.place()]
    }
}

/// Since the start: title lists that went on in a direct list, by why.
static REFUSED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Submissions' parts sent to the graphics queue for it.
static REROUTED: AtomicU64 = AtomicU64::new(0);
/// Lists kept from a queue of another type ([`run`]).
static MISMATCHED: AtomicU64 = AtomicU64::new(0);
/// Legacy transitions of the layer's own textures that lost a state only a
/// graphics queue has.
static MASKED: AtomicU64 = AtomicU64::new(0);
/// Uploads that did not hold the graphics queue ([`overlap`]).
static FRESH: AtomicU64 = AtomicU64::new(0);

/// A title compute list goes on in a direct host list, for `why`.
pub(crate) fn refused(why: Refused) {
    if REFUSED[why.place()].fetch_add(1, Relaxed) < 4 {
        tracing::info!(
            ?why,
            "async compute: a title compute list holds {}; from there on it runs on the graphics queue (the first four are said)",
            why.name()
        );
    }
}

/// A part of a compute submission goes to the graphics queue.
pub(crate) fn rerouted() {
    REROUTED.fetch_add(1, Relaxed);
}

/// A legacy transition on a compute list lost graphics states.
pub(crate) fn masked(from: u32, to: u32) {
    if strict() && MASKED.fetch_add(1, Relaxed) == 0 {
        tracing::warn!(
            from = format_args!("{from:#x}"),
            to = format_args!("{to:#x}"),
            "async compute: a transition of a texture of the layer's own on a compute list names graphics states, left out (said once, counted)"
        );
    }
}

/// An upload into textures nothing read yet did not wait.
pub(crate) fn fresh_upload() {
    FRESH.fetch_add(1, Relaxed);
}

/// The lists that queue type `queue` takes of `lists`, with how many it does
/// not: the pure part of [`run`].
fn of_type<T: Clone>(
    lists: &[T],
    queue: D3D12_COMMAND_LIST_TYPE,
    kind: impl Fn(&T) -> D3D12_COMMAND_LIST_TYPE,
) -> Option<Vec<T>> {
    if lists.iter().all(|l| kind(l) == queue) {
        return None;
    }
    Some(lists.iter().filter(|l| kind(l) == queue).cloned().collect())
}

/// [`crate::residency::execute`] for a submission's lists on host queue
/// `at`; with [`strict`], a list of another type than the queue's is named
/// and left out: the runtime's answer to one is the loss of the card.
///
/// # Safety
/// As [`crate::residency::execute`], but for the lists' type.
pub(crate) unsafe fn run(at: usize, queue: &ID3D12CommandQueue, lists: &[Option<ID3D12CommandList>]) {
    if strict() {
        let wanted = if at == crate::queues::COMPUTE { D3D12_COMMAND_LIST_TYPE_COMPUTE } else { D3D12_COMMAND_LIST_TYPE_DIRECT };
        // SAFETY: a plain query of live lists.
        let kind = |l: &Option<ID3D12CommandList>| l.as_ref().map_or(wanted, |l| unsafe { l.GetType() });
        if let Some(kept) = of_type(lists, wanted, kind) {
            let left = (lists.len() - kept.len()) as u64;
            if MISMATCHED.fetch_add(left, Relaxed) == 0 {
                tracing::error!(
                    left,
                    queue = crate::queues::name(at),
                    "async compute: lists of another type than their queue were left out (said once, counted); report this"
                );
            }
            debug_assert!(false, "{left} lists of another type than the {} queue", crate::queues::name(at));
            if !kept.is_empty() {
                // SAFETY: by contract.
                unsafe { crate::residency::execute(queue, &kept) };
            }
            return;
        }
    }
    // SAFETY: by contract.
    unsafe { crate::residency::execute(queue, lists) };
}

/// Host lists in the order they run, as stretches that go to one queue:
/// whether each is compute, and how many lists it has.
pub(crate) fn stretches(compute: impl Iterator<Item = bool>) -> Vec<(bool, usize)> {
    let mut out: Vec<(bool, usize)> = Vec::new();
    for is_compute in compute {
        match out.last_mut() {
            Some((last, n)) if *last == is_compute => *n += 1,
            _ => out.push((is_compute, 1)),
        }
    }
    out
}

/// The time both of two queues' lists cover, of `a` and `b` as (start, end)
/// in one clock: each joined first, as a queue's lists may overlap by the
/// timestamps they take.
pub(crate) fn both(mut a: Vec<(u64, u64)>, mut b: Vec<(u64, u64)>) -> u64 {
    let join = |spans: &mut Vec<(u64, u64)>| {
        spans.retain(|s| s.0 < s.1);
        spans.sort_unstable();
        spans.dedup_by(|next, last| {
            let meets = next.0 <= last.1;
            if meets {
                last.1 = last.1.max(next.1);
            }
            meets
        });
    };
    join(&mut a);
    join(&mut b);
    let (mut i, mut j, mut sum) = (0, 0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        sum += x.1.min(y.1).saturating_sub(x.0.max(y.0));
        if x.1 <= y.1 { i += 1 } else { j += 1 }
    }
    sum
}

/// The waits put on each host queue since the last line, by reason (the
/// `WHY_` places of `crate::queues`).
static WAITS: [[AtomicU64; 6]; 2] = [const { [const { AtomicU64::new(0) }; 6] }; 2];
/// Milliseconds a frame (in microseconds, summed) since the last line: both
/// queues with work and neither at a wait, the graphics queue at a wait for
/// the other, the compute queue at one; then the seconds counted.
static CLOCK: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Host queue `queue` was told to wait for the other, for `why`.
pub(crate) fn waited(queue: usize, why: usize) {
    if strict() {
        WAITS[queue][why].fetch_add(1, Relaxed);
    }
}

/// Once a frame line, from the card's clock (`crate::host`): ms a frame with
/// both queues at work, and at waits for each other. Every 30 s a line.
pub(crate) fn clock(frames: f64, both: f64, graphics: f64, compute: f64) {
    if !strict() {
        return;
    }
    for (sum, ms) in CLOCK.iter().zip([both, graphics, compute]) {
        sum.fetch_add((ms * frames * 1000.0) as u64, Relaxed);
    }
    CLOCK[3].fetch_add(frames as u64, Relaxed);
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let since = last.get_or_insert_with(std::time::Instant::now);
        if since.elapsed().as_secs() < 30 {
            return;
        }
        *since = std::time::Instant::now();
    }
    let [both, graphics, compute, frames] = CLOCK.each_ref().map(|c| c.swap(0, Relaxed) as f64);
    let frames = frames.max(1.0);
    let ms = |us: f64| us / 1000.0 / frames;
    let waits = WAITS.each_ref().map(|q| q.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames));
    let by = |w: &[f64; 6]| {
        ["title", "shared", "sends", "untold", "setup", "fetch"]
            .iter()
            .zip(w)
            .map(|(name, n)| format!("{name} {n:.2}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let [layout, twin, target, upscaler, own] = REFUSED.each_ref().map(|c| c.load(Relaxed));
    tracing::info!(
        "async compute, per frame over {frames:.0} frames: both queues at work {:.2} ms (the processor's watch of their \
         fences); at a wait for the other: graphics {:.2} ms, compute {:.2} ms; waits by reason: graphics ({}), compute \
         ({}). Since the start: lists sent on to the graphics queue for a layout {layout}, a depth twin {twin}, a target's \
         first use {target}, the upscaler {upscaler}, a texture of the layer's own {own}, in {} parts; lists of a wrong type left out {}; graphics states left \
         out of transitions {}; uploads that did not wait {}",
        ms(both),
        ms(graphics),
        ms(compute),
        by(&waits[crate::queues::GRAPHICS]),
        by(&waits[crate::queues::COMPUTE]),
        REROUTED.load(Relaxed),
        MISMATCHED.load(Relaxed),
        MASKED.load(Relaxed),
        FRESH.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAW: u32 = D3D12_BARRIER_SYNC_DRAW.0 as u32;
    const PIXEL: u32 = D3D12_BARRIER_SYNC_PIXEL_SHADING.0 as u32;
    const TARGET: u32 = D3D12_BARRIER_ACCESS_RENDER_TARGET.0 as u32;
    const AS_READ: u32 = D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ.0 as u32;
    const AS_WRITE: u32 = D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE.0 as u32;
    const BUILD: u32 = D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0 as u32;

    #[test]
    fn layouts_follow_the_header_not_an_offset() {
        // Targets, depth, resolves, shading rate, video and every one of the direct queue's.
        for layout in [2, 4, 5, 9, 10, 11, 12, 17, 18, 19, 20, 21, 22, 23, 30, 31] {
            assert_eq!(layout_accesses(layout), None, "layout {layout}");
        }
        assert_eq!(layout_accesses(26), Some(UAV), "the compute queue's unordered access");
        assert_eq!(layout_accesses(27), Some(SRV));
        assert_eq!(layout_accesses(28), Some(COPY_SOURCE));
        assert_eq!(layout_accesses(29), Some(COPY_DEST));
        assert_eq!(layout_accesses(u32::MAX), Some(0));
    }

    #[test]
    fn whatever_is_asked_comes_out_valid_for_a_compute_list() {
        let syncs = [0, 1, DRAW, PIXEL, COMPUTE_SHADING, PIXEL | COMPUTE_SHADING, 0x200, 0x800, 0x1000, BUILD, RAYTRACING, SYNC_ALL | 0x200];
        let accesses = [COMMON, NO_ACCESS, TARGET, UAV, SRV, SRV | 0x40, COPY_SOURCE | SRV, COPY_DEST, 0x200, AS_READ, AS_WRITE | UAV, 0x2];
        for s in syncs {
            for a in accesses {
                for (t, b) in syncs.iter().zip(accesses.iter().rev()) {
                    let (sync, access) = global([s, *t], [a, *b]);
                    assert!(valid_global(sync, access), "global {s:#x} {t:#x} {a:#x} {b:#x} -> {sync:x?} {access:x?}");
                }
                for layout in (0..=31).chain([u32::MAX]).filter(|&l| layout_accesses(l).is_some()) {
                    let (sync, access) = texture_side(s, a, layout);
                    assert!(valid_texture_side(sync, access, layout), "{layout}: {s:#x} {a:#x} -> {sync:#x} {access:#x}");
                }
            }
        }
    }

    #[test]
    fn a_structure_build_is_waited_for() {
        // The V2.6 rules dropped this one: a trace could read a structure still being built.
        assert_eq!(global([BUILD, RAYTRACING], [AS_WRITE, AS_READ]), ([BUILD, RAYTRACING], [AS_WRITE, AS_READ]));
    }

    #[test]
    fn a_graphics_side_waits_for_more_never_for_less() {
        assert_eq!(global([0x40, COMPUTE_SHADING], [TARGET, SRV]), ([SYNC_ALL, COMPUTE_SHADING], [COMMON, COMMON]));
        assert_eq!(global([COMPUTE_SHADING, PIXEL], [UAV, SRV]), ([COMPUTE_SHADING, COMPUTE_SHADING | RAYTRACING], [UAV, SRV]));
        assert_eq!(global([COMPUTE_SHADING, 0x40], [UAV, TARGET]), ([COMPUTE_SHADING, SYNC_ALL], [UAV, COMMON]));
        assert_eq!(texture_side(0x20, 0x40, 1), (SYNC_ALL, SRV | COPY_SOURCE));
        assert_eq!(texture_side(1, COMMON, 0), (1, COMMON));
    }

    #[test]
    fn a_texture_taken_out_of_no_layout_still_waits_for_the_memory() {
        let undefined = u32::MAX;
        assert_eq!(texture_side(COMPUTE_SHADING, NO_ACCESS, undefined), (COMPUTE_SHADING, NO_ACCESS));
        assert_eq!(texture_side(COMPUTE_SHADING, UAV, undefined), (COMPUTE_SHADING, NO_ACCESS));
        assert_eq!(texture_side(SYNC_ALL, NO_ACCESS, undefined), (SYNC_ALL, NO_ACCESS));
        // A graphics stage alone widens and does not vanish.
        assert_eq!(texture_side(PIXEL, COMMON, undefined), (COMPUTE_SHADING | RAYTRACING, NO_ACCESS));
        assert_eq!(texture_side(SYNC_NONE, NO_ACCESS, undefined), (SYNC_NONE, NO_ACCESS));
    }

    #[test]
    fn own_textures_resting_in_a_graphics_state_are_not_moved_on_a_compute_list() {
        const READS: u32 = 0xC0;
        assert!(own_refused(READS, 0x400), "a copy into a loaded handle's texture");
        assert!(own_refused(READS, 0x800), "a copy out of one");
        assert!(!own_refused(READS | 0x800, 0x800), "its resting state holds the use");
        assert!(!own_refused(READS, READS) && !own_refused(READS, 0));
        assert!(!own_refused(0x8, 0x800), "a twin rests in unordered access");
        assert!(own_refused(0x8, 0x80));
    }

    #[test]
    fn what_no_compute_list_takes_is_not_valid() {
        assert!(!valid_global([PIXEL, COMPUTE_SHADING], [UAV, SRV]));
        assert!(!valid_global([COMPUTE_SHADING; 2], [TARGET, SRV]));
        assert!(!valid_global([SYNC_NONE, COMPUTE_SHADING], [NO_ACCESS, SRV]), "V2.6 made such ones");
        assert!(!valid_global([SYNC_ALL, COMPUTE_SHADING], [COMMON, SRV]));
        assert!(!valid_texture_side(COMPUTE_SHADING, UAV, 20), "the direct queue's layout");
        assert!(!valid_texture_side(COMPUTE_SHADING, UAV, 28), "V2.6's mapping of it, a copy source");
        assert!(!valid_texture_side(SYNC_ALL, COMMON, 1));
        assert!(!valid_texture_side(SYNC_NONE, UAV, 3));
    }

    #[test]
    fn lists_of_another_type_are_kept_from_the_queue() {
        let (d, c) = (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE);
        assert!(of_type(&[c, c], c, |k| *k).is_none(), "nothing copied when all fit");
        assert_eq!(of_type(&[c, d, c], c, |k| *k), Some(vec![c, c]));
        assert_eq!(of_type(&[d], c, |k| *k), Some(vec![]));
    }

    #[test]
    fn stretches_keep_the_order_the_lists_run_in() {
        assert_eq!(stretches([true, true, false, false, true].into_iter()), [(true, 2), (false, 2), (true, 1)]);
        assert!(stretches(std::iter::empty()).is_empty());
    }

    #[test]
    fn both_counts_only_what_the_two_queues_share() {
        assert_eq!(both(vec![(0, 10)], vec![(4, 6), (8, 20)]), 4);
        // Lists of one queue that overlap are counted once, in any order.
        assert_eq!(both(vec![(5, 10), (0, 6)], vec![(0, 10)]), 10);
        assert_eq!(both(vec![(0, 5)], vec![(5, 9)]), 0);
        assert_eq!(both(vec![], vec![(0, 9)]), 0);
        assert_eq!(both(vec![(3, 1)], vec![(0, 9)]), 0, "a stretch that ends before it starts is none");
    }
}
