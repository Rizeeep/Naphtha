//! The engine's own keys: F9 counted once however it is seen ([`Once`]),
//! what a hot key changed said on screen ([`Changed`]), and which held keys
//! are the player using the keyboard ([`KeyUse`]).

use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::KeyState;
use crate::vehicle::AutoCenterMode;

pub(super) const F9: u8 = 0x78;

/// `a` is after `b` on the system's millisecond clock, which wraps.
fn after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

/// One key seen on two paths, each press counted once. Every time is of the
/// system's tick count, the clock of a window message's own time: a message
/// handled late still says when the key went down.
///
/// The poll reads the key's state, which some PCs never show it (#459); the
/// message arrives only while the window has the keyboard. Either may see a
/// press first, and only one of them may see it at all.
#[derive(Debug, Default)]
struct Once {
    polled_down: bool,
    /// When the poll last saw the key down.
    polled_until: Option<u32>,
    /// The last press a message counted: when it went down, and up.
    message: Option<(u32, Option<u32>)>,
}

impl Once {
    /// A poll this long after a message's key-up may still have read the
    /// press that ended; no finger presses again sooner.
    const LATE_READ_MS: u32 = 20;

    /// The key's state read at `now`: whether this is a press not counted yet.
    fn poll(&mut self, held: bool, now: u32) -> bool {
        let was_down = std::mem::replace(&mut self.polled_down, held);
        if !held {
            return false;
        }
        let before = self.polled_until.replace(now);
        !was_down
            && !self.message.is_some_and(|(down, up)| {
                before.is_none_or(|b| after(down, b)) && up.is_none_or(|up| !after(now, up.wrapping_add(Self::LATE_READ_MS)))
            })
    }

    /// A key-down message of time `at`, not a repeat.
    fn down(&mut self, at: u32) -> bool {
        // A press up to the last one the poll saw: that one, or one before it.
        if self.polled_until.is_some_and(|until| !after(at, until)) {
            return false;
        }
        // Held since the poll saw it go down.
        if self.polled_down {
            return false;
        }
        self.message = Some((at, None));
        true
    }

    /// The key-up, or the focus lost while it was down.
    fn up(&mut self, at: u32) {
        if let Some((_, up @ None)) = &mut self.message {
            *up = Some(at);
        }
    }
}

static F9_KEY: Mutex<Once> = Mutex::new(Once { polled_down: false, polled_until: None, message: None });

/// The poll's view of F9.
pub(super) fn f9_polled(held: bool) {
    // SAFETY: a plain query.
    let now = unsafe { GetTickCount() };
    let pressed = F9_KEY.lock().unwrap_or_else(PoisonError::into_inner).poll(held, now);
    if pressed {
        bogdy_gpu::overlay::perf::toggle();
    }
}

/// F9 in a window message, whether the mouse and keyboard bindings are on or not.
pub(super) fn f9_message(message: u32, wparam: usize, lparam: isize) {
    const REPEAT: isize = 1 << 30;
    // SAFETY: a plain query about the message this thread is handling.
    let at = || unsafe { wm::GetMessageTime() } as u32;
    let key = || F9_KEY.lock().unwrap_or_else(PoisonError::into_inner);
    let pressed = match message {
        wm::WM_KEYDOWN | wm::WM_SYSKEYDOWN if wparam == usize::from(F9) && lparam & REPEAT == 0 => key().down(at()),
        wm::WM_KEYUP | wm::WM_SYSKEYUP if wparam == usize::from(F9) => {
            key().up(at());
            false
        }
        wm::WM_KILLFOCUS => {
            key().up(at());
            false
        }
        _ => false,
    };
    if pressed {
        tracing::debug!("performance panel: F9 from the window message");
        bogdy_gpu::overlay::perf::toggle();
    }
}

/// What a hot key changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Changed {
    /// F5.
    OnFootKeys(bool),
    /// F7.
    FirstPerson(bool),
    /// F8.
    VehicleCamera(AutoCenterMode),
}

impl Changed {
    const fn message(self) -> (&'static str, &'static str) {
        match self {
            Changed::OnFootKeys(true) => ("note.on_foot_keys.on", "F5: on-foot keys in vehicles too"),
            Changed::OnFootKeys(false) => ("note.on_foot_keys.off", "F5: driving keys back in vehicles"),
            Changed::FirstPerson(true) => ("note.first_person.on", "F7: first-person view on"),
            Changed::FirstPerson(false) => ("note.first_person.off", "F7: first-person view off"),
            Changed::VehicleCamera(AutoCenterMode::Auto) => {
                ("note.vehicle_camera.auto", "F8: vehicle camera waits for the mouse, then centers")
            }
            Changed::VehicleCamera(AutoCenterMode::Off) => ("note.vehicle_camera.off", "F8: vehicle camera does not center"),
            Changed::VehicleCamera(AutoCenterMode::On) => ("note.vehicle_camera.on", "F8: vehicle camera always centers"),
        }
    }

    /// Says it on screen for a moment, in the overlay's language.
    pub(super) fn say(self) {
        let (key, english) = self.message();
        bogdy_gpu::overlay::note::show(bogdy_core::i18n::lookup(key).unwrap_or(english));
    }
}

/// Which held keys say that the player uses the keyboard. A key already down
/// while a pad was in use says nothing until it was let go: a remapper, a
/// pad's keyboard mode or a stuck key holds one for ever, and the icons went
/// to the keyboard's each time the pad was at rest (#218, #285).
#[derive(Debug, Default)]
pub(super) struct KeyUse {
    stale: [u64; 4],
    /// A held key that went down after the pad's last use.
    pub(super) fresh: Option<u8>,
}

impl KeyUse {
    /// The keys held at a poll, before the menu takes any, and whether a pad
    /// is pressed at it.
    pub(super) fn sample(&mut self, pad: bool, keys: &[KeyState]) {
        let place = |vk: u8| (usize::from(vk / 64), 1u64 << (vk % 64));
        let mut held = [0u64; 4];
        for key in keys {
            let (word, bit) = place(key.virtual_key);
            held[word] |= bit;
        }
        if pad {
            self.stale = held;
        } else {
            for (stale, held) in self.stale.iter_mut().zip(held) {
                *stale &= held;
            }
        }
        self.fresh = keys.iter().map(|key| key.virtual_key).find(|&vk| {
            let (word, bit) = place(vk);
            self.stale[word] & bit == 0
        });
    }

    pub(super) fn any_stale(&self) -> bool {
        self.stale != [0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `(what, time)` steps through one key and counts its presses.
    fn presses(steps: &[(&str, u32)]) -> usize {
        let mut key = Once::default();
        steps
            .iter()
            .filter(|&&(what, at)| match what {
                "poll down" => key.poll(true, at),
                "poll up" => key.poll(false, at),
                "down" => key.down(at),
                "up" => {
                    key.up(at);
                    false
                }
                _ => unreachable!("{what}"),
            })
            .count()
    }

    #[test]
    fn a_press_seen_on_both_paths_counts_once() {
        assert_eq!(presses(&[("poll down", 104), ("down", 100), ("poll down", 112), ("up", 150), ("poll up", 152)]), 1);
        assert_eq!(presses(&[("down", 100), ("poll down", 104), ("up", 150), ("poll up", 152)]), 1);
        // The poll read the key just before the window heard it go up.
        assert_eq!(presses(&[("down", 100), ("up", 108), ("poll down", 109), ("poll up", 117)]), 1);
        // The window was busy: its messages come after the whole press.
        assert_eq!(presses(&[("poll down", 104), ("poll down", 150), ("poll up", 158), ("down", 100), ("up", 151)]), 1);
    }

    #[test]
    fn a_press_seen_on_one_path_counts() {
        // #459: the poll never sees the key.
        assert_eq!(presses(&[("down", 100), ("up", 150), ("poll up", 160), ("down", 400), ("up", 450)]), 2);
        // The title's window hears nothing.
        assert_eq!(presses(&[("poll down", 100), ("poll up", 150), ("poll down", 400), ("poll up", 450)]), 2);
        // A tap between two polls, then a press both see.
        assert_eq!(presses(&[("down", 100), ("up", 103), ("poll up", 104), ("poll down", 304), ("down", 300)]), 2);
    }

    #[test]
    fn quick_presses_seen_on_both_paths_count_each() {
        let mut steps = Vec::new();
        for i in 0..5u32 {
            let t = (u32::MAX - 200).wrapping_add(i * 100); // Across the clock's wrap.
            let t = |after: u32| t.wrapping_add(after);
            if i % 2 == 0 {
                steps.extend([("poll down", t(8)), ("down", t(1)), ("up", t(40)), ("poll up", t(48))]);
            } else {
                steps.extend([("down", t(1)), ("poll down", t(8)), ("poll down", t(39)), ("up", t(40)), ("poll up", t(48))]);
            }
        }
        assert_eq!(presses(&steps), 5);
    }

    #[test]
    fn a_key_held_since_the_pad_was_used_is_not_the_keyboard_in_use() {
        let keys = |vks: &[u8]| vks.iter().map(|&vk| KeyState { virtual_key: vk, ..Default::default() }).collect::<Vec<_>>();
        let mut held = KeyUse::default();
        held.sample(true, &keys(&[0xE8]));
        held.sample(false, &keys(&[0xE8]));
        assert_eq!(held.fresh, None);
        assert!(held.any_stale());
        // A key the player presses counts beside it.
        held.sample(false, &keys(&[b'W', 0xE8]));
        assert_eq!(held.fresh, Some(b'W'));
        // Let go and pressed again, it is a key like any other.
        held.sample(false, &keys(&[]));
        assert!(!held.any_stale());
        held.sample(false, &keys(&[0xE8]));
        assert_eq!(held.fresh, Some(0xE8));
    }

    #[test]
    fn every_note_is_in_every_catalog_and_fits_a_small_screen() {
        let catalogs = [
            include_str!("../../../../../locales/en.json"),
            include_str!("../../../../../locales/es.json"),
            include_str!("../../../../../locales/fr.json"),
        ];
        for changed in [
            Changed::OnFootKeys(true),
            Changed::OnFootKeys(false),
            Changed::FirstPerson(true),
            Changed::FirstPerson(false),
            Changed::VehicleCamera(AutoCenterMode::Auto),
            Changed::VehicleCamera(AutoCenterMode::Off),
            Changed::VehicleCamera(AutoCenterMode::On),
        ] {
            let (key, english) = changed.message();
            for (i, catalog) in catalogs.iter().enumerate() {
                let line = catalog.lines().find(|l| l.contains(&format!("\"{key}\""))).unwrap_or_else(|| panic!("{key} missing"));
                let text = line.split('"').nth(3).unwrap();
                assert!(text.chars().count() <= 64, "{text}");
                assert!(i != 0 || text == english, "{key}: the English catalog says {text}");
            }
        }
    }
}
