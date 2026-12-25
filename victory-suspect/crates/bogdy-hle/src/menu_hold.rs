//! Bogdy Menu's hold on the input (`logs/bogdy-menu-plan.md`, the engine
//! handshake). Bogdy Menu, an ASI loaded into the program, calls the
//! program's export `bogdy_menu_hold(mask)` when it opens or navigates, and
//! with 0 when it closes. The mask is in XInput's button bits (d-pad
//! 0x000F, A 0x1000, B 0x2000, RB 0x0200), plus [`KEYBOARD`] for the
//! keyboard's navigation keys. While a mask is set the title gets those pad
//! buttons as released and, with [`KEYBOARD`], no arrow, Enter, Escape or
//! Backspace key; and the layer's own F1 menu does not open
//! (`modules::gameinput`).
//!
//! `SUSPECT_MENU_HOLD=0` ignores every hold (the menu then drives the title
//! as a plain menu does).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// XInput's d-pad: up, down, left, right.
pub const XINPUT_DPAD: u32 = 0x000F;
pub const XINPUT_DPAD_UP: u32 = 0x0001;
pub const XINPUT_DPAD_DOWN: u32 = 0x0002;
pub const XINPUT_DPAD_LEFT: u32 = 0x0004;
pub const XINPUT_DPAD_RIGHT: u32 = 0x0008;
pub const XINPUT_LEFT_SHOULDER: u32 = 0x0100;
pub const XINPUT_RIGHT_SHOULDER: u32 = 0x0200;
pub const XINPUT_A: u32 = 0x1000;
pub const XINPUT_B: u32 = 0x2000;
/// The keyboard's navigation keys are in use by the menu.
pub const KEYBOARD: u32 = 0x8000_0000;

/// The keys hidden from the title under [`KEYBOARD`]: the arrows, Enter,
/// Escape, Backspace (virtual keys).
pub const NAV_KEYS: [u8; 7] = [0x25, 0x26, 0x27, 0x28, 0x0D, 0x1B, 0x08];

static HOLD: AtomicU32 = AtomicU32::new(0);

/// Whether holds are honoured: not with `SUSPECT_MENU_HOLD=0`.
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| allowed(std::env::var("SUSPECT_MENU_HOLD").ok().as_deref()))
}

/// The switch's reading: anything but `0`, `off` or `false` allows holds.
fn allowed(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some(v) if v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false"))
}

/// Bogdy Menu's call: the buttons and keys it takes from now on (0: none).
pub fn set(mask: u32) {
    let previous = HOLD.swap(mask, Ordering::AcqRel);
    if previous != mask {
        tracing::debug!("bogdy menu hold {mask:#010x}");
    }
}

/// The hold in force: the last mask set, or 0 when holds are switched off.
pub fn current() -> u32 {
    if enabled() { HOLD.load(Ordering::Acquire) } else { 0 }
}

/// Whether anything is held (the layer's F1 menu then stays shut).
pub fn active() -> bool {
    current() != 0
}

/// The pad buttons, in the GameInput bits of `modules::gameinput`, that an
/// XInput `mask` names. `bits` maps each XInput bit to its GameInput bit.
pub fn pad_bits(mask: u32, bits: &[(u32, u32)]) -> u32 {
    bits.iter()
        .filter(|(xinput, _)| mask & xinput != 0)
        .fold(0, |all, (_, gameinput)| all | gameinput)
}

/// Whether the title is not to see key `vk` under `mask`.
pub fn hides_key(mask: u32, vk: u8) -> bool {
    mask & KEYBOARD != 0 && NAV_KEYS.contains(&vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    // GameInput-like bits, distinct from XInput's, to see the mapping.
    const MAP: [(u32, u32); 7] = [
        (XINPUT_DPAD_UP, 0x40),
        (XINPUT_DPAD_DOWN, 0x80),
        (XINPUT_DPAD_LEFT, 0x100),
        (XINPUT_DPAD_RIGHT, 0x200),
        (XINPUT_A, 0x4),
        (XINPUT_B, 0x8),
        (XINPUT_RIGHT_SHOULDER, 0x800),
    ];

    #[test]
    fn should_map_nothing_when_mask_is_zero() {
        assert_eq!(pad_bits(0, &MAP), 0);
    }

    #[test]
    fn should_map_dpad_to_all_four_directions() {
        assert_eq!(pad_bits(XINPUT_DPAD, &MAP), 0x40 | 0x80 | 0x100 | 0x200);
    }

    #[test]
    fn should_map_a_b_rb() {
        assert_eq!(pad_bits(XINPUT_A | XINPUT_B | XINPUT_RIGHT_SHOULDER, &MAP), 0x4 | 0x8 | 0x800);
    }

    #[test]
    fn should_ignore_keyboard_bit_and_unknown_bits_for_pads() {
        assert_eq!(pad_bits(KEYBOARD | 0x0010 | 0x4000, &MAP), 0);
    }

    #[test]
    fn should_hide_nav_keys_only_with_keyboard_bit() {
        for vk in NAV_KEYS {
            assert!(hides_key(KEYBOARD, vk));
            assert!(!hides_key(XINPUT_DPAD | XINPUT_A, vk));
        }
    }

    #[test]
    fn should_not_hide_other_keys() {
        for vk in [0x70u8, b'W', b'A', 0x20, 0x09] {
            assert!(!hides_key(KEYBOARD | XINPUT_DPAD, vk));
        }
    }

    #[test]
    fn should_allow_holds_unless_switched_off() {
        assert!(allowed(None));
        assert!(allowed(Some("1")));
        assert!(allowed(Some("")));
        assert!(!allowed(Some("0")));
        assert!(!allowed(Some(" off ")));
        assert!(!allowed(Some("FALSE")));
    }
}
