//! The title's first-person view, which no control of its reaches
//! (`bogdy_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7.
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, the mode is kept at 2 from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the value found
//! there is put back. A short black cut, as when the title changes view.
//!
//! The title keeps a view of its own on foot and in a vehicle, and it can
//! take our 2 along: switched off in a car, the 2 left on foot was nobody's
//! to give back and the player stayed in first person (#283). So once the
//! option has been on in this run, a 2 found while it is off is ours too.
//! The hook: `apps/bogdy` `hooks.rs` `first_person`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
/// 0, the title's first view, until it had another one while the option was on.
static SAVED: AtomicU32 = AtomicU32::new(0);
/// The option has been on in this run.
static USED: AtomicBool = AtomicBool::new(false);

/// The option's value (`crate::settings`).
pub fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// At the entry of the title's camera selector: the view mode at `mode`
/// is made first person while the option is on, and the title's own again
/// once it is off.
///
/// # Safety
/// `mode` is the title's view mode, readable and writable, on the thread
/// that selects the camera.
pub unsafe fn selecting(mode: *mut u32) {
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    if on() {
        USED.store(true, Ordering::Relaxed);
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
                tracing::debug!(saved = now, "first person: view mode held at {FIRST_PERSON}");
            } else {
                // Held, and the title set a mode of its own since: that is
                // the one to give back.
                let saved = SAVED.swap(now, Ordering::Relaxed);
                if saved != now {
                    tracing::debug!(was = saved, now, "first person: the title changed its view mode while held");
                }
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) || (now == FIRST_PERSON && USED.load(Ordering::Relaxed)) {
        let saved = SAVED.load(Ordering::Relaxed);
        tracing::debug!(saved, "first person: view mode given back");
        // SAFETY: as above.
        unsafe { mode.write_unaligned(saved) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let mut mode = 1u32;
        // SAFETY: a u32 of the test's own.
        let mut select = || unsafe {
            selecting(&mut mode);
            mode
        };
        assert_eq!(select(), 1);
        set(true);
        assert_eq!(select(), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(), FIRST_PERSON);
        set(false);
        assert_eq!(select(), 1);
        assert_eq!(select(), 1);
        // The title changes its mode while held: that one is given back.
        set(true);
        assert_eq!(select(), FIRST_PERSON);
        let mut mode = 3u32;
        // SAFETY: a u32 of the test's own.
        let mut select = || unsafe {
            selecting(&mut mode);
            mode
        };
        assert_eq!(select(), FIRST_PERSON);
        set(false);
        assert_eq!(select(), 3);
        // Another view's slot (on foot, after switching off in a car) still
        // has the 2 written there: it is not the title's either (#283).
        let mut mode = FIRST_PERSON;
        // SAFETY: a u32 of the test's own.
        unsafe { selecting(&mut mode) };
        assert_eq!(mode, 3);
    }
}
