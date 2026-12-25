//! Draws and dispatches that run no work (`BOGDY_SKIP_EMPTY_DRAWS`, AMD only, off).
//!
//! D3D12 defines a `DrawInstanced`/`DrawIndexedInstanced` with no vertices, indices or
//! instances, a `Dispatch` with a group count of 0 in any dimension, and a mesh dispatch of
//! 0 groups as a command that does nothing: no vertex, pixel or thread is run, so nothing is
//! written. The translator workers still bind such a call's tables, root views and
//! descriptors before the host records the empty command. With the switch on, [`skip`] lets
//! the call go before any of that.
//!
//! What it keeps, so that the result is the same as without it:
//! * a title occlusion query open on the list (`crate::query`) is told every draw, so a list
//!   with one open is never cut;
//! * the colour-without-interface pass of FSR frame generation (`crate::hudless`) looks at
//!   every draw into the shown target, so it is never cut while that is wanted;
//!
//! The counters are kept with the switch off too: they tell what the switch would cut.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::host::HostList;

/// The kinds of call counted, in [`COUNTS`] order (seen, then skipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `DrawInstanced`, `DrawIndexedInstanced`.
    Draw,
    /// `Dispatch`, `DispatchX`.
    Dispatch,
    /// `DispatchMesh`.
    Mesh,
}

const SEEN: usize = 0;
const SKIPPED: usize = 3;

/// Since the last report: empty draws, dispatches and mesh dispatches seen; then the same,
/// skipped.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Whether `value` of `BOGDY_SKIP_EMPTY_DRAWS` asks for the cut: `1`, `on`, `true`, `yes`.
fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// The switch: asked for, and the card is AMD's.
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = asked(bogdy_core::switches::var("BOGDY_SKIP_EMPTY_DRAWS").as_deref()) && crate::vendor::is_amd();
        if on {
            tracing::info!("draws: BOGDY_SKIP_EMPTY_DRAWS=1, draws and dispatches that run no work are not translated");
        }
        on
    })
}

/// A draw that runs no vertex: no vertices (or indices), or no instances.
pub(crate) fn draw_is_empty(count: u32, instances: u32) -> bool {
    count == 0 || instances == 0
}

/// A dispatch of no thread group (in groups, or in threads: a count of 0 is 0 groups).
pub(crate) fn dispatch_is_empty(groups: [u32; 3]) -> bool {
    groups.contains(&0)
}

/// Whether an empty call is let go: the switch is on, and nothing looks at the call but the
/// host command it would record.
fn may_skip(on: bool, query_open: bool, hudless: bool) -> bool {
    on && !query_open && !hudless
}

/// An empty call of `kind` on `list`: counted, and true if it is not to be translated.
/// Only called for calls [`draw_is_empty`] or [`dispatch_is_empty`] say run no work.
#[inline]
pub(crate) fn skip(list: &HostList, kind: Kind) -> bool {
    COUNTS[SEEN + kind as usize].fetch_add(1, Ordering::Relaxed);
    let on = enabled();
    if !on {
        return false;
    }
    let hudless = kind == Kind::Draw && crate::hudless::wanted();
    if !may_skip(on, list.queries().open(), hudless) {
        return false;
    }
    COUNTS[SKIPPED + kind as usize].fetch_add(1, Ordering::Relaxed);
    true
}

/// The text added to the periodic frame line: what the empty calls were since the last one
/// (a frame's average), and the title lists not sent; empty if there was none (no spam).
pub(crate) fn report(frames: f64) -> String {
    let [dr, di, me, sdr, sdi, sme] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    let lists = crate::allocators::take_skipped_lists();
    // V2.7 (`BOGDY_EMPTY_LIST_FAST=1`): how many of the lists not sent took
    // the short path; nothing is added with the switch off.
    let short = crate::host::take_short_path_lists();
    let barriers = crate::host::take_barrier_path_lists();
    // V2.7 (`BOGDY_CONST_BARRIER_MERGE` / `BOGDY_EMPTY_LIST_FAST`): copies
    // into lists' constants on the card, and those with one barrier call.
    let constants = crate::host::take_card_constant_copies();
    if dr + di + me + lists == 0 {
        return String::new();
    }
    let per = |n: u64| n as f64 / frames.max(1.0);
    let mode = if enabled() { "BOGDY_SKIP_EMPTY_DRAWS=1" } else { "BOGDY_SKIP_EMPTY_DRAWS off: seen only" };
    let short = short.map_or_else(String::new, |n| {
        format!(", {:.1} of them on the short path (BOGDY_EMPTY_LIST_FAST=1)", per(n))
    });
    // V3.0 (`BOGDY_BARRIER_LIST_FAST`): and of them, those with only title barriers.
    let short = match barriers {
        Some(n) => format!("{short}, {:.1} on the barrier path (BOGDY_BARRIER_LIST_FAST)", per(n)),
        None => short,
    };
    let constants = constants.map_or_else(String::new, |(copies, merged)| {
        format!(
            "; copies into lists' constants on the card per frame: {:.1}, with one barrier call {:.1} \
             (BOGDY_CONST_BARRIER_MERGE)",
            per(copies),
            per(merged)
        )
    });
    format!(
        "; list work cut per frame: {:.1} host lists not sent (held nothing){short}, empty draws {:.1} seen {:.1} skipped, \
         empty dispatches {:.1} seen {:.1} skipped, empty mesh dispatches {:.1} seen {:.1} skipped ({mode}){constants}",
        per(lists),
        per(dr),
        per(sdr),
        per(di),
        per(sdi),
        per(me),
        per(sme),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic title command, as the translator workers get it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Cmd {
        State(u32),
        Draw { count: u32, instances: u32 },
        Indexed { count: u32, instances: u32 },
        Dispatch([u32; 3]),
        DispatchThreads([u32; 3], [u32; 3]),
        Mesh(u32),
    }

    /// What the card is asked to run: the work a command does (vertices x instances, groups),
    /// in order, and the state that reaches it. The reference model of "same output".
    fn run(list: &[Cmd], cut: bool) -> Vec<(u64, u64)> {
        let mut state = 0;
        let mut work = Vec::new();
        for &c in list {
            let (empty, units) = match c {
                Cmd::State(s) => {
                    state = s;
                    continue;
                }
                Cmd::Draw { count, instances } | Cmd::Indexed { count, instances } => {
                    (draw_is_empty(count, instances), u64::from(count) * u64::from(instances))
                }
                Cmd::Dispatch(g) => (dispatch_is_empty(g), g.iter().map(|&n| u64::from(n)).product()),
                Cmd::DispatchThreads(t, size) => {
                    let g = std::array::from_fn(|d| t[d].div_ceil(size[d]));
                    (dispatch_is_empty(g), g.iter().map(|&n| u64::from(n)).product())
                }
                Cmd::Mesh(x) => (x == 0, u64::from(x)),
            };
            if cut && empty {
                continue;
            }
            work.push((u64::from(state), units));
        }
        // What the card does is the commands that run something.
        work.retain(|&(_, units)| units != 0);
        work
    }

    #[test]
    fn empty_is_exactly_no_work() {
        let counts = [0, 1, 2, 3, 65_535, u32::MAX];
        for &count in &counts {
            for &instances in &counts {
                assert_eq!(
                    draw_is_empty(count, instances),
                    u64::from(count) * u64::from(instances) == 0,
                    "{count} x {instances}"
                );
            }
        }
        for &x in &counts {
            for &y in &counts {
                for &z in &counts {
                    assert_eq!(
                        dispatch_is_empty([x, y, z]),
                        x == 0 || y == 0 || z == 0,
                        "{x} {y} {z}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_cut_list_runs_what_the_whole_list_runs() {
        let list = [
            Cmd::State(1),
            Cmd::Draw { count: 3, instances: 1 },
            Cmd::Draw { count: 0, instances: 4 },
            Cmd::State(2),
            Cmd::Indexed { count: 36, instances: 0 },
            Cmd::Indexed { count: 36, instances: 2 },
            Cmd::Dispatch([8, 1, 1]),
            Cmd::Dispatch([8, 0, 1]),
            Cmd::DispatchThreads([0, 4, 4], [64, 1, 1]),
            Cmd::DispatchThreads([100, 4, 4], [64, 1, 1]),
            Cmd::State(3),
            Cmd::Mesh(0),
            Cmd::Mesh(5),
            Cmd::Draw { count: u32::MAX, instances: 0 },
            Cmd::Draw { count: u32::MAX, instances: u32::MAX },
        ];
        let whole = run(&list, false);
        let cut = run(&list, true);
        assert_eq!(whole, cut);
        // And it did cut: six calls ran nothing.
        let empty = list
            .iter()
            .filter(|c| match **c {
                Cmd::Draw { count, instances } | Cmd::Indexed { count, instances } => draw_is_empty(count, instances),
                Cmd::Dispatch(g) => dispatch_is_empty(g),
                Cmd::DispatchThreads(t, s) => dispatch_is_empty(std::array::from_fn(|d| t[d].div_ceil(s[d]))),
                Cmd::Mesh(x) => x == 0,
                Cmd::State(_) => false,
            })
            .count();
        assert_eq!(empty, 6);
        assert_eq!(whole.len(), 6);
    }

    #[test]
    fn a_list_of_nothing_but_empty_calls_runs_nothing() {
        let list = [Cmd::State(9), Cmd::Draw { count: 0, instances: 0 }, Cmd::Dispatch([0, 0, 0]), Cmd::Mesh(0)];
        assert!(run(&list, false).is_empty());
        assert!(run(&list, true).is_empty());
    }

    #[test]
    fn only_a_call_nothing_else_looks_at_is_let_go() {
        assert!(may_skip(true, false, false));
        assert!(!may_skip(false, false, false), "switch off");
        assert!(!may_skip(true, true, false), "a query is open on the list");
        assert!(!may_skip(true, false, true), "the hudless copy looks at draws");
    }

    #[test]
    fn the_switch_is_off_unless_asked() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("no"), Some("2"), Some("garbage")] {
            assert!(!asked(v), "{v:?}");
        }
        for v in ["1", "on", "ON", " true ", "Yes"] {
            assert!(asked(Some(v)), "{v:?}");
        }
    }
}
