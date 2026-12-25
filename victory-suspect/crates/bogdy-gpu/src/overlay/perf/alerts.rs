//! The monitor's warnings. One comes up only after its cause has lasted, and
//! stays a while after it has gone, so that a figure on the edge of its line
//! does not make it blink. The state is the monitor thread's own.

use std::time::{Duration, Instant};

/// What can be warned about, the most serious first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The card's memory near its budget; with the share, in percent.
    Budget(u8),
    /// The card holds its clocks back for its temperature.
    Heat,
    /// The upscaler the player chose is not there: the title's own runs.
    NoUpscaler(&'static str),
    /// The system reports no budget for the card's memory.
    NoBudget,
    /// Shaders are being compiled.
    Shaders(u64),
}

impl Kind {
    fn slot(self) -> usize {
        match self {
            Kind::Budget(_) => 0,
            Kind::Heat => 1,
            Kind::NoUpscaler(_) => 2,
            Kind::NoBudget => 3,
            Kind::Shaders(_) => 4,
        }
    }

    /// Whether it is an error's colour, not a warning's.
    pub(super) fn serious(self) -> bool {
        matches!(self, Kind::Budget(pct) if pct >= 95)
    }

    /// What is said, and what can be done about it.
    pub(super) fn text(self) -> (String, &'static str) {
        use bogdy_core::i18n::{format, text};
        match self {
            Kind::Budget(pct) => (format("alert.budget", &[&pct]), text("alert.budget.do")),
            Kind::Heat => (text("alert.heat").to_owned(), text("alert.heat.do")),
            Kind::NoUpscaler(name) => (format("alert.upscaler", &[&name]), text("alert.upscaler.do")),
            Kind::NoBudget => (text("alert.no_budget").to_owned(), text("alert.no_budget.do")),
            Kind::Shaders(n) => (format("alert.shaders", &[&n]), text("alert.shaders.do")),
        }
    }
}

/// From this share of the budget on.
const BUDGET_FROM: u8 = 90;
/// A cause lasts this long before it is said,
const AFTER: Duration = Duration::from_secs(2);
/// and is said at least this long after it was last there.
const STAYS: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    since: Option<Instant>,
    seen: Option<(Instant, Kind)>,
    shown: bool,
}

#[derive(Debug, Default)]
pub(super) struct Alerts {
    slots: [Slot; 5],
}

/// The causes there now.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Causes {
    /// The card's memory used and its budget; `None`: no budget is reported.
    pub(super) vram: Option<(u64, u64)>,
    /// The game has presented (before, nothing is warned about).
    pub(super) playing: bool,
    pub(super) heat: bool,
    pub(super) no_upscaler: Option<&'static str>,
    pub(super) waiting: u64,
}

impl Causes {
    fn list(self) -> [Option<Kind>; 5] {
        if !self.playing {
            return [None; 5];
        }
        let pct = self.vram.map(|(used, budget)| crate::vramzones::percent(used, budget));
        [
            pct.filter(|&p| p >= BUDGET_FROM).map(Kind::Budget),
            self.heat.then_some(Kind::Heat),
            self.no_upscaler.map(Kind::NoUpscaler),
            self.vram.is_none().then_some(Kind::NoBudget),
            (self.waiting > 0).then_some(Kind::Shaders(self.waiting)),
        ]
    }
}

impl Alerts {
    /// What to show at `now`, the most serious first.
    pub(super) fn step(&mut self, causes: Causes, now: Instant) -> Vec<Kind> {
        for (slot, cause) in self.slots.iter_mut().zip(causes.list()) {
            match cause {
                Some(kind) => {
                    debug_assert!(kind.slot() < 5);
                    let since = *slot.since.get_or_insert(now);
                    slot.seen = Some((now, kind));
                    slot.shown |= now.duration_since(since) >= AFTER;
                }
                None => {
                    slot.since = None;
                    if slot.seen.is_none_or(|(at, _)| now.duration_since(at) >= STAYS) {
                        *slot = Slot::default();
                    }
                }
            }
        }
        self.slots.iter().filter(|s| s.shown).filter_map(|s| s.seen.map(|(_, kind)| kind)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pct: u64) -> Causes {
        Causes { vram: Some((pct, 100)), playing: true, ..Causes::default() }
    }

    #[test]
    fn should_say_a_cause_once_it_lasts_and_let_it_go_late() {
        let t = Instant::now();
        let s = |n: u64| t + Duration::from_millis(n);
        let mut a = Alerts::default();
        assert!(a.step(at(94), s(0)).is_empty());
        assert!(a.step(at(94), s(1900)).is_empty());
        assert_eq!(a.step(at(94), s(2000)), [Kind::Budget(94)]);
        // Gone for a moment: it stays, with its last figure.
        assert_eq!(a.step(at(80), s(2250)), [Kind::Budget(94)]);
        assert_eq!(a.step(at(91), s(2500)), [Kind::Budget(91)]);
        assert_eq!(a.step(at(80), s(6000)), [Kind::Budget(91)]);
        assert!(a.step(at(80), s(6600)).is_empty());
        // A spike is nothing to say.
        assert!(a.step(at(99), s(7000)).is_empty());
        assert!(a.step(at(60), s(7250)).is_empty());
        assert!(a.step(at(99), s(9100)).is_empty());
    }

    /// Simulated: no budget, the card too hot, DLSS chosen without its files and shaders queued.
    #[test]
    fn should_say_every_cause_that_lasts() {
        let t = Instant::now();
        let causes = Causes { vram: None, playing: true, heat: true, no_upscaler: Some("DLSS"), waiting: 12 };
        let mut a = Alerts::default();
        a.step(causes, t);
        assert_eq!(a.step(causes, t + AFTER), [Kind::Heat, Kind::NoUpscaler("DLSS"), Kind::NoBudget, Kind::Shaders(12)]);
        for kind in [Kind::Budget(94), Kind::Heat, Kind::NoUpscaler("DLSS"), Kind::NoBudget, Kind::Shaders(3)] {
            let (what, to_do) = kind.text();
            assert!(!what.contains("alert.") && !to_do.contains("alert."), "{what}");
        }
        assert!(Kind::Budget(95).serious() && !Kind::Budget(94).serious());
    }

    #[test]
    fn should_warn_of_nothing_before_the_game_presents() {
        let t = Instant::now();
        let mut a = Alerts::default();
        a.step(Causes::default(), t);
        assert!(a.step(Causes::default(), t + AFTER * 4).is_empty());
    }
}
