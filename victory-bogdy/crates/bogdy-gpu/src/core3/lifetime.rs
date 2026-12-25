//! V3.0 (T8): lifetimes by fence, and the quarantine of what waits for a
//! title list kept open and never submitted (module comment of `crate::core3`).
//!
//! **The timeline** ([`Timeline`]): each object is kept with the number of
//! the last submission that may use it (its fence) and goes only once the
//! card has finished that submission: never before, whatever else happens.
//!
//! **The quarantine** ([`plan`]). V2.8's list fence (`crate::host`'s ledger)
//! keeps what is retired while a title list is open until that list is
//! submitted or discarded: right (#269's page fault was a heap freed under a
//! list submitted later), but a list kept open and never sent pins everything
//! retired after it, and the card's memory grows until the game is unplayable
//! (19-12: 9.6 -> 15.5 GB in 90 s). V2.8's last resort gives such a list up
//! and lets what waited for it go, which is #269 again if it is sent after
//! all. The quarantine frees the memory without freeing the objects:
//! 1. **Planned**, by the list fence's router, when the oldest list out has
//!    been out for more than [`QUARANTINE_AFTER`] submissions with something
//!    waiting: the cut is the number below which every list out is that old
//!    (so what waits under a number up to the cut waits for those stale lists
//!    alone, never for a list in use), and the card is to finish every
//!    submission started by then first (anything retired before may still be
//!    read by one of those).
//! 2. **Evicted** once the card has: what waits up to the cut and is a heap
//!    of the card is evicted (`ID3D12Device::Evict`): its memory may go to
//!    the PC's, its address and contents stay. A reference of ours keeps it.
//!    While the stale lists stay out, what is retired after the cut waits
//!    for them too: a higher cut is planned the same way and what lies
//!    between the two cuts is evicted and joins the rest (audit B/C 1), so a
//!    list that never closes never pins the card's memory again.
//! 3. If one of the stale lists is **submitted** after all, everything evicted
//!    is made resident again (`MakeResident`, which returns once it is) as
//!    soon as the list is on its way, before the submission's lock where the
//!    caller can ([`Quarantine::sending`], audit B/C 5; at the latest at that
//!    submission's start), before its lists run. If that fails even after the
//!    cache gave room, the list is not run (said and counted): what it names is
//!    there. If they are all discarded, nothing was ever needed.
//! 4. Once every stale list is closed, our references go to the [`Timeline`]
//!    behind the last submission started then: freed only after the card has
//!    finished it (the ledger's own reference is let go by its own rule).
//!
//! Pure bookkeeping here, generic over what is kept, so that it is tested
//! without a device; `crate::host` drives it with the device.

/// The submissions after which the oldest title list out, with something
/// waiting for it, is quarantined: about two seconds of play (V2.8's
/// "long open" report bound). `BOGDY_CORE_V3_QUARANTINE_AFTER` sets it.
pub(crate) const QUARANTINE_AFTER: u64 = 512;

/// Objects kept until the card has finished the submission that last may use
/// each one (its fence). Fences come in any order.
pub(crate) struct Timeline<T> {
    /// By fence, in order of arrival within one fence.
    queue: std::collections::BTreeMap<u64, Vec<T>>,
    len: usize,
}

impl<T> Default for Timeline<T> {
    fn default() -> Self {
        Self { queue: std::collections::BTreeMap::new(), len: 0 }
    }
}

impl<T> Timeline<T> {
    /// `object`, last used by submission `fence`.
    pub(crate) fn retire(&mut self, object: T, fence: u64) {
        self.queue.entry(fence).or_default().push(object);
        self.len += 1;
    }

    /// What may go with `finished` the last submission the card finished:
    /// every object whose fence is at or under it, lowest fence first.
    pub(crate) fn reap(&mut self, finished: u64) -> Vec<T> {
        let later = self.queue.split_off(&finished.saturating_add(1));
        let due = std::mem::replace(&mut self.queue, later);
        let out: Vec<T> = due.into_values().flatten().collect();
        self.len -= out.len();
        out
    }

    /// Objects kept.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// A title list out, as the quarantine sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Out {
    /// Its number in the ledger (in order of opening).
    pub(crate) number: u64,
    /// Its token (`crate::host`'s ledger).
    pub(crate) token: u64,
    /// Submissions started since it was opened.
    pub(crate) age: u64,
}

/// A quarantine decided ([`plan`]): what waits under a number up to `cut`
/// waits only for the `stale` lists (their tokens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) cut: u64,
    pub(crate) stale: Vec<u64>,
}

/// Whether to quarantine now, and what: with `lists` the title lists out,
/// `next` the next number to be handed out, `waiting` whether anything waits
/// for them, `after` the age (0: never). The cut is the lowest number of a
/// list out not older than `after` (none: the last number handed out), so
/// that what waits under a number up to it can wait only for lists older
/// than `after`; nothing if no list is that old.
pub(crate) fn plan(lists: &[Out], next: u64, waiting: bool, after: u64) -> Option<Plan> {
    plan_sparing(lists, next, waiting, after, &[])
}

/// [`plan`], with the lists of `sending` (on their way to a submission:
/// audit B/C 5, [`Quarantine::sending`]) counted young whatever their age.
fn plan_sparing(lists: &[Out], next: u64, waiting: bool, after: u64, sending: &[u64]) -> Option<Plan> {
    if after == 0 || !waiting {
        return None;
    }
    let young = lists.iter().filter(|l| l.age <= after || sending.contains(&l.token)).map(|l| l.number).min();
    // An object waits under the number that was next when it was retired: one
    // under `next` could have been retired after this look, so the cut is never
    // past `next - 1`.
    let cut = young.unwrap_or(next.saturating_sub(1)).min(next.saturating_sub(1));
    let stale: Vec<u64> = lists.iter().filter(|l| l.number < cut).map(|l| l.token).collect();
    // (Every list numbered under the cut is older than `after`: the cut is at
    // most the youngest's lowest number.)
    (!stale.is_empty()).then_some(Plan { cut, stale })
}

/// Where a quarantine is.
#[derive(Debug)]
pub(crate) enum Phase<P> {
    /// None.
    Idle,
    /// Planned: evicted once the card has finished submission `wait_for`.
    Planned { plan: Plan, wait_for: u64 },
    /// Evicted: our references to what was evicted, the stale lists still
    /// out, whether it was made resident again, the cut evicted up to, and
    /// (audit B/C 1) the next cut planned while the stale lists stay out, to
    /// be evicted once the card has finished its `wait_for`.
    Evicted { kept: Vec<P>, stale: Vec<u64>, resident: bool, cut: u64, more: Option<(Plan, u64)> },
}

/// Whether `plan`, made earlier, still holds with `lists` out now: every
/// stale list still out (one closed meanwhile: plan again) and none of them
/// on its way to a submission (`sending`, audit B/C 5), and (audit B/C 2)
/// no list out under its cut that it does not count stale: such a list is
/// one the plan's look missed, may be in use, and may name what the cut
/// takes, so the plan is given up rather than evicting under it.
fn holds(plan: &Plan, lists: &[Out], sending: &[u64]) -> bool {
    plan.stale.iter().all(|t| lists.iter().any(|l| l.token == *t) && !sending.contains(t))
        && lists.iter().all(|l| l.number >= plan.cut || plan.stale.contains(&l.token))
}

/// One quarantine at a time, and what it hands to the device: see
/// [`Quarantine::step`] and [`Quarantine::closed`].
pub(crate) struct Quarantine<P> {
    pub(crate) phase: Phase<P>,
    /// Our references once the quarantine ended, behind their fence.
    pub(crate) after: Timeline<P>,
    /// Quarantines planned, evicted, made resident again, and objects evicted.
    pub(crate) counts: [u64; 4],
    /// Bytes evicted since the start.
    pub(crate) bytes: u64,
    /// Audit B/C 5: tokens of title lists on their way to a submission
    /// ([`Quarantine::sending`]), until each is closed: never counted stale.
    pub(crate) sending: Vec<u64>,
}

impl<P> Default for Quarantine<P> {
    fn default() -> Self {
        Self { phase: Phase::Idle, after: Timeline::default(), counts: [0; 4], bytes: 0, sending: Vec::new() }
    }
}

/// What the device is to do after [`Quarantine::step`] or [`Quarantine::closed`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Nothing,
    /// Evict what waits under a number past `from` and up to `cut`
    /// (`crate::host` collects and evicts it, then calls
    /// [`Quarantine::evicted`]). `from` is 0 for a quarantine's first
    /// eviction, the cut evicted before for each one after it (audit B/C 1).
    Evict { from: u64, cut: u64 },
    /// Make everything evicted resident again, now, before the submission.
    MakeResident,
}

impl<P> Quarantine<P> {
    /// On the router, with `lists` out, `next`, `waiting`, `started` and
    /// `finished` submissions, and the age `after`.
    pub(crate) fn step(&mut self, lists: &[Out], next: u64, waiting: bool, started: u64, finished: u64, after: u64) -> Act {
        match &mut self.phase {
            Phase::Idle => {
                if let Some(plan) = plan_sparing(lists, next, waiting, after, &self.sending) {
                    self.counts[0] += 1;
                    self.phase = Phase::Planned { plan, wait_for: started };
                }
                Act::Nothing
            }
            Phase::Planned { plan, wait_for } => {
                // A stale list closed meanwhile: plan again from the start.
                if !holds(plan, lists, &self.sending) {
                    self.phase = Phase::Idle;
                    return Act::Nothing;
                }
                if finished >= *wait_for { Act::Evict { from: 0, cut: plan.cut } } else { Act::Nothing }
            }
            // Made resident for a stale list sent: nothing more is evicted
            // until every stale list is closed.
            Phase::Evicted { resident: true, .. } => Act::Nothing,
            // Audit B/C 1: the stale lists stay out and what is retired after
            // the cut waits for them too. A cut higher than the last is
            // planned, and once the card has finished what ran at that plan,
            // what waits between the two cuts is evicted and joins the rest.
            Phase::Evicted { cut, more, .. } => {
                match more {
                    None => {
                        if let Some(p) = plan_sparing(lists, next, waiting, after, &self.sending).filter(|p| p.cut > *cut) {
                            self.counts[0] += 1;
                            *more = Some((p, started));
                        }
                        Act::Nothing
                    }
                    Some((p, wait_for)) => {
                        if !holds(p, lists, &self.sending) {
                            *more = None;
                            return Act::Nothing;
                        }
                        if finished >= *wait_for { Act::Evict { from: *cut, cut: p.cut } } else { Act::Nothing }
                    }
                }
            }
        }
    }

    /// The objects evicted for the plan (our references, `bytes` in all):
    /// the quarantine's first eviction, or one more past its cut (audit B/C
    /// 1), merged with what is evicted already, its stale lists joined.
    pub(crate) fn evicted(&mut self, new: Vec<P>, bytes: u64) {
        match &mut self.phase {
            Phase::Planned { plan, .. } => {
                let (stale, cut) = (std::mem::take(&mut plan.stale), plan.cut);
                self.counts[1] += 1;
                self.counts[3] += new.len() as u64;
                self.bytes += bytes;
                self.phase = Phase::Evicted { kept: new, stale, resident: false, cut, more: None };
            }
            Phase::Evicted { kept, stale, cut, more, .. } => {
                let Some((p, _)) = more.take() else { return };
                self.counts[1] += 1;
                self.counts[3] += new.len() as u64;
                self.bytes += bytes;
                kept.extend(new);
                for t in p.stale {
                    if !stale.contains(&t) {
                        stale.push(t);
                    }
                }
                *cut = p.cut;
            }
            Phase::Idle => {}
        }
    }

    /// The list of `token` was closed (`sent`: submitted, else discarded),
    /// with `started` submissions started (the one carrying it counted).
    /// Whether a quarantine plan or eviction concerned it is answered by
    /// the act: make resident before a sent stale list runs.
    pub(crate) fn closed(&mut self, token: u64, sent: bool, started: u64) -> Act {
        if let Some(i) = self.sending.iter().position(|t| *t == token) {
            self.sending.swap_remove(i);
        }
        let mut act = Act::Nothing;
        match &mut self.phase {
            Phase::Idle => {}
            Phase::Planned { plan, .. } => {
                if plan.stale.contains(&token) {
                    // Nothing evicted yet: plan again later.
                    self.phase = Phase::Idle;
                }
            }
            Phase::Evicted { stale, resident, more, .. } => {
                // A list the next cut counted stale closed: that cut no longer holds.
                if more.as_ref().is_some_and(|(p, _)| p.stale.contains(&token)) {
                    *more = None;
                }
                let Some(i) = stale.iter().position(|t| *t == token) else { return Act::Nothing };
                stale.swap_remove(i);
                if sent && !*resident {
                    *resident = true;
                    self.counts[2] += 1;
                    act = Act::MakeResident;
                }
                if stale.is_empty() {
                    let Phase::Evicted { kept, .. } = std::mem::replace(&mut self.phase, Phase::Idle) else { unreachable!() };
                    for p in kept {
                        self.after.retire(p, started);
                    }
                }
            }
        }
        act
    }

    /// Audit B/C 5: the title lists of `tokens` are on their way to a
    /// submission (before its lock where the caller can). From now until
    /// each is closed none is counted stale: a plan counting one is given up
    /// (nothing evicted yet), a later cut counting one is dropped. If one of
    /// them is stale in an eviction not made resident, the act says to make
    /// everything resident now; the caller then tells
    /// [`Quarantine::made_resident`] whether that worked.
    pub(crate) fn sending(&mut self, tokens: &[u64]) -> Act {
        for &t in tokens {
            if t != 0 && !self.sending.contains(&t) {
                self.sending.push(t);
            }
        }
        match &mut self.phase {
            Phase::Idle => Act::Nothing,
            Phase::Planned { plan, .. } => {
                if plan.stale.iter().any(|t| tokens.contains(t)) {
                    self.phase = Phase::Idle;
                }
                Act::Nothing
            }
            Phase::Evicted { stale, resident, more, .. } => {
                if more.as_ref().is_some_and(|(p, _)| p.stale.iter().any(|t| tokens.contains(t))) {
                    *more = None;
                }
                if !*resident && stale.iter().any(|t| tokens.contains(t)) { Act::MakeResident } else { Act::Nothing }
            }
        }
    }

    /// Audit B/C 5: what [`Quarantine::sending`] asked was done (`ok`): the
    /// eviction is resident again. If not, it stays evicted, and the stale
    /// lists sent ([`Quarantine::stale_among`]) must not run.
    pub(crate) fn made_resident(&mut self, ok: bool) {
        if let Phase::Evicted { resident, .. } = &mut self.phase
            && ok
            && !*resident
        {
            *resident = true;
            self.counts[2] += 1;
        }
    }

    /// The stale lists of an eviction among `tokens`.
    pub(crate) fn stale_among(&self, tokens: &[u64]) -> Vec<u64> {
        match &self.phase {
            Phase::Evicted { stale, .. } => tokens.iter().copied().filter(|t| stale.contains(t)).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether a closed list must be told to [`Quarantine::closed`]: a
    /// quarantine is planned or evicted, or a list is on its way to a
    /// submission (cheap check before the lock).
    pub(crate) fn watching(&self) -> bool {
        !matches!(self.phase, Phase::Idle) || !self.sending.is_empty()
    }

    /// Our references whose fence has passed, to be let go.
    pub(crate) fn reap(&mut self, finished: u64) -> Vec<P> {
        self.after.reap(finished)
    }

    /// Objects evicted now (in a quarantine not ended).
    pub(crate) fn evicted_now(&self) -> usize {
        match &self.phase {
            Phase::Evicted { kept, .. } => kept.len(),
            _ => 0,
        }
    }
}

/// Bounded history of the last submissions' numbers, for tests that drive a
/// card finishing out of step with the submissions.
#[cfg(test)]
struct Card {
    started: u64,
    finished: u64,
    in_flight: std::collections::VecDeque<u64>,
}

#[cfg(test)]
impl Card {
    fn new() -> Self {
        Card { started: 0, finished: 0, in_flight: std::collections::VecDeque::new() }
    }
    fn submit(&mut self) -> u64 {
        self.started += 1;
        self.in_flight.push_back(self.started);
        self.started
    }
    fn finish_one(&mut self) {
        if let Some(n) = self.in_flight.pop_front() {
            self.finished = n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// An object that records whether it was freed, and when (the card's
    /// finished count at that moment must be past its last use).
    struct Obj {
        last_use: u64,
        freed_at: Rc<RefCell<Vec<(u64, u64)>>>,
        card_finished: Rc<RefCell<u64>>,
    }
    impl Drop for Obj {
        fn drop(&mut self) {
            self.freed_at.borrow_mut().push((self.last_use, *self.card_finished.borrow()));
        }
    }

    #[test]
    fn should_never_free_an_object_before_the_card_finished_its_last_use() {
        let freed = Rc::new(RefCell::new(Vec::new()));
        let fin = Rc::new(RefCell::new(0u64));
        let mut card = Card::new();
        let mut t = Timeline::default();
        // Objects used by submissions 1..=40, retired out of order.
        for _ in 0..40 {
            card.submit();
        }
        for last_use in (1..=40u64).rev() {
            t.retire(Obj { last_use, freed_at: freed.clone(), card_finished: fin.clone() }, last_use);
        }
        while t.len() > 0 {
            card.finish_one();
            *fin.borrow_mut() = card.finished;
            drop(t.reap(card.finished));
        }
        let freed = freed.borrow();
        assert_eq!(freed.len(), 40);
        assert!(freed.iter().all(|&(last_use, finished)| finished >= last_use), "{freed:?}");
    }

    #[test]
    fn should_keep_everything_while_the_card_finishes_nothing() {
        let mut t = Timeline::default();
        t.retire("a", 5);
        t.retire("b", 6);
        assert!(t.reap(4).is_empty());
        assert_eq!(t.reap(5), vec!["a"]);
        assert_eq!(t.reap(100), vec!["b"]);
        assert!(t.is_empty());
    }

    fn out(number: u64, age: u64) -> Out {
        Out { number, token: number << 4, age }
    }

    #[test]
    fn should_not_plan_while_every_list_is_young_or_nothing_waits() {
        assert_eq!(plan(&[out(5, 10), out(6, 3)], 7, true, QUARANTINE_AFTER), None);
        assert_eq!(plan(&[out(5, 10_000)], 7, false, QUARANTINE_AFTER), None);
        assert_eq!(plan(&[out(5, 10_000)], 7, true, 0), None);
    }

    /// The run of 19-12: list 5 out from the start and never back, hundreds
    /// of lists opened and sent every frame after it.
    #[test]
    fn should_cut_below_the_youngest_lists_so_lists_in_use_are_never_stale() {
        let lists = [out(5, 20_000), out(9_000, 2), out(9_001, 1)];
        let p = plan(&lists, 9_002, true, QUARANTINE_AFTER).expect("a plan");
        assert_eq!(p.cut, 9_000);
        assert_eq!(p.stale, vec![5 << 4]);
    }

    #[test]
    fn should_cut_below_the_next_number_with_only_stale_lists_out() {
        let p = plan(&[out(5, 20_000)], 40, true, QUARANTINE_AFTER).expect("a plan");
        assert_eq!(p.cut, 39);
    }

    /// Never-submitted list: everything evicted only after the card finished
    /// what was running at the plan, nothing made resident since it is never
    /// sent, our references freed behind the submission at its discard.
    #[test]
    fn should_evict_only_after_the_card_finished_and_free_only_after_the_discard() {
        let mut q: Quarantine<&str> = Quarantine::default();
        let lists = [out(5, 20_000), out(9_000, 1)];
        assert_eq!(q.step(&lists, 9_001, true, 700, 690, QUARANTINE_AFTER), Act::Nothing);
        // The card has not finished submission 700 yet.
        assert_eq!(q.step(&lists, 9_001, true, 705, 699, QUARANTINE_AFTER), Act::Nothing);
        assert_eq!(q.step(&lists, 9_001, true, 706, 700, QUARANTINE_AFTER), Act::Evict { from: 0, cut: 9_000 });
        q.evicted(vec!["heap a", "heap b"], 256 << 20);
        assert_eq!(q.evicted_now(), 2);
        // Other lists come and go: nothing.
        assert_eq!(q.closed(9_000 << 4, true, 707), Act::Nothing);
        // Never sent: discarded at last.
        assert_eq!(q.closed(5 << 4, false, 800), Act::Nothing);
        assert!(!q.watching());
        assert!(q.reap(799).is_empty(), "not before the submission started at the discard has finished");
        assert_eq!(q.reap(800), vec!["heap a", "heap b"]);
        assert_eq!(q.counts, [1, 1, 0, 2]);
    }

    /// The stale list is sent after all: made resident again once, before it
    /// runs (the act at its submission), and still freed only behind it.
    #[test]
    fn should_make_everything_resident_before_a_stale_list_sent_after_all() {
        let mut q: Quarantine<u32> = Quarantine::default();
        let lists = [out(5, 20_000), out(6, 20_000), out(9_000, 1)];
        q.step(&lists, 9_001, true, 10, 10, QUARANTINE_AFTER);
        assert_eq!(q.step(&lists, 9_001, true, 11, 10, QUARANTINE_AFTER), Act::Evict { from: 0, cut: 9_000 });
        q.evicted(vec![1, 2, 3], 3 << 20);
        assert_eq!(q.closed(5 << 4, true, 50), Act::MakeResident);
        // Already resident: the second stale list sent needs nothing more.
        assert_eq!(q.closed(6 << 4, true, 51), Act::Nothing);
        assert!(q.reap(50).is_empty());
        assert_eq!(q.reap(51), vec![1, 2, 3]);
        assert_eq!(q.counts[2], 1);
    }

    #[test]
    fn should_drop_a_plan_whose_stale_list_closed_before_the_eviction() {
        let mut q: Quarantine<u32> = Quarantine::default();
        let lists = [out(5, 20_000), out(9_000, 1)];
        q.step(&lists, 9_001, true, 10, 5, QUARANTINE_AFTER);
        assert_eq!(q.closed(5 << 4, true, 11), Act::Nothing);
        assert!(!q.watching());
        // Or found gone at the router's next look.
        q.step(&lists, 9_001, true, 12, 5, QUARANTINE_AFTER);
        assert_eq!(q.step(&[out(9_000, 1)], 9_001, true, 13, 13, QUARANTINE_AFTER), Act::Nothing);
        assert!(!q.watching());
    }

    /// Audit B/C 5: a stale list on its way to a submission is made resident
    /// then, before the submission's lock; once it is, the act at the
    /// submission's start asks nothing more, and freeing still waits for it.
    #[test]
    fn should_make_resident_when_a_stale_list_is_on_its_way_not_at_its_submission() {
        let mut q: Quarantine<u32> = Quarantine::default();
        let lists = [out(5, 20_000), out(9_000, 1)];
        q.step(&lists, 9_001, true, 10, 10, QUARANTINE_AFTER);
        q.step(&lists, 9_001, true, 11, 11, QUARANTINE_AFTER);
        q.evicted(vec![1, 2], 2);
        assert_eq!(q.sending(&[9_000 << 4]), Act::Nothing, "not a stale list");
        assert_eq!(q.sending(&[9_000 << 4, 5 << 4]), Act::MakeResident);
        q.made_resident(true);
        assert_eq!(q.counts[2], 1);
        assert_eq!(q.closed(5 << 4, true, 40), Act::Nothing, "resident already");
        assert_eq!(q.reap(40), vec![1, 2]);
        assert_eq!(q.closed(9_000 << 4, true, 41), Act::Nothing);
        assert!(!q.watching(), "nothing on its way any more");
    }

    /// Audit B/C 5: making resident failed: the eviction stays as it was, the
    /// stale lists sent are named (the caller does not run them), and their
    /// discard frees everything behind its submission.
    #[test]
    fn should_name_the_stale_lists_not_to_run_when_making_resident_fails() {
        let mut q: Quarantine<u32> = Quarantine::default();
        let lists = [out(5, 20_000), out(9_000, 1)];
        q.step(&lists, 9_001, true, 10, 10, QUARANTINE_AFTER);
        q.step(&lists, 9_001, true, 11, 11, QUARANTINE_AFTER);
        q.evicted(vec![7], 1);
        assert_eq!(q.sending(&[5 << 4, 9_000 << 4]), Act::MakeResident);
        q.made_resident(false);
        assert_eq!(q.counts[2], 0);
        assert_eq!(q.stale_among(&[5 << 4, 9_000 << 4]), vec![5 << 4]);
        // Asked again (another submission carrying it): still to be made resident.
        assert_eq!(q.sending(&[5 << 4]), Act::MakeResident);
        q.made_resident(false);
        // The caller skips it and discards its number.
        assert_eq!(q.closed(5 << 4, false, 50), Act::Nothing);
        assert_eq!(q.reap(50), vec![7]);
    }

    /// Audit B/C 5: a list on its way is never counted stale: a plan counting
    /// it is given up, no new plan counts it, and a later cut counting it is
    /// dropped, all before anything is evicted for it.
    #[test]
    fn should_never_count_a_list_on_its_way_stale() {
        let mut q: Quarantine<u32> = Quarantine::default();
        let lists = [out(5, 20_000), out(9_000, 1)];
        q.step(&lists, 9_001, true, 10, 5, QUARANTINE_AFTER);
        assert_eq!(q.sending(&[5 << 4]), Act::Nothing);
        assert!(q.watching(), "a list on its way is watched");
        assert_eq!(q.step(&lists, 9_001, true, 11, 11, QUARANTINE_AFTER), Act::Nothing, "the plan was given up");
        assert_eq!(q.step(&lists, 9_001, true, 12, 12, QUARANTINE_AFTER), Act::Nothing, "and no plan counts it");
        assert_eq!(q.closed(5 << 4, true, 13), Act::Nothing);
        assert!(!q.watching());
        // A later cut counting a list on its way.
        let mut q: Quarantine<u32> = Quarantine::default();
        q.step(&lists, 9_001, true, 10, 10, QUARANTINE_AFTER);
        q.step(&lists, 9_001, true, 11, 11, QUARANTINE_AFTER);
        q.evicted(vec![1], 1);
        let later = [out(5, 20_000), out(9_000, 10_000), out(12_000, 1)];
        q.step(&later, 12_001, true, 20, 15, QUARANTINE_AFTER);
        assert_eq!(q.sending(&[9_000 << 4]), Act::Nothing);
        assert_eq!(q.step(&later, 12_001, true, 21, 21, QUARANTINE_AFTER), Act::Nothing, "the later cut was dropped");
        assert_eq!(q.step(&later, 12_001, true, 22, 22, QUARANTINE_AFTER), Act::Nothing, "and not planned again");
        assert_eq!(q.evicted_now(), 1);
    }

    /// Audit B/C 2: a list out under the plan's cut that the plan does not
    /// count stale (one its look missed, maybe in use) gives the plan up
    /// before anything is evicted; so does it for a later cut.
    #[test]
    fn should_give_up_a_plan_when_a_list_under_its_cut_is_not_stale() {
        let mut q: Quarantine<u32> = Quarantine::default();
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 10, 5, QUARANTINE_AFTER);
        let missed = [out(5, 20_000), out(8_000, 3), out(9_000, 1)];
        assert_eq!(q.step(&missed, 9_001, true, 11, 11, QUARANTINE_AFTER), Act::Nothing);
        assert!(!q.watching(), "the plan is given up, nothing evicted");
        // A later cut, the same.
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 20, 20, QUARANTINE_AFTER);
        assert_eq!(q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 21, 21, QUARANTINE_AFTER), Act::Evict { from: 0, cut: 9_000 });
        q.evicted(vec![1], 1);
        q.step(&[out(5, 20_000), out(12_000, 1)], 12_001, true, 30, 25, QUARANTINE_AFTER);
        let missed = [out(5, 20_000), out(11_000, 2), out(12_000, 1)];
        assert_eq!(q.step(&missed, 12_001, true, 31, 31, QUARANTINE_AFTER), Act::Nothing);
        assert_eq!(q.evicted_now(), 1, "nothing more evicted");
    }

    /// Audit B/C 1, the run of 19-12: the stale list never closes. After the
    /// first eviction, what is retired later (past the cut) waits for it too;
    /// each later cut is higher than the one before, evicts only what lies
    /// between the two, once the card has finished what ran at its plan, and
    /// joins what is evicted already.
    #[test]
    fn should_keep_evicting_the_new_tail_while_a_stale_list_stays_open() {
        let mut q: Quarantine<&str> = Quarantine::default();
        let stale = out(5, 20_000);
        q.step(&[stale, out(9_000, 1)], 9_001, true, 100, 100, QUARANTINE_AFTER);
        assert_eq!(q.step(&[stale, out(9_000, 1)], 9_001, true, 101, 100, QUARANTINE_AFTER), Act::Evict { from: 0, cut: 9_000 });
        q.evicted(vec!["first"], 1 << 20);
        // Lists come and go; the youngest out is 12_000 now: a higher cut is planned.
        let later = [stale, out(12_000, 1)];
        assert_eq!(q.step(&later, 12_001, true, 900, 850, QUARANTINE_AFTER), Act::Nothing);
        // Not before the card has finished submission 900.
        assert_eq!(q.step(&later, 12_001, true, 905, 899, QUARANTINE_AFTER), Act::Nothing);
        assert_eq!(q.step(&later, 12_001, true, 906, 900, QUARANTINE_AFTER), Act::Evict { from: 9_000, cut: 12_000 });
        q.evicted(vec!["second a", "second b"], 2 << 20);
        assert_eq!(q.evicted_now(), 3);
        // A third round, from the new cut.
        let latest = [stale, out(15_000, 1)];
        q.step(&latest, 15_001, true, 2_000, 1_990, QUARANTINE_AFTER);
        assert_eq!(q.step(&latest, 15_001, true, 2_001, 2_000, QUARANTINE_AFTER), Act::Evict { from: 12_000, cut: 15_000 });
        q.evicted(vec!["third"], 1 << 20);
        assert_eq!(q.counts, [3, 3, 0, 4]);
        assert_eq!(q.bytes, 4 << 20);
        // The cut does not move: nothing more planned.
        assert_eq!(q.step(&latest, 15_001, true, 2_100, 2_100, QUARANTINE_AFTER), Act::Nothing);
        assert_eq!(q.step(&latest, 15_001, true, 2_101, 2_101, QUARANTINE_AFTER), Act::Nothing);
        // Discarded at last: everything evicted goes behind that submission.
        assert_eq!(q.closed(5 << 4, false, 3_000), Act::Nothing);
        assert!(!q.watching());
        assert_eq!(q.reap(3_000), vec!["first", "second a", "second b", "third"]);
    }

    /// Audit B/C 1: a later cut counts stale lists that grew old after the
    /// first eviction; they join the stale ones, so everything evicted is
    /// freed only once every one of them is closed, and made resident if any
    /// of them is sent.
    #[test]
    fn should_join_the_stale_lists_of_a_later_cut() {
        let mut q: Quarantine<u32> = Quarantine::default();
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 10, 10, QUARANTINE_AFTER);
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 11, 11, QUARANTINE_AFTER);
        q.evicted(vec![1], 1);
        // List 9_000 is now stale too.
        let later = [out(5, 20_000), out(9_000, 10_000), out(12_000, 1)];
        q.step(&later, 12_001, true, 20, 20, QUARANTINE_AFTER);
        assert_eq!(q.step(&later, 12_001, true, 21, 21, QUARANTINE_AFTER), Act::Evict { from: 9_000, cut: 12_000 });
        q.evicted(vec![2], 1);
        assert_eq!(q.closed(5 << 4, false, 30), Act::Nothing);
        assert!(q.watching(), "list 9_000 is still out");
        assert_eq!(q.closed(9_000 << 4, true, 31), Act::MakeResident);
        assert!(!q.watching());
        assert_eq!(q.reap(31), vec![1, 2]);
    }

    /// Audit B/C 1: a later cut whose newly stale list closes before its
    /// eviction is dropped; what is evicted already stays as it was.
    #[test]
    fn should_drop_a_later_cut_whose_list_closed_before_its_eviction() {
        let mut q: Quarantine<u32> = Quarantine::default();
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 10, 10, QUARANTINE_AFTER);
        q.step(&[out(5, 20_000), out(9_000, 1)], 9_001, true, 11, 11, QUARANTINE_AFTER);
        q.evicted(vec![1], 1);
        let later = [out(5, 20_000), out(9_000, 10_000), out(12_000, 1)];
        q.step(&later, 12_001, true, 20, 15, QUARANTINE_AFTER);
        assert_eq!(q.closed(9_000 << 4, true, 21), Act::Nothing, "not evicted for it yet");
        assert_eq!(q.step(&[out(5, 20_000), out(12_000, 1)], 12_001, true, 22, 22, QUARANTINE_AFTER), Act::Nothing);
        assert_eq!(q.evicted_now(), 1);
        assert!(q.watching());
    }
}
