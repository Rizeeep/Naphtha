// Adapted from Mandy `apps/leonida/src/subrender/longfirst/tests.rs` (f34ee7d0a, GPL-3.0); the tests of
// waiting heads, scarce pages in the model, scene changes and the measurement line are ours.

use std::time::Duration;

use super::*;

fn q(number: u32, ready: bool, us: u32) -> Queued {
    Queued { number, ready, us, asks: false, builds: false }
}

fn asks(q: Queued) -> Queued {
    Queued { asks: true, ..q }
}

fn at(queue: &[Queued]) -> usize {
    pick(queue, Now::default()).at
}

const ASKED: Noted = Noted { asked: true, built: false };
const NOTHING: Noted = Noted { asked: false, built: false };

#[test]
fn the_switch_is_on_unless_turned_off() {
    assert_eq!([few(None), few(Some("")), few(Some(" ")), few(Some("1")), few(Some(" on ")), few(Some("4"))], [FEW; 6]);
    assert_eq!([few(Some("0")), few(Some(" 0 ")), few(Some("off")), few(Some("FALSE")), few(Some("no"))], [0; 5]);
    assert_eq!([few(Some("2")), few(Some("6"))], [2, 6]);
    assert_eq!([few(Some("7")), few(Some("lots"))], [FEW; 2], "not understood: as 1");
}

#[test]
fn by_default_the_card_decides_once_it_is_known() {
    assert!(by_card(None) && by_card(Some(" ")));
    assert!(!by_card(Some("1")) && !by_card(Some("0")) && !by_card(Some("4")));
    // 8, 12, 16 GB; 24 and 32.
    assert!([8_188, 12_282, 16_303].into_iter().all(stands_on));
    assert!(![24_564, 32_607].into_iter().any(stands_on));
    let now = |live: &Live| live.now.load(Ordering::Relaxed);
    for (mb, most) in [(8_188, 4), (16_303, 4), (32_607, 0)] {
        let live = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8).left_to_the_card();
        live.ask_card(|| None);
        assert_eq!(now(&live), 0, "the title's order until the card is known");
        live.ask_card(|| Some(mb));
        assert_eq!(now(&live), most, "{mb}");
        live.ask_card(|| panic!("asked once it is known"));
    }
    // A switch that says so does not ask.
    let said = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8);
    said.ask_card(|| panic!("asked"));
    assert_eq!(now(&said), 4);
    // Off: the card is not asked either.
    let off = Live::new(&QUEUE, 0x1_4000_0000, 0, 8).left_to_the_card();
    off.ask_card(|| panic!("asked"));
    assert_eq!(now(&off), 0);
}

#[test]
fn two_threads_always_take_the_oldest() {
    assert_eq!(most_ahead(4, 8), 4);
    assert_eq!(most_ahead(6, 7), 5);
    assert_eq!(most_ahead(4, 5), 3);
    assert_eq!(most_ahead(4, 2), 0);
    assert_eq!(most_ahead(0, 8), 0);
    // And so it is put in place. (Addresses of an image that is not there.)
    let most = |few: usize, threads: usize| Live::new(&QUEUE, 0x1_4000_0000, few, threads).most;
    assert_eq!([most(6, 6), most(6, 8), most(4, 5), most(4, 8), most(0, 8)], [4, 6, 3, 4, 0]);
}

/// The build's calls and places, for what is worked out from them.
const QUEUE: PhaseQueue = PhaseQueue {
    lock_to_take: bogdy_game::mips::CallSite { rva: 0x1000, bytes: [0xE8, 0xFB, 0x0F, 0, 0] },
    exec: bogdy_game::mips::CallSite { rva: 0x1100, bytes: [0xE8, 0xFB, 0xFE, 0xFF, 0xFF] },
    ring: 0x2000,
    read: 0x2400,
    count: 0x2404,
    tasks: 0x2410,
    task_size: 0x30,
    phase_at: 0,
    number_at: 0x2C,
    waits_at: 0,
    function_at: 8,
    id_at: 0x1C,
    reserve: 0,
    pages: 4,
};

#[test]
fn the_calls_replaced_still_reach_what_they_named() {
    let live = Live::new(&QUEUE, 0x1_4000_0000, 4, 8);
    assert_eq!((live.lock, live.exec), (0x1_4000_2000, 0x1_4000_1000));
}

#[test]
fn none_is_moved_with_few_transient_pages_left() {
    // The pool's fifth for all, a third of it, 8 at most.
    assert_eq!([floor(0), floor(4), floor(32), floor(64), floor(128), floor(512)], [8, 0, 1, 4, 8, 8]);
    // Reserve and pool, where `QUEUE` has them.
    let words = [AtomicU32::new(8), AtomicU32::new(128)];
    let live = Live::new(&QUEUE, words.as_ptr() as usize, 4, 8);
    assert!(!live.few_pages());
    words[0].store(7, Ordering::Relaxed);
    assert!(live.few_pages());
    live.see_pages();
    words[0].store(20, Ordering::Relaxed);
    live.see_pages();
    assert_eq!(live.fewest_pages.load(Ordering::Relaxed), 7);
    // The choice: the head stays, and it is counted; nothing is asked when
    // none would be moved.
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING);
    }
    title.queue(&made, 0, 2);
    let ring = title.ring.clone();
    // SAFETY: the test's own memory.
    unsafe {
        assert_eq!(order.choose(4, || false, || true), Taken::default());
        assert_eq!(title.ring, ring);
        assert_eq!(order.counts[3].load(Ordering::Relaxed), 1);
        assert_eq!(order.choose(0, || false, || panic!("none is to be moved")), Taken::default());
        assert!(order.choose(4, || false, || false).ahead);
    }
}

#[test]
fn with_scarce_transient_pages_the_titles_order_stays() {
    // The long ones last: with pages, they go first.
    let mut list = RECORDED[0][8..].to_vec();
    list.extend_from_slice(&RECORDED[0][..8]);
    let made = independent(&list);
    let mut title = Title::new();
    let order = order_of(&mut title);
    let most = most_ahead(FEW, 8) as u32;
    let mut frame = run(&mut title, &made, 8, Some((&order, most)));
    for _ in 0..2 {
        frame = run(&mut title, &made, 8, Some((&order, most)));
    }
    let in_order: Vec<usize> = (0..made.len()).collect();
    assert_ne!(frame.began, in_order, "with pages left the order of the starts changes");
    title.scarce = true;
    let short = order.counts[3].load(Ordering::Relaxed);
    let frame = run(&mut title, &made, 8, Some((&order, most)));
    assert_eq!(frame.began, in_order, "too few pages left: the title's order");
    assert_eq!(frame.submitted, in_order);
    assert!(order.counts[3].load(Ordering::Relaxed) > short, "and each one left is counted");
}

#[test]
fn a_phase_is_ready_only_when_what_it_waits_for_was_released() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: Some(0) }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING);
    }
    title.queue(&made, 0, 2);
    // Nothing released and nobody waiting; a thread waiting; released.
    for (count, ahead) in [(0, false), (1, false), (-1, true)] {
        title.waits[1].store(count, Ordering::Release);
        // SAFETY: the test's own memory.
        assert_eq!(unsafe { order.choose(4, || false, || false) }.ahead, ahead, "count {count}");
    }
}

#[test]
fn a_waiting_phase_is_never_moved_and_a_waiting_head_is_passed() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    // The head waits, so does the longest; two ready ones behind.
    let made = [
        Made { id: 5, us: 100, after: Some(0) },
        Made { id: 1, us: 4_000, after: None },
        Made { id: 78, us: 13_000, after: Some(0) },
        Made { id: 11, us: 6_900, after: None },
    ];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING);
    }
    title.queue(&made, 0, 4);
    let mut began = Vec::new();
    for release_78 in [false, false, true, false] {
        if release_78 {
            title.waits[2].store(-1, Ordering::Release);
        }
        let (task, taken) = title.take(Some(&order), 4, false).unwrap();
        began.push(task);
        drop(order.until_done(taken));
    }
    // The ready ones pass the waiting head, longest first; the 13 ms one only once released.
    assert_eq!(began, [3, 1, 2, 0]);
    assert_eq!(order.counts[1].load(Ordering::Relaxed), 3, "each past a head that still waits");
    assert_eq!(order.counts[0].load(Ordering::Relaxed), 0);
    assert_eq!(order.ahead.load(Ordering::Relaxed), 0);
}

#[test]
fn a_phase_that_built_once_is_a_builder_for_good() {
    let t = Times::new();
    let now_and_then = key(0x100, 67);
    assert!(!t.add(now_and_then, 6_000, NOTHING));
    assert!(t.add(now_and_then, 6_000, Noted { asked: true, built: true }), "said once");
    for _ in 3..40 {
        assert!(!t.add(now_and_then, 6_000, NOTHING));
        assert_eq!(t.get(now_and_then), Some((6_000, Noted { asked: false, built: true })));
    }
    assert!(!t.add(now_and_then, 6_000, Noted { asked: true, built: true }));
}

#[test]
fn with_no_history_the_head_stays() {
    assert_eq!(at(&[]), 0);
    assert_eq!(at(&[q(0, true, 0), q(1, true, 0), q(2, true, 0)]), 0);
    // A new phase weighs nothing until measured; the long ones are known.
    let times = Times::new();
    assert_eq!(times.get(key(0x15B_4AA0, 1)), None);
    assert!(guess(1) > guess(78) && guess(78) > LONG_US && guess(67) == 0 && guess(200) == 0);
}

#[test]
fn the_longest_ready_phase_goes_first() {
    assert_eq!(at(&[q(0, true, 100), q(1, true, 5_000), q(2, true, 13_000), q(3, true, 9_000)]), 2);
    // Not one that waits, whatever its length.
    assert_eq!(at(&[q(0, true, 100), q(1, true, 5_000), q(2, false, 13_000)]), 1);
    // Not a short one, even past a head that waits.
    assert_eq!(at(&[q(0, true, 0), q(1, true, LONG_US - 1)]), 0);
    assert_eq!(at(&[q(0, false, 9_000), q(1, true, LONG_US - 1)]), 0);
    // Past a head that waits a long one goes, shorter than the head or not.
    assert_eq!(at(&[q(0, false, 9_000), q(1, true, LONG_US)]), 1);
}

#[test]
fn near_equals_keep_their_order() {
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 8_000)]), 0);
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 9_000)]), 0, "an eighth more is not enough");
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 9_001)]), 1);
    // The same choice whichever of two near equals is a little longer.
    for (a, b) in [(9_000, 9_400), (9_400, 9_000), (9_200, 9_200)] {
        assert_eq!(at(&[q(0, true, 50), q(1, true, a), q(2, true, b)]), 1);
    }
}

#[test]
fn after_a_scene_change_the_choice_follows_the_new_times() {
    let t = Times::new();
    let (a, b) = (key(0x100, 1), key(0x200, 78));
    for _ in 0..30 {
        t.add(a, 13_000, NOTHING);
        t.add(b, 4_000, NOTHING);
    }
    let chosen = |t: &Times| {
        let (us_a, us_b) = (t.get(a).unwrap().0, t.get(b).unwrap().0);
        at(&[q(0, true, 100), q(1, true, us_a), q(2, true, us_b)])
    };
    assert_eq!(chosen(&t), 1);
    // One stall of the other does not swing it.
    t.add(a, 13_000, NOTHING);
    t.add(b, 900_000, NOTHING);
    assert_eq!(chosen(&t), 1);
    // The scene changes: the first is short now, the second long.
    let mut frames = 0;
    while chosen(&t) != 2 {
        t.add(a, 2_000, NOTHING);
        t.add(b, 12_000, NOTHING);
        frames += 1;
        assert!(frames < 30, "the choice never followed");
    }
    assert!((3..12).contains(&frames), "a few frames, not one: {frames}");
}

#[test]
fn none_is_moved_far_ahead_of_the_oldest() {
    let far = |n: u32| at(&[q(10, true, 10), q(11, true, 10), q(n, true, 13_000)]);
    assert_eq!(far(10 + REACH - 1), 2);
    assert_eq!(far(10 + REACH), 0);
}

#[test]
fn a_phase_that_needs_the_buffer_pass_waits_for_an_earlier_one_to_take_it() {
    let queue = [q(0, true, 10), asks(q(1, true, 500)), asks(q(2, true, 13_000)), q(3, true, 6_000)];
    let due = Now { pass_due: true, ..Now::default() };
    // Due, and task 1 will take it: the next longest that does not need it.
    assert_eq!(pick(&queue, due), Pick { at: 3, left: true });
    // Taken: the longest.
    assert_eq!(pick(&queue, Now::default()), Pick { at: 2, left: false });
    // Due, with task 1 being recorded and not there yet: the same.
    let without = [queue[0], queue[2], queue[3]];
    assert_eq!(pick(&without, Now { asking: true, ..due }), Pick { at: 2, left: true });
    // Due, and the long one is the first that needs it: it would take it in
    // its turn too.
    assert_eq!(pick(&without, due), Pick { at: 1, left: false });
}

#[test]
fn a_phase_that_builds_structures_stays_behind_the_builders_before_it() {
    let builds = |q: Queued| Queued { builds: true, ..q };
    let queue = [q(0, true, 10), builds(q(1, true, 500)), builds(q(2, true, 9_700)), q(3, true, 6_000)];
    assert_eq!(at(&queue), 3, "the next longest goes");
    // The one before it being recorded: the same. Done: it goes.
    let without = [queue[0], queue[2], queue[3]];
    assert_eq!(pick(&without, Now { building: true, ..Now::default() }).at, 2);
    assert_eq!(at(&without), 1);
    // A phase that builds nothing passes a builder.
    assert_eq!(at(&[builds(q(0, true, 500)), q(1, true, 13_000)]), 1);
}

#[test]
fn phases_not_measured_are_taken_to_do_all_that_holds_one_back() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    // Lighting last, none measured: it is known to be long, but may be
    // waiting for what any phase before it does.
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    title.queue(&made, 0, 2);
    // SAFETY: the test's own memory.
    assert_eq!(unsafe { order.choose(4, || false, || false) }, Taken { ahead: false, asks: true, builds: true });
    // The first one measured and found to do nothing of the kind: it goes.
    order.times.add(key(0x1000 + 5 * 16, 5), 100, NOTHING);
    drop(order.until_done(Taken { ahead: false, asks: true, builds: true }));
    // SAFETY: as above.
    assert_eq!(unsafe { order.choose(4, || true, || false) }, Taken { ahead: true, asks: true, builds: true });
}

#[test]
fn times_are_averaged_by_phase_and_function() {
    let t = Times::new();
    let (lighting, other) = (key(0x15B_4AA0, 1), key(0x15B_4AA0, 2));
    t.add(lighting, 16_000, ASKED);
    assert_eq!(t.get(lighting), Some((16_000, ASKED)));
    assert_eq!(t.get(other), None, "another number is another phase");
    t.add(lighting, 8_000, NOTHING);
    assert_eq!(t.get(lighting), Some((15_000, NOTHING)), "an eighth of the new time");
    // A stall counts as at most 50 ms; nothing measured as 0 is forgotten.
    t.add(other, 900_000, NOTHING);
    assert_eq!(t.get(other), Some((MOST_US, NOTHING)));
    let quick = key(0x10, 3);
    t.add(quick, 0, NOTHING);
    assert_eq!(t.get(quick), Some((1, NOTHING)));
    // A phase missing for a while keeps its time.
    assert_eq!(t.get(lighting), Some((15_000, NOTHING)));
}

#[test]
fn a_full_table_drops_the_new_and_keeps_the_known() {
    let t = Times::new();
    for n in 0..SLOTS as u32 + 40 {
        t.add(key(0x1000 + n as usize * 16, n % 90), n + 1, NOTHING);
    }
    for n in 0..SLOTS as u32 + 40 {
        let expected = (n < SLOTS as u32).then_some((n + 1, NOTHING));
        assert_eq!(t.get(key(0x1000 + n as usize * 16, n % 90)), expected);
    }
}

#[test]
fn the_line_names_the_costliest_phases_and_counts_them_again() {
    let t = Times::new();
    for _ in 0..3 {
        t.add(key(0x100, 1), 13_000, NOTHING);
    }
    // Two functions with one number: two phases.
    t.add(key(0x200, 67), 2_000, NOTHING);
    t.add(key(0x300, 67), 2_500, NOTHING);
    t.add(key(0x400, 9), 500, NOTHING);
    t.add(key(0x500, 90), 900_000, NOTHING);
    assert_eq!(t.costliest(3), [(90, 900_000, 1), (1, 39_000, 3), (67, 2_500, 1)], "the time as measured, a stall too");
    assert!(t.costliest(5).is_empty(), "counted again from the line");
    assert!(t.get(key(0x100, 1)).is_some(), "the averages stay");
}

#[test]
fn the_tail_is_the_last_two_threads_that_ended_in_the_run() {
    assert_eq!(tail([], 100, 200), None);
    assert_eq!(tail([50, 90], 100, 200), None, "ended in an earlier run");
    assert_eq!(tail([150, 0], 100, 200), Some((50, None)));
    assert_eq!(tail([150, 190, 120, 40], 100, 200), Some((90, Some(40))));
    assert_eq!(tail([190, 150, 190], 100, 200), Some((90, Some(0))), "two at once");
    assert_eq!(tail([210, 150], 100, 200), Some((100, Some(60))), "an end read after the run's own: the run's");
}

#[test]
fn a_run_is_counted_with_its_tail() {
    let words = [AtomicU32::new(8), AtomicU32::new(128)];
    let live = Live::new(&QUEUE, words.as_ptr() as usize, 4, 8);
    let start = live.epoch + Duration::from_millis(5);
    live.run_began.store(live.nanos(start), Ordering::Relaxed);
    // Three threads ended 10, 18 and 20 ms into the run; a fourth in an earlier one.
    for (worker, ms) in [(0, 10), (1, 18), (2, 20)] {
        live.ends[worker].store(live.nanos(start + Duration::from_millis(ms)), Ordering::Relaxed);
    }
    live.ends[3].store(live.nanos(live.epoch + Duration::from_millis(1)), Ordering::Relaxed);
    live.run_ended(start + Duration::from_millis(23));
    let runs = live.runs.lock().unwrap();
    let r = &runs.0;
    assert_eq!((r.frames, r.run, r.run_max, r.until, r.gap, r.gap_max, r.gaps), (1, 23_000, 23_000, 20_000, 2_000, 2_000, 1));
    assert!(runs.1.is_some(), "the first line is due a period later");
}

#[test]
fn a_recording_thread_keeps_its_place_for_its_ends() {
    let words = [AtomicU32::new(8), AtomicU32::new(128)];
    let live = Live::new(&QUEUE, words.as_ptr() as usize, 4, 8);
    std::thread::scope(|s| {
        for n in 0..3u64 {
            let live = &live;
            s.spawn(move || {
                live.ended(live.epoch + Duration::from_millis(n + 1));
                live.ended(live.epoch + Duration::from_millis(10 + n));
            });
        }
    });
    assert_eq!(live.workers.load(Ordering::Relaxed), 3);
    let mut ends: Vec<u64> = live.ends.iter().map(|e| e.load(Ordering::Relaxed) / 1_000_000).filter(|&e| e != 0).collect();
    ends.sort_unstable();
    assert_eq!(ends, [10, 11, 12], "each thread's last");
}

#[test]
fn the_line_says_the_render_threads_time_its_tail_and_the_costliest() {
    let words = [AtomicU32::new(8), AtomicU32::new(128)];
    let live = Live::new(&QUEUE, words.as_ptr() as usize, 4, 8);
    live.order.times.add(key(0x100, 1), 13_000, NOTHING);
    for _ in 0..6 {
        live.order.times.add(key(0x200, 67), 1_000, NOTHING);
    }
    live.busy.store(40_000, Ordering::Relaxed);
    live.workers.store(8, Ordering::Relaxed);
    live.order.counts[0].store(3, Ordering::Relaxed);
    live.order.counts[1].store(1, Ordering::Relaxed);
    let line = live.line(Runs { frames: 2, run: 44_000, run_max: 25_000, until: 40_000, gap: 6_000, gap_max: 4_000, gaps: 2 });
    assert!(
        line.starts_with(
            "render phases, per frame over 2 frames: 22.00 ms in frame_run_render_phases on the render thread (longest 25.0), \
             20.00 ms of it until the last task was recorded (its wait for recording is at most that); the last recording thread \
             ends 3.00 ms after the one before it (longest 4.0); 20.00 ms recorded on 8 threads; costliest phases (ms per frame): \
             [1] 6.50, [67] 3.00 (3 runs); long phases first on: 2.00 started ahead of their turn (1.50 before a shorter one, \
             0.50 past one still waiting)"
        ),
        "{line}"
    );
    assert!(line.ends_with("(under 8 for all), fewest left while one ran ahead: none ran ahead"), "{line}");
    // Counted again from the line.
    let next = live.line(Runs::default());
    assert!(next.contains("costliest phases (ms per frame): none; long phases first on: 0.00 started"), "{next}");
}

// The title's side, as its code has it (title+0x43c38a0, +0x43c4140): the
// ring of 128 with an index of the last one written and of the last one
// taken, 48-byte task records filled in the order of the phase list, one
// null per thread at the end, and the render thread's wait and submission
// of the records one by one.

const TASK_WORDS: usize = 6;

/// A phase of a test's frame.
#[derive(Clone, Copy, Debug)]
struct Made {
    id: u32,
    us: u32,
    /// It waits for the task at this place in the list.
    after: Option<usize>,
}

/// The title's memory for one batch, at addresses that stay.
struct Title {
    ring: Box<[usize; PLACES]>,
    /// Read index, write index, count.
    read: Box<u32>,
    write: u32,
    count: Box<u32>,
    tasks: Vec<[u64; TASK_WORDS]>,
    phases: Vec<[u64; 4]>,
    waits: Vec<Box<AtomicI32>>,
    /// Too few transient pages are left for all to move a task.
    scarce: bool,
}

impl Title {
    fn new() -> Self {
        Self {
            ring: Box::new([0; PLACES]),
            read: Box::new(0),
            write: 0,
            count: Box::new(0),
            tasks: vec![[0; TASK_WORDS]; PLACES],
            phases: Vec::new(),
            waits: Vec::new(),
            scarce: false,
        }
    }

    fn places(&mut self) -> Places {
        Places {
            ring: self.ring.as_mut_ptr(),
            read: &raw const *self.read,
            count: &raw const *self.count,
            tasks: self.tasks.as_ptr() as usize,
            task_size: 8 * TASK_WORDS,
            phase_at: 0,
            number_at: 0x2C,
            waits_at: 0,
            function_at: 8,
            id_at: 0x1C,
        }
    }

    fn push(&mut self, task: usize) {
        self.write = (self.write + 1) % PLACES as u32;
        self.ring[self.write as usize] = task;
        *self.count += 1;
    }

    /// The batch queued; its first task is number `first` of the frame.
    fn queue(&mut self, made: &[Made], first: u32, threads: usize) {
        self.waits = made.iter().map(|_| Box::new(AtomicI32::new(0))).collect();
        self.phases = made
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let waits = if m.after.is_some() { &raw const *self.waits[i] as u64 } else { 0 };
                [waits, 0x1000 + u64::from(m.id) * 16, 0, u64::from(m.id) << 32]
            })
            .collect();
        for i in 0..made.len() {
            self.tasks[i] = [&raw const self.phases[i] as u64, 0, 0, 0, 0, u64::from(first + i as u32) << 32];
            self.push(&raw const self.tasks[i] as usize);
        }
        for _ in 0..threads {
            self.push(0);
        }
    }

    /// What a recording thread takes: its place in the list.
    fn take(&mut self, order: Option<&Order>, most: u32, pass_due: bool) -> Option<(usize, Taken)> {
        assert!(*self.count > 0, "a thread takes only what its semaphore counted");
        let scarce = self.scarce;
        // SAFETY: this memory, by one thread.
        let taken = order.map_or_else(Taken::default, |o| unsafe { o.choose(most, || pass_due, || scarce) });
        *self.read = (*self.read + 1) % PLACES as u32;
        *self.count -= 1;
        let task = self.ring[*self.read as usize];
        (task != 0).then(|| ((task - self.tasks.as_ptr() as usize) / (8 * TASK_WORDS), taken))
    }
}

/// One frame: when every task was recorded, the order the tasks began in
/// and the order their lists were submitted in.
#[derive(Debug, PartialEq, Eq)]
struct Frame {
    us: u32,
    began: Vec<usize>,
    submitted: Vec<usize>,
}

/// A batch run by `threads` recording threads, in the title's order
/// (`order` none) or with the choice, its times noted as the hook does.
fn run(title: &mut Title, made: &[Made], threads: usize, order: Option<(&Order, u32)>) -> Frame {
    title.queue(made, 0, threads);
    let records = title.tasks.clone();
    let n = made.len();
    let mut done: Vec<Option<u32>> = vec![None; n];
    let mut began = Vec::new();
    // Per thread: free from, or gone at its null.
    let mut free: Vec<Option<u32>> = vec![Some(0); threads];
    // Tasks under way: (end once known, task, thread).
    let mut running: Vec<(Option<u32>, usize, usize, Taken)> = Vec::new();
    let mut now = 0;
    while free.iter().any(Option::is_some) || !running.is_empty() {
        // What was waited for is done: the task begins.
        for r in &mut running {
            if r.0.is_none()
                && let Some(at) = done[made[r.1].after.unwrap()].filter(|&at| at <= now)
            {
                r.0 = Some(at.max(now) + made[r.1].us);
            }
        }
        // Ended by now.
        let mut k = 0;
        while k < running.len() {
            if running[k].0.is_some_and(|end| end <= now) {
                let (end, task, thread, taken) = running.remove(k);
                done[task] = end;
                free[thread] = end;
                if let Some((o, _)) = order {
                    drop(o.until_done(taken));
                    o.times.add(key(0x1000 + made[task].id as usize * 16 - o.base, made[task].id), made[task].us, NOTHING);
                }
                for (i, m) in made.iter().enumerate() {
                    if m.after == Some(task) {
                        title.waits[i].store(-1, Ordering::Release);
                    }
                }
            } else {
                k += 1;
            }
        }
        let mut took = false;
        for thread in 0..threads {
            if free[thread].is_some_and(|at| at <= now) {
                took = true;
                free[thread] = None;
                if let Some((task, taken)) = title.take(order.map(|o| o.0), order.map_or(0, |o| o.1), false) {
                    began.push(task);
                    let end = made[task].after.is_none().then_some(now + made[task].us);
                    running.push((end, task, thread, taken));
                }
            }
        }
        if !took {
            let next = running.iter().filter_map(|r| r.0).filter(|&end| end > now).min();
            let released = running.iter().any(|r| r.0.is_none() && done[made[r.1].after.unwrap()].is_some());
            match next {
                _ if released => {}
                Some(end) => now = end,
                None => assert!(running.is_empty(), "every thread waits: {began:?}"),
            }
        }
    }
    // The render thread's loop: task by task, in the order of the records.
    let submitted: Vec<usize> = (0..n)
        .map(|k| {
            assert!(done[k].is_some(), "task {k} was never recorded");
            let phase = title.tasks[k][0];
            title.phases.iter().position(|p| p as *const _ as u64 == phase).unwrap()
        })
        .collect();
    assert_eq!(title.tasks, records, "the tasks' records are the title's");
    assert_eq!(*title.count, 0);
    Frame { us: done.iter().flatten().copied().max().unwrap_or(0), began, submitted }
}

fn order_of(title: &mut Title) -> Order {
    Order::new(title.places(), 0)
}

/// xorshift: the same cases every run.
fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn shuffled(mut list: Vec<(u32, u32)>, seed: &mut u64) -> Vec<(u32, u32)> {
    for i in (1..list.len()).rev() {
        list.swap(i, (rng(seed) % (i as u64 + 1)) as usize);
    }
    list
}

/// (phase, microseconds) of two lines of Mandy's `LEONIDA_PHASE_STATS=1` (12
/// December, RTX 4070 Laptop, Core Ultra 7 155H, 1440p), the phases under
/// 40 microseconds left out. The order in the title's list was not recorded.
const RECORDED: [&[(u32, u32)]; 2] = [
    &[
        (1, 13_040), (78, 9_700), (65, 8_170), (11, 6_890), (67, 6_380), (25, 5_050), (69, 4_430), (36, 4_010), (58, 3_600),
        (85, 3_140), (14, 3_090), (15, 2_980), (13, 2_830), (24, 2_730), (90, 2_610), (23, 2_310), (74, 2_250), (75, 2_140),
        (76, 2_090), (64, 2_070), (70, 1_920), (73, 1_890), (68, 1_800), (83, 1_620), (18, 1_350), (62, 1_330), (30, 1_210),
        (71, 1_180), (42, 1_060), (44, 1_030), (26, 950), (81, 750), (45, 720), (21, 690), (66, 610), (77, 510), (33, 460),
        (82, 440), (79, 360), (40, 170), (88, 140), (27, 110), (84, 90), (19, 50), (3, 50),
    ],
    &[
        (1, 13_620), (78, 9_380), (65, 8_220), (69, 7_930), (67, 7_900), (11, 6_880), (25, 5_640), (90, 4_740), (76, 3_470),
        (85, 3_260), (14, 3_210), (70, 3_160), (15, 2_980), (13, 2_890), (36, 2_840), (24, 2_740), (73, 2_620), (74, 2_610),
        (83, 2_400), (75, 2_340), (64, 2_320), (58, 2_220), (23, 2_200), (68, 1_640), (62, 1_400), (26, 1_390), (30, 1_290),
        (66, 1_090), (71, 920), (42, 880), (77, 850), (44, 850), (18, 840), (81, 480), (82, 440), (79, 330), (45, 280),
        (33, 210), (40, 170), (21, 150), (27, 90), (88, 90), (84, 80), (19, 50), (3, 50),
    ],
];

fn independent(list: &[(u32, u32)]) -> Vec<Made> {
    list.iter().map(|&(id, us)| Made { id, us, after: None }).collect()
}

/// The frame after a few that gave the choice its history.
fn both(made: &[Made], threads: usize) -> (Frame, Frame) {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let most = most_ahead(FEW, threads) as u32;
    let mut long_first = run(&mut title, made, threads, Some((&order, most)));
    for _ in 0..2 {
        long_first = run(&mut title, made, threads, Some((&order, most)));
    }
    assert_eq!(order.ahead.load(Ordering::Relaxed), 0, "every task ahead of its turn was counted as done");
    (run(&mut title, made, threads, None), long_first)
}

#[test]
fn the_lists_are_submitted_in_the_titles_order() {
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    let mut moved = 0;
    for list in RECORDED {
        for _ in 0..200 {
            let mut made = independent(&shuffled(list.to_vec(), &mut seed));
            for (i, m) in made.iter_mut().enumerate().skip(1) {
                m.after = rng(&mut seed).is_multiple_of(5).then(|| (rng(&mut seed) % i as u64) as usize);
            }
            // (`run` also holds the records to what the title wrote.)
            let (title, ours) = both(&made, 8);
            let order: Vec<usize> = (0..made.len()).collect();
            assert_eq!(title.submitted, order);
            assert_eq!(ours.submitted, order);
            assert_eq!(title.began, order, "the title's threads take the tasks in order");
            let mut once = ours.began.clone();
            once.sort_unstable();
            assert_eq!(once, order, "each task is recorded once");
            moved += usize::from(ours.began != order);
        }
    }
    assert!(moved > 300, "the order of the starts does change: {moved} of 400");
}

#[test]
fn across_scene_changes_the_lists_are_submitted_in_the_titles_order() {
    // One title and one history through scenes of other phases, times and waits.
    let mut seed = 0x6A09_E667_F3BC_C909;
    let mut title = Title::new();
    let order = order_of(&mut title);
    let most = most_ahead(FEW, 8) as u32;
    let mut made = independent(RECORDED[0]);
    for frame in 0..60 {
        if frame % 6 == 0 {
            // A new scene: phases dropped, new ones (ids never seen), each time scaled, other waits.
            let list = RECORDED[(frame / 6) % 2];
            made.clear();
            for (id, us) in shuffled(list.to_vec(), &mut seed) {
                if rng(&mut seed).is_multiple_of(6) {
                    continue;
                }
                let id = if rng(&mut seed).is_multiple_of(8) { 100 + id } else { id };
                let us = (u64::from(us) * (25 + rng(&mut seed) % 200) / 100) as u32;
                made.push(Made { id, us: us.max(1), after: None });
            }
            for i in 1..made.len() {
                made[i].after = rng(&mut seed).is_multiple_of(4).then(|| (rng(&mut seed) % i as u64) as usize);
            }
        }
        let ours = run(&mut title, &made, 8, Some((&order, most)));
        let in_order: Vec<usize> = (0..made.len()).collect();
        assert_eq!(ours.submitted, in_order, "frame {frame}");
        let mut once = ours.began.clone();
        once.sort_unstable();
        assert_eq!(once, in_order, "frame {frame}: each task recorded once");
        assert_eq!(order.ahead.load(Ordering::Relaxed), 0);
        assert_eq!(order.asking.load(Ordering::Relaxed), 0);
        assert_eq!(order.building.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn every_task_is_recorded_whatever_waits_for_what() {
    // `run` fails when every thread waits with tasks left.
    let mut seed = 0x2545_F491_4F6C_DD1D;
    for _ in 0..1500 {
        let threads = 5 + (rng(&mut seed) % 4) as usize;
        let n = 2 + rng(&mut seed) % 70;
        let made: Vec<Made> = (0..n)
            .map(|i| Made {
                id: i as u32 + 1,
                us: if rng(&mut seed).is_multiple_of(3) { 3_000 + (rng(&mut seed) % 12_000) as u32 } else { 1 + (rng(&mut seed) % 2_000) as u32 },
                after: (i > 0 && rng(&mut seed).is_multiple_of(2)).then(|| (rng(&mut seed) % i) as usize),
            })
            .collect();
        both(&made, threads);
    }
}

#[test]
fn nothing_is_moved_past_the_batchs_end_or_in_a_ring_it_does_not_know() {
    let made = |us: &[u32]| us.iter().enumerate().map(|(i, &us)| Made { id: i as u32 + 1, us, after: None }).collect::<Vec<_>>();
    let mut title = Title::new();
    let order = order_of(&mut title);
    let long = made(&[10, 20, 9_000]);
    for (i, m) in long.iter().enumerate() {
        order.times.add(key(0x1000 + m.id as usize * 16, i as u32 + 1), m.us, NOTHING);
    }
    // The end between the head and the long one.
    title.queue(&long[..2], 0, 1);
    let end = title.ring.clone();
    title.queue(&long, 2, 1);
    title.ring[1..=3].copy_from_slice(&end[1..=3]);
    let ring = title.ring.clone();
    // SAFETY: the test's own memory.
    assert_eq!(unsafe { order.choose(4, || false, || false) }, Taken::default());
    assert_eq!(title.ring, ring);
    // The same tasks with no end between: the long one goes first, the
    // others keep their order; with the most ahead, none does.
    let mut title = Title::new();
    let mut order = order_of(&mut title);
    title.queue(&long, 7, 1);
    for m in &long {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING);
    }
    let ring = title.ring.clone();
    // SAFETY: as above.
    unsafe {
        assert_eq!(order.choose(0, || false, || false), Taken::default());
        assert_eq!(title.ring, ring);
        let taken = order.choose(4, || false, || false);
        assert_eq!(taken, Taken { ahead: true, ..Taken::default() });
        assert_eq!(title.ring[1..=4], [ring[3], ring[1], ring[2], 0]);
        assert_eq!(order.ahead.load(Ordering::Relaxed), 1);
        drop(order.until_done(taken));
        assert_eq!(order.ahead.load(Ordering::Relaxed), 0);
        // Numbers that do not go up, or an entry that is no record: as it is.
        title.ring.copy_from_slice(&ring[..]);
        title.tasks[1][5] = 0;
        assert_eq!(order.choose(4, || false, || false), Taken::default());
        title.ring[1] += 8;
        assert_eq!(order.choose(4, || false, || false), Taken::default());
        // Nothing in the ring.
        *title.count = 0;
        order.places = title.places();
        assert_eq!(order.choose(4, || false, || false), Taken::default());
    }
}

#[test]
fn a_task_expected_to_take_the_buffer_pass_is_counted_until_it_is_done() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, ASKED);
    }
    title.queue(&made, 0, 2);
    // Due: the head is taken, and the long one waits for it to ask.
    let (first, head) = title.take(Some(&order), 4, true).unwrap();
    assert_eq!((first, head), (0, Taken { asks: true, ..Taken::default() }));
    assert_eq!(order.asking.load(Ordering::Relaxed), 1);
    assert_eq!(order.counts[2].load(Ordering::Relaxed), 1);
    drop(order.until_done(head));
    assert_eq!(order.asking.load(Ordering::Relaxed), 0);
}

#[test]
fn a_long_phase_late_in_the_list_no_longer_ends_the_frame() {
    // The eight longest behind all others, in any order of both.
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    for list in RECORDED {
        for threads in [6, 7, 8] {
            for _ in 0..200 {
                let mut order = shuffled(list[8..].to_vec(), &mut seed);
                order.extend(shuffled(list[..8].to_vec(), &mut seed));
                let (title, ours) = both(&independent(&order), threads);
                assert!(ours.us < title.us, "{threads} threads: {} for {}: {order:?}", ours.us, title.us);
            }
        }
    }
}

#[test]
fn over_every_kind_of_order_the_frame_is_shorter_and_rarely_a_little_longer() {
    // The title's own order was not recorded, so any. No order of starts is
    // better than another for every list of tasks: where the title's
    // happens to start the long ones first, ours can end a little later.
    let mut seed = 0x2545_F491_4F6C_DD1D;
    for list in RECORDED {
        let (mut title_us, mut ours_us, mut later, mut most_later) = (0, 0, 0, 0);
        for _ in 0..1000 {
            let (title, ours) = both(&independent(&shuffled(list.to_vec(), &mut seed)), 8);
            title_us += u64::from(title.us);
            ours_us += u64::from(ours.us);
            later += usize::from(ours.us > title.us);
            most_later = most_later.max(ours.us.saturating_sub(title.us));
            assert!(ours.us <= title.us + title.us / 10, "{} for {}", ours.us, title.us);
        }
        println!(
            "8 threads, 1000 orders: {} us in the title's order, {} us long first, {later} longer (by {most_later} us at most)",
            title_us / 1000,
            ours_us / 1000
        );
        assert!(ours_us * 100 < title_us * 85, "{ours_us} for {title_us}");
        assert!(later <= 50, "{later} of 1000 orders end later");
    }
}
