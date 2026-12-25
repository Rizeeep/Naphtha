//! V3.0 (T8): the core's once-a-second work and its lines (module comment
//! of `crate::core3`): the trim notifications registered, the frame
//! generation reserve kept up to date, a fall of the budget given to the
//! cache as a trim, the memory reservation, empty card heaps given back while
//! the use is past the soft limit, a one-line status every [`LINE_MS`] and a
//! closing line, to compare a run with `BOGDY_CORE_V3=0`.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// How often the status line is written.
pub(crate) const LINE_MS: u64 = 10_000;
/// Seconds past the soft limit between two returns of the empty card heaps.
pub(crate) const SHED_EVERY: u64 = 5;
/// A fall of the budget by this much or more is given to the cache as a trim.
pub(crate) const BUDGET_FALL: u64 = 128 << 20;

/// The budget at the last tick (0: none yet), the most the use was past the
/// soft limit, empty heaps given back and their bytes, and the tick the line
/// was last written at.
static LAST_BUDGET: AtomicU64 = AtomicU64::new(0);
static OVER_SOFT_PEAK: AtomicU64 = AtomicU64::new(0);
static SHED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static LAST_LINE: AtomicU64 = AtomicU64::new(0);
/// Ticks past the soft limit and past the hard one.
static OVER: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The trim a budget that went from `last` to `now` asks of the cache.
pub(crate) fn budget_fall(last: u64, now: u64) -> u64 {
    let fall = last.saturating_sub(now);
    if last != 0 && fall >= BUDGET_FALL { fall } else { 0 }
}

/// Once a second (`crate::host`'s `second`); nothing with the core off.
pub(crate) fn second() {
    if !super::on() {
        return;
    }
    super::osmem::register_trim();
    let account = crate::hostmem::now();
    let card = crate::hostmem::Place::Card as usize;
    super::budget::set_frame_gen_bytes(account.pools[crate::hostmem::Pool::FrameGen as usize][card]);
    let Some(f) = crate::cardmem::fresh_figures() else { return };
    let l = f.core_limits();
    let fall = budget_fall(LAST_BUDGET.swap(f.budget, Relaxed), f.budget);
    if fall > 0 {
        super::budget::ask_trim(fall);
        tracing::info!(fall_mb = fall >> 20, budget_mb = f.budget >> 20, "memory core V3: the budget fell; the texture cache gives up as much");
    }
    let reclaimable = crate::cardmem::reclaimable();
    super::osmem::reserve(f.used.saturating_sub(reclaimable));
    OVER[0].fetch_add(1, Relaxed);
    if f.used > l.soft {
        let over = OVER[1].fetch_add(1, Relaxed);
        OVER_SOFT_PEAK.fetch_max(f.used - l.soft, Relaxed);
        // Empty card heaps go back now rather than when idle, every
        // [`SHED_EVERY`] seconds past the soft limit (not every second: a heap
        // made again in play is a hitch).
        if over % SHED_EVERY == 0 {
            let (heaps, bytes) = crate::heaps::shed_empty_card_heaps();
            SHED[0].fetch_add(heaps as u64, Relaxed);
            SHED[1].fetch_add(bytes, Relaxed);
        }
    }
    if f.used > l.hard {
        OVER[2].fetch_add(1, Relaxed);
    }
    let now = super::now_ms();
    let last = LAST_LINE.load(Relaxed);
    if now >= last + LINE_MS && LAST_LINE.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        tracing::info!("{}", line(f.used, f.budget, l, reclaimable));
    }
}

/// The status line's text.
fn line(used: u64, budget: u64, l: super::budget::Limits, reclaimable: u64) -> String {
    let mb = |b: u64| b >> 20;
    let [asks, cap, asked, cold, bytes, stops, emergency, _] = super::residency::counts();
    let [reserved, ..] = super::osmem::reservation_counts();
    let [trims, trim_bytes] = std::array::from_fn(|i| super::budget::TRIMS[i].load(Relaxed));
    let [planned, evicted, resident, heaps, evicted_mb, evicted_now, after] = crate::host::quarantine::counts();
    format!(
        "memory core V3: use {} of {} MB (soft {}, hard {}, frame generation reserve {}); can give up {} (cache {}); \
         cache drops {} for its size, {} for room or trims, {} cold, {} past the hard limit ({} MB), room asks {}, \
         all protected {}; read again after a drop {}; trims {} ({} MB); reserved {} MB; empty heaps given back {} \
         ({} MB); quarantine: planned {planned}, evicted {evicted} ({heaps} heaps, {evicted_mb} MB, {evicted_now} now), \
         made resident again {resident}, waiting for their fence {after}; streaming pressure {}",
        mb(used),
        mb(budget),
        mb(l.soft),
        mb(l.hard),
        mb(l.fg_reserve),
        mb(reclaimable),
        mb(crate::mips::kept_bytes()),
        cap,
        asked,
        cold,
        emergency,
        mb(bytes),
        asks,
        stops,
        crate::mips::rereads(),
        trims,
        mb(trim_bytes),
        mb(reserved),
        SHED[0].load(Relaxed),
        mb(SHED[1].load(Relaxed)),
        crate::cardmem::pressure_level(),
    )
}

/// The closing line's part (`crate::exitreport`); empty with the core off.
pub(crate) fn exit_text() -> String {
    if !super::on() {
        return String::new();
    }
    let [ticks, over_soft, over_hard] = std::array::from_fn(|i| OVER[i].load(Relaxed));
    let [notes_budget, notes_periodic] = super::osmem::trim_notes();
    let [reserved, asked, refused] = super::osmem::reservation_counts();
    let [asks, cap, room, cold, bytes, stops, emergency, _] = super::residency::counts();
    let q = crate::host::quarantine::counts();
    let [resident_failed, skipped, unresident_runs] = crate::host::quarantine::troubles();
    format!(
        "; memory core V3: seconds past the soft limit {over_soft} of {ticks}, past the hard limit {over_hard}, most \
         past the soft limit {} MB; cache drops for its size {cap}, for room or trims {room}, cold {cold}, past the hard \
         limit {emergency} ({} MB), room asks {asks}, all protected {stops}, read again after a drop {}; trim \
         notifications to the budget {notes_budget}, periodic {notes_periodic}; reservation {} MB (asked {asked}, \
         refused {refused}); empty heaps given back {} ({} MB); quarantine planned {}, evicted {} ({} heaps, {} MB), \
         made resident again {} (failed {resident_failed}, lists not run for it {skipped}, run without it \
         {unresident_runs}); pipelines lean {}",
        OVER_SOFT_PEAK.load(Relaxed) >> 20,
        bytes >> 20,
        crate::mips::rereads(),
        reserved >> 20,
        SHED[0].load(Relaxed),
        SHED[1].load(Relaxed) >> 20,
        q[0],
        q[1],
        q[3],
        q[4],
        q[2],
        super::pipelines_lean(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_ask_a_trim_only_for_a_real_fall_of_the_budget() {
        const MB: u64 = 1 << 20;
        assert_eq!(budget_fall(0, 14_000 * MB), 0, "the first look is no fall");
        assert_eq!(budget_fall(14_000 * MB, 13_950 * MB), 0, "jitter");
        assert_eq!(budget_fall(14_000 * MB, 13_000 * MB), 1_000 * MB);
        assert_eq!(budget_fall(13_000 * MB, 14_000 * MB), 0, "a rise");
    }

    #[test]
    fn should_say_nothing_at_the_end_with_the_core_off() {
        if std::env::var_os("BOGDY_CORE_V3").is_none() {
            assert!(exit_text().is_empty());
        }
    }
}
