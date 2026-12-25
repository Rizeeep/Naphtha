//! V2.6 TEST2: one line when the run ends, to read the memory and heap figures
//! of a whole play at a glance. Log only: nothing here changes what the layer
//! does, on any card, and it costs nothing until the title exits.
//!
//! It says, in this order:
//! - the card's use at the close: what the layer's account calls required
//!   beside what the system counts as in use, the most it was, the layer's
//!   target and the budget;
//! - the pairs of depth and motion-vector copies frame generation made (it
//!   keeps every pair it ever made);
//! - the bytes the 64 KiB rounding of the buffers placed in the layer's heaps
//!   adds (alive at the close and at the most), on the card and in all;
//! - the heaps made while a buffer waited for one ("loose"), in all and since
//!   the world was first seen drawing, and the heaps made ahead of need, with
//!   the ones `BOGDY_PREMAKE_HEAPS` made.
//!
//! V2.7 adds, at the end (the fields before are as V2.6 said them):
//! - the required memory split into the layer's own pools and what no pool
//!   names, what the layer allocated beside what the system counts resident,
//!   and what lives in the layer's heaps against their size, with the empty
//!   heaps held by kind;
//! - the caches that only grow (placed textures, shader containers and
//!   translations, host pipelines) and the depth twins, those never asked for
//!   apart;
//! - the kept mip textures' cycle since the start: taken back, missed,
//!   dropped, the looks over the target and their rate, the trim's reserve
//!   (`BOGDY_AMD_TRIM_RESERVE_MB`) and what it dropped, and the frames at each
//!   level of the streaming pressure.

use std::sync::Once;

use crate::heaps::{KIND_NAMES, KINDS, Occupancy, Tally};

const MB: f64 = (1u64 << 20) as f64;

/// The closing line. The first call says it; later ones (the title can leave
/// by more than one road) say nothing.
pub fn line() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::info!(
            "{}; {}{}{}{}",
            text(&crate::heaps::tally()),
            crate::host::retire_hold_text(),
            // V2.7 `BOGDY_IDLE_SCRATCH_FREE`: empty with the switch off.
            crate::idlefree::run_end_text(),
            release_text(&release_parts()),
            // V3.0 (T8): the memory core's figures; empty with `BOGDY_CORE_V3=0`.
            crate::core3::status::exit_text()
        );
        // V3.0 (T1): what the memory changes did, and the texture census.
        tracing::info!("{}", t1_text(crate::cardmem::kept_near_bands(), crate::mips::reactive_trim_counts()));
        if let Some(unseen) = crate::pipeline::make::unseen::text() {
            tracing::info!("{unseen}");
        }
        // 3.1 Deluxe, log only: which heaps took 20 ms or more to make.
        if let Some(slow) = crate::heaps::slow_make_text() {
            tracing::info!("{slow}");
        }
        if let Some(census) = crate::hostmem::census_text() {
            tracing::info!("{census}");
        }
    });
    // V3.0 B/C (audit B/C 7): the memory core's trim callback unregistered, once; nothing if never registered.
    crate::core3::osmem::unregister_trim();
    // V2.7: the session's aggregated notices (mesh pipelines refused), on every road out; said once.
    crate::device::caps::session_end_notice();
    // V3.0 (T2): the allocator's own figures, once (log only; `BOGDY_ALLOC_END_STATS=0` off).
    crate::allocrate::end_line();
}

/// V3.0 (T1): the closing figures of the memory changes: the band choices the
/// pressure would have thinned and the near bands kept whole
/// (`BOGDY_PRESSURE_KEEP_NEAR`), and the reactive trim's looks, those left
/// short, the kept textures' bytes it dropped and the bytes that did not fit
/// (`BOGDY_TRIM_REACTIVE`).
fn t1_text(kept_near: u64, reactive: [u64; 4]) -> String {
    let [looks, short, dropped, debt] = reactive;
    format!(
        "memory (V3.0): near and middle streamed texture bands kept whole under pressure {kept_near} times; reactive \
         trim: {looks} looks dropped kept textures for streamed textures that did not fit under the target ({} MB did \
         not fit, {} MB of kept textures dropped, left short {short})",
        debt >> 20,
        dropped >> 20
    )
}

fn counts(by_kind: &[u64; KINDS]) -> String {
    let shown: Vec<String> = KIND_NAMES
        .iter()
        .zip(by_kind)
        .filter(|&(_, &n)| n != 0)
        .map(|(name, n)| format!("{name} {n}"))
        .collect();
    if shown.is_empty() {
        "none".to_owned()
    } else {
        shown.join(", ")
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / MB
}

fn memory() -> String {
    let Some(f) = crate::cardmem::fresh_figures() else {
        return "the system reports no figures for the card".to_owned();
    };
    let account = crate::hostmem::now();
    // The kept textures move bytes between classes but never out of the sum.
    let required =
        crate::cardmem::by_class(&account, &f, 0)[crate::cardmem::Class::Required as usize];
    format!(
        "required {} MB, in use {} MB (peak {} MB, target {} MB, budget {} MB)",
        required >> 20,
        f.used >> 20,
        crate::cardmem::used_peak().max(f.used) >> 20,
        f.target() >> 20,
        f.budget >> 20
    )
}

/// The line's text for `t` and the figures of the moment.
fn text(t: &Tally) -> String {
    format!(
        "run end: card memory {}; frame generation input copy pairs made {}; 64 KiB rounding of placed buffers: card \
         {:.1} MB alive (at most {:.1}), all kinds {:.1} MB alive (at most {:.1}); heaps made loose (a buffer waited): \
         all run {} ({} ms), in play {} ({} ms); made ahead {}; premade by BOGDY_PREMAKE_HEAPS: card {}, upload {}{}",
        memory(),
        crate::dlssfg::copies_made(),
        mb(t.pad_live[0]),
        mb(t.pad_peak[0]),
        mb(t.pad_live.iter().sum()),
        mb(t.pad_peak.iter().sum()),
        counts(&t.loose),
        t.loose_ms,
        t.loose_in_play
            .as_ref()
            .map_or_else(|| "the world was never seen".to_owned(), counts),
        t.loose_ms_in_play
            .map_or_else(|| "-".to_owned(), |ms| ms.to_string()),
        counts(&t.ahead),
        t.premade[0],
        t.premade[1],
        extra_text(&Extra::now()),
    )
}

/// V2.7 (`feat/v27-vram2`): what the opt-in memory switches did, each part
/// only while its switch is on (unset: nothing of theirs is added), and the
/// log-only count of takes that found room after waiting for the growth lock
/// while `BOGDY_HEAP_GROW_ONE` is on (its default).
fn release_parts() -> Vec<String> {
    [
        crate::heaps::empty_release_text(),
        crate::mips::ghosts_text(),
        crate::heaps::card_ahead_text(),
        crate::heaps::recheck_text(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The text [`release_parts`] adds at the very end of the closing line (after
/// the retire hold's figures).
fn release_text(parts: &[String]) -> String {
    if parts.is_empty() {
        String::new()
    } else {
        format!("; V2.7 memory switches: {}", parts.join("; "))
    }
}

/// V2.7: the figures the closing line adds, read once at the close.
struct Extra {
    /// The split and the figures it was made with; `None`: the system
    /// reports none.
    split: Option<(crate::cardmem::Split, crate::cardmem::Figures)>,
    /// The layer's buffer heaps by kind (`None`: their lock was held), and
    /// the streamed textures' heaps' bytes and bytes taken.
    buffer_heaps: Option<[Occupancy; KINDS]>,
    texture_heaps: Option<[u64; 2]>,
    /// Placed textures: entries and title memory, with a host copy and its
    /// bytes (`None`: the table's lock was held).
    placed: ([u64; 2], Option<[u64; 2]>),
    /// Shader containers and bytes, translations and bytes; host pipelines
    /// made and loaded.
    shaders: [u64; 4],
    pipelines: [u64; 2],
    /// Depth twin sets ([`crate::resource::twin_counts`]).
    twins: [u64; 5],
    /// Kept mip textures taken back, missed and dropped since the start.
    kept: [u64; 3],
    /// Looks, looks over the target, kept textures dropped for it and their
    /// bytes, and the minutes since the first look.
    run: ([u64; 4], f64),
    /// The trim's reserve: as the switch leaves it and as before, in bytes;
    /// and its counts ([`crate::mips::reserve_trim_counts`]).
    reserve: Option<[u64; 2]>,
    reserve_counts: [u64; 4],
    /// Frames at each level of the streaming pressure.
    pressure: [u64; crate::cardmem::MOST_PRESSURE as usize + 1],
}

impl Extra {
    fn now() -> Extra {
        let figures = crate::cardmem::fresh_figures();
        let [made, loaded, ..] = crate::pipeline::host_counts();
        let [reused, missed, gone, _] = crate::mips::kept_counts();
        Extra {
            split: figures.map(|f| (crate::cardmem::split(&crate::hostmem::now(), &f), f)),
            buffer_heaps: crate::heaps::occupancy(),
            texture_heaps: crate::texheap::bytes(),
            placed: crate::resource::placed_counts(true),
            shaders: crate::pipeline::kept(),
            pipelines: [made, loaded],
            twins: crate::resource::twin_counts(),
            kept: [reused, missed, gone],
            run: crate::cardmem::run_counts(),
            reserve: figures.map(|f| [f.trim_reserve(), f.reserve()]),
            reserve_counts: crate::mips::reserve_trim_counts(),
            pressure: crate::cardmem::pressure_frames(),
        }
    }
}

/// The text [`Extra`] adds to the closing line, in MB.
fn extra_text(e: &Extra) -> String {
    let mbs = |b: u64| b >> 20;
    let split = e.split.map_or_else(
        || "the system reports no figures for the card".to_owned(),
        |(s, _)| {
            format!(
                "required {} MB = the layer's own pools {} MB + on the card in no pool {} MB (driver, pipelines, swap \
                 chain, upscaler, descriptor heaps); allocated by the layer {} MB, resident by the system's count {} MB",
                mbs(s.engine + s.outside),
                mbs(s.engine),
                mbs(s.outside),
                mbs(s.allocated),
                mbs(s.resident)
            )
        },
    );
    let textures = e.texture_heaps.map_or_else(
        || "none yet".to_owned(),
        |[heaps, taken]| format!("{} of {} MB", mbs(taken), mbs(heaps)),
    );
    let ([placed, placed_bytes], host) = e.placed;
    let host = host.map_or_else(
        || "host copies not read (the table's lock was held)".to_owned(),
        |[n, bytes]| format!("{n} with a host copy, {} MB", mbs(bytes)),
    );
    let [sets, sets_bytes, never, never_bytes, made] = e.twins;
    let [reused, missed, gone] = e.kept;
    let ([looks, over, dropped, dropped_bytes], minutes) = e.run;
    let rate = if minutes > 0.0 {
        over as f64 / minutes
    } else {
        0.0
    };
    let reserve = e.reserve.map_or_else(
        || "not known".to_owned(),
        |[now, before]| {
            if now < before {
                format!(
                    "{} MB (bounded by BOGDY_AMD_TRIM_RESERVE_MB, {} MB without it)",
                    mbs(now),
                    mbs(before)
                )
            } else {
                format!("{} MB (a sixteenth of the budget)", mbs(now))
            }
        },
    );
    let [asked, unmet, reserve_dropped, reserve_bytes] = e.reserve_counts;
    let pressure: Vec<String> = e
        .pressure
        .iter()
        .enumerate()
        .map(|(level, n)| format!("{level} {n}"))
        .collect();
    format!(
        "; V2.7 card memory split: {split}; alive in the layer's heaps on the card: buffer heaps {}, streamed textures' \
         heaps {textures}; in the PC's memory: buffer heaps {}; caches that only grow: placed textures {placed} ({} MB of \
         title memory, {host}), shader containers {} ({} MB), translations {} ({} MB), host pipelines made {} and \
         loaded {}; depth twin sets {sets} alive ({} MB), {never} never asked for ({} MB), {made} made since the start; \
         kept mip textures since the start: reused {reused}, missed {missed}, gone {gone}, dropped for the target \
         {dropped} ({} MB); looks over the target {over} of {looks} ({rate:.0} a minute over {minutes:.1} minutes); \
         the trim's reserve {reserve}: asked in {asked} looks, left short in {unmet}, {reserve_dropped} kept textures \
         dropped for it ({} MB); frames by streaming pressure level: {}",
        crate::cardmem::heaps_text(e.buffer_heaps.as_ref(), true),
        crate::cardmem::heaps_text(e.buffer_heaps.as_ref(), false),
        mbs(placed_bytes),
        e.shaders[0],
        mbs(e.shaders[1]),
        e.shaders[2],
        mbs(e.shaders[3]),
        e.pipelines[0],
        e.pipelines[1],
        mbs(sets_bytes),
        mbs(never_bytes),
        mbs(dropped_bytes),
        mbs(reserve_bytes),
        pressure.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tally() -> Tally {
        let mut t = Tally {
            loose: [0; KINDS],
            loose_in_play: None,
            loose_ms: 0,
            loose_ms_in_play: None,
            ahead: [0; KINDS],
            premade: [0, 0],
            pad_live: [0; KINDS],
            pad_peak: [0; KINDS],
        };
        t.loose[1] = 3;
        t.loose[0] = 1;
        t
    }

    #[test]
    fn should_say_what_the_v30_memory_changes_did_when_the_run_ends() {
        let text = t1_text(42, [7, 1, 300 << 20, 250 << 20]);
        assert!(text.contains("kept whole under pressure 42 times"), "{text}");
        assert!(text.contains("7 looks dropped") && text.contains("250 MB did not fit"), "{text}");
        assert!(text.contains("300 MB of kept textures dropped, left short 1"), "{text}");
    }

    #[test]
    fn heap_counts_name_only_the_kinds_that_made_some() {
        assert_eq!(counts(&tally().loose), "card 1, upload 3");
        assert_eq!(counts(&tally().ahead), "none");
    }

    #[test]
    fn the_line_says_in_play_only_once_the_world_was_seen() {
        let mut t = tally();
        let before = text(&t);
        assert!(
            before.contains("in play the world was never seen (- ms)"),
            "{before}"
        );
        t.loose_in_play = Some([0, 2, 0, 0, 0, 0]);
        t.loose_ms_in_play = Some(240);
        t.premade = [4, 4];
        t.pad_live[0] = 3 << 20;
        t.pad_peak[0] = 5 << 20;
        let after = text(&t);
        assert!(after.contains("in play upload 2 (240 ms)"), "{after}");
        assert!(after.contains("card 3.0 MB alive (at most 5.0)"), "{after}");
        assert!(
            after.contains("premade by BOGDY_PREMAKE_HEAPS: card 4, upload 4"),
            "{after}"
        );
        // V2.7: the new figures come after every field of V2.6.
        let at = after
            .find("; V2.7 card memory split: ")
            .expect("the V2.7 part");
        assert!(after[..at].ends_with("upload 4"), "{after}");
    }

    fn extra() -> Extra {
        let mb = |n: u64| n << 20;
        let f = crate::cardmem::Figures {
            budget: mb(13486),
            system: mb(13486),
            used: mb(12175),
        };
        let split = crate::cardmem::Split {
            engine: mb(3400),
            outside: mb(3463),
            allocated: mb(8712),
            resident: mb(12175),
        };
        let mut heaps = [Occupancy::default(); KINDS];
        heaps[0] = Occupancy {
            heaps: 6,
            bytes: mb(768),
            taken: mb(219),
            empty: 2,
            empty_bytes: mb(256),
        };
        heaps[1] = Occupancy {
            heaps: 7,
            bytes: mb(896),
            taken: mb(216),
            empty: 5,
            empty_bytes: mb(640),
        };
        Extra {
            split: Some((split, f)),
            buffer_heaps: Some(heaps),
            texture_heaps: Some([mb(2560), mb(2217)]),
            placed: ([41_000, mb(5200)], Some([39_000, mb(4100)])),
            shaders: [9000, mb(310), 8000, mb(120)],
            pipelines: [2000, 105_876],
            twins: [12, mb(90), 4, mb(30), 20],
            kept: [63_631, 53_830, 29_807],
            run: ([5400, 5400, 29_807, mb(9000)], 3.0),
            reserve: Some([mb(256), mb(842)]),
            reserve_counts: [5400, 5100, 20_000, mb(7000)],
            pressure: [5000, 400, 0, 0, 0],
        }
    }

    #[test]
    fn should_add_the_memory_switches_part_only_when_one_is_on() {
        assert_eq!(release_text(&[]), "");
        // The test process sets no switch: none of the opt-in switches' parts
        // (the log-only BOGDY_HEAP_GROW_ONE count follows that switch, on by default).
        let parts = release_parts();
        assert!(parts.len() <= 1, "{parts:?}");
        assert!(
            parts.iter().all(|p| p.contains("(BOGDY_HEAP_GROW_ONE)")),
            "{parts:?}"
        );
        assert_eq!(
            release_text(&["a 1".to_owned(), "b 2".to_owned()]),
            "; V2.7 memory switches: a 1; b 2"
        );
    }

    #[test]
    fn should_split_required_and_name_every_v27_figure_when_the_run_ends() {
        let text = extra_text(&extra());
        for part in [
            "; V2.7 card memory split: required 6863 MB = the layer's own pools 3400 MB + on the card in no pool 3463 MB",
            "allocated by the layer 8712 MB, resident by the system's count 12175 MB",
            "buffer heaps card 219 of 768 (2 empty, 256), streamed textures' heaps 2217 of 2560 MB",
            "in the PC's memory: buffer heaps upload 216 of 896 (5 empty, 640)",
            "placed textures 41000 (5200 MB of title memory, 39000 with a host copy, 4100 MB)",
            "shader containers 9000 (310 MB), translations 8000 (120 MB), host pipelines made 2000 and loaded 105876",
            "depth twin sets 12 alive (90 MB), 4 never asked for (30 MB), 20 made since the start",
            "reused 63631, missed 53830, gone 29807, dropped for the target 29807 (9000 MB)",
            "looks over the target 5400 of 5400 (1800 a minute over 3.0 minutes)",
            "the trim's reserve 256 MB (bounded by BOGDY_AMD_TRIM_RESERVE_MB, 842 MB without it): asked in 5400 looks, \
             left short in 5100, 20000 kept textures dropped for it (7000 MB)",
            "frames by streaming pressure level: 0 5000, 1 400, 2 0, 3 0, 4 0",
        ] {
            assert!(text.contains(part), "missing {part:?} in {text}");
        }
    }

    #[test]
    fn should_say_what_was_not_read_when_figures_or_locks_are_missing() {
        let e = Extra {
            split: None,
            buffer_heaps: None,
            texture_heaps: None,
            placed: ([0, 0], None),
            reserve: None,
            ..extra()
        };
        let text = extra_text(&e);
        assert!(
            text.contains("split: the system reports no figures for the card;"),
            "{text}"
        );
        assert!(
            text.contains(
                "buffer heaps not read (their lock was held), streamed textures' heaps none yet"
            ),
            "{text}"
        );
        assert!(
            text.contains("host copies not read (the table's lock was held)"),
            "{text}"
        );
        assert!(text.contains("the trim's reserve not known:"), "{text}");
        let unbounded = Extra {
            reserve: Some([842 << 20, 842 << 20]),
            ..extra()
        };
        assert!(
            extra_text(&unbounded)
                .contains("the trim's reserve 842 MB (a sixteenth of the budget)")
        );
    }
}
