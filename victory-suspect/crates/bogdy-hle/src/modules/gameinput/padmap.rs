//! VIctory Bogdy's gamepad button remaps (`VICTORY_PAD_<BUTTON>`, every
//! button; ported from V2.1): what the title gets when a host pad's button
//! is pressed. Applied to the joined host pad at each poll, after the menu
//! over the game has read it (the menu always reads the buttons as they
//! are).
//!
//! Each button's target, first found of:
//! - `VICTORY_PAD_<BUTTON>` through [`bogdy_core::switches::var`]: the
//!   environment, else the settings file / F10 Controller page
//!   (`pad_<button>`),
//! - (V2.1 also read `controls.ini`; this build has no such reader),
//! - the button itself (the default: no remap).
//!
//! `VICTORY_PAD_REMAP=0` turns every remap off. Values are button names
//! ([`parse_button`]); a value that is none is reported once and skipped.
//! [`reload`] reads them again (the settings call it at every change), so a
//! change takes effect at the next poll.

use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};

use bogdy_game::settings::PAD_BUTTON_NAMES;

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP,
    VIEW, X, Y,
};

/// Buttons the map knows, by index ([`PAD_BUTTON_NAMES`]' order).
pub(crate) const COUNT: usize = 14;
const BITS: [u32; COUNT] = [
    A,
    B,
    X,
    Y,
    LEFT_SHOULDER,
    RIGHT_SHOULDER,
    LEFT_STICK,
    RIGHT_STICK,
    VIEW,
    MENU,
    UP,
    DOWN,
    LEFT,
    RIGHT,
];
const ALL: u32 = A
    | B
    | X
    | Y
    | LEFT_SHOULDER
    | RIGHT_SHOULDER
    | LEFT_STICK
    | RIGHT_STICK
    | VIEW
    | MENU
    | UP
    | DOWN
    | LEFT
    | RIGHT;
/// The switch of each button.
pub(crate) const SWITCHES: [&str; COUNT] = [
    "VICTORY_PAD_A",
    "VICTORY_PAD_B",
    "VICTORY_PAD_X",
    "VICTORY_PAD_Y",
    "VICTORY_PAD_LB",
    "VICTORY_PAD_RB",
    "VICTORY_PAD_LS",
    "VICTORY_PAD_RS",
    "VICTORY_PAD_VIEW",
    "VICTORY_PAD_MENU",
    "VICTORY_PAD_UP",
    "VICTORY_PAD_DOWN",
    "VICTORY_PAD_LEFT",
    "VICTORY_PAD_RIGHT",
];
/// The switch that turns every remap off (`0`).
const MASTER: &str = "VICTORY_PAD_REMAP";
/// `controls.ini`'s key of each button.
const INI_KEYS: [&str; COUNT] = [
    "pad_a",
    "pad_b",
    "pad_x",
    "pad_y",
    "pad_lb",
    "pad_rb",
    "pad_ls",
    "pad_rs",
    "pad_view",
    "pad_menu",
    "pad_up",
    "pad_down",
    "pad_left",
    "pad_right",
];

const _: () = assert!(PAD_BUTTON_NAMES.len() == COUNT);

/// Where a button's target came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Default,
    ControlsIni,
    /// The settings file or the menu.
    Settings,
    Environment,
    /// `VICTORY_PAD_REMAP=0`.
    Off,
}

/// Per button (by index) the index of the button the title gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PadMap {
    targets: [u8; COUNT],
}

impl PadMap {
    pub(crate) const IDENTITY: PadMap = PadMap {
        targets: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    };

    /// The map with button `from` giving button `to`.
    pub(crate) fn with(mut self, from: usize, to: usize) -> PadMap {
        if from < COUNT && to < COUNT {
            self.targets[from] = to as u8;
        }
        self
    }

    /// The index of what button `from` gives.
    pub(crate) fn target(&self, from: usize) -> usize {
        usize::from(self.targets[from])
    }

    /// `buttons` (the pad's bits) as the title gets them: each pressed
    /// button of the map sets its target's bit; other bits stay.
    pub(crate) fn apply(&self, buttons: u32) -> u32 {
        if *self == PadMap::IDENTITY {
            return buttons;
        }
        BITS.iter()
            .zip(self.targets)
            .filter(|(bit, _)| buttons & **bit != 0)
            .fold(buttons & !ALL, |out, (_, to)| out | BITS[usize::from(to)])
    }

    /// Four bits a button: 56 bits.
    fn pack(self) -> u64 {
        self.targets
            .iter()
            .enumerate()
            .fold(0, |all, (i, &t)| all | (u64::from(t) << (i * 4)))
    }

    fn unpack(bits: u64) -> PadMap {
        PadMap {
            targets: std::array::from_fn(|i| {
                let t = ((bits >> (i * 4)) & 0xF) as u8;
                if usize::from(t) < COUNT { t } else { i as u8 }
            }),
        }
    }
}

/// The index of the button named `name`: [`PAD_BUTTON_NAMES`]' names and
/// common others (PlayStation's, `start`, `back`, `dpad_up`, ...), any case.
pub(crate) fn parse_button(name: &str) -> Option<usize> {
    let n = name.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let i = match n.as_str() {
        "a" | "cross" => 0,
        "b" | "circle" => 1,
        "x" | "square" => 2,
        "y" | "triangle" => 3,
        "lb" | "l1" | "left_shoulder" | "left_bumper" => 4,
        "rb" | "r1" | "right_shoulder" | "right_bumper" => 5,
        "ls" | "l3" | "left_stick" | "left_thumb" => 6,
        "rs" | "r3" | "right_stick" | "right_thumb" => 7,
        "view" | "back" | "select" | "share" | "create" => 8,
        "menu" | "start" | "options" => 9,
        "up" | "dpad_up" | "dpadup" => 10,
        "down" | "dpad_down" | "dpaddown" => 11,
        "left" | "dpad_left" | "dpadleft" => 12,
        "right" | "dpad_right" | "dpadright" => 13,
        _ => return None,
    };
    Some(i)
}

/// Whether `value` is a button's name, empty or `default` (no remap): what
/// the settings take as the environment fixing the option.
fn names_a_button_or_default(value: &str) -> bool {
    let t = value.trim();
    t.is_empty() || t.eq_ignore_ascii_case("default") || parse_button(t).is_some()
}

/// The map from the master switch's value, each button's switch value
/// (with whether the environment gave it) and `controls.ini`'s value, with
/// where each target came from. A value that is no button is skipped (and
/// named in the third part, for a warning).
pub(crate) fn resolve(
    master: Option<&str>,
    switch: impl Fn(usize) -> Option<(String, bool)>,
    ini: impl Fn(usize) -> Option<String>,
) -> (PadMap, [Origin; COUNT], Vec<String>) {
    if master.is_some_and(|m| {
        matches!(
            m.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    }) {
        return (PadMap::IDENTITY, [Origin::Off; COUNT], Vec::new());
    }
    let mut map = PadMap::IDENTITY;
    let mut from = [Origin::Default; COUNT];
    let mut bad = Vec::new();
    for i in 0..COUNT {
        if let Some((value, env)) = switch(i)
            .filter(|(v, _)| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("default"))
        {
            match parse_button(&value) {
                Some(to) => {
                    map = map.with(i, to);
                    from[i] = if env {
                        Origin::Environment
                    } else {
                        Origin::Settings
                    };
                    continue;
                }
                None => bad.push(format!("{}={value}", SWITCHES[i])),
            }
        }
        if let Some(value) = ini(i).filter(|v| !v.trim().is_empty()) {
            match parse_button(&value) {
                Some(to) => {
                    map = map.with(i, to);
                    from[i] = Origin::ControlsIni;
                }
                None => bad.push(format!("controls.ini {}={value}", INI_KEYS[i])),
            }
        }
    }
    (map, from, bad)
}

/// The map in use, packed ([`PadMap::pack`]), and where each target came
/// from (a [`Origin`] a byte).
static CURRENT: AtomicU64 = AtomicU64::new(0);
static FROM: [std::sync::atomic::AtomicU8; COUNT] =
    [const { std::sync::atomic::AtomicU8::new(0) }; COUNT];
static LOADED: Once = Once::new();

fn from_byte(b: u8) -> Origin {
    match b {
        1 => Origin::ControlsIni,
        2 => Origin::Settings,
        3 => Origin::Environment,
        4 => Origin::Off,
        _ => Origin::Default,
    }
}

fn byte(f: Origin) -> u8 {
    match f {
        Origin::Default => 0,
        Origin::ControlsIni => 1,
        Origin::Settings => 2,
        Origin::Environment => 3,
        Origin::Off => 4,
    }
}

/// Reads the switches and `controls.ini` and makes the result the map in
/// use.
fn load() {
    let (map, from, bad) = resolve(
        bogdy_core::switches::var(MASTER).as_deref(),
        |i| {
            let name = SWITCHES[i];
            let from_env = std::env::var(name).is_ok();
            match bogdy_core::switches::var(name) {
                // An environment value that is no button: the settings treat
                // the variable as unset (the menu entry stays editable and
                // the file's value is given), so the file's value is used.
                Some(v) if from_env && !names_a_button_or_default(&v) => {
                    tracing::warn!(
                        "gamepad remap: `{name}={v}` is not a gamepad button, ignored (A, B, X, Y, LB, RB, LS, RS, View, Menu, Up, Down, Left, Right)"
                    );
                    bogdy_core::switches::from_settings(name).map(|v| (v, false))
                }
                other => other.map(|v| (v, from_env)),
            }
        },
        |_| None,
    );
    for b in &bad {
        tracing::warn!(
            "gamepad remap: `{b}` is not a gamepad button, ignored (A, B, X, Y, LB, RB, LS, RS, View, Menu, Up, Down, Left, Right)"
        );
    }
    let before = PadMap::unpack(CURRENT.load(Ordering::Relaxed));
    CURRENT.store(map.pack(), Ordering::Relaxed);
    for (slot, f) in FROM.iter().zip(from) {
        slot.store(byte(f), Ordering::Relaxed);
    }
    if map != before || !LOADED.is_completed() {
        let changed: Vec<String> = (0..COUNT)
            .filter(|&i| map.target(i) != i)
            .map(|i| {
                format!(
                    "{}->{}",
                    PAD_BUTTON_NAMES[i],
                    PAD_BUTTON_NAMES[map.target(i)]
                )
            })
            .collect();
        if changed.is_empty() {
            tracing::info!("gamepad remap: none (every button is itself)");
        } else {
            tracing::info!("gamepad remap: {}", changed.join(", "));
        }
    }
}

/// The map in use.
pub(crate) fn current() -> PadMap {
    LOADED.call_once(load);
    PadMap::unpack(CURRENT.load(Ordering::Relaxed))
}

/// Reads the remaps again: from the next poll on.
pub fn reload() {
    let mut first = false;
    LOADED.call_once(|| {
        first = true;
        load();
    });
    if !first {
        load();
    }
}

/// What button `n` gives the title now and where that came from.
pub(crate) fn now(n: usize) -> (usize, Origin) {
    let map = current();
    (map.target(n), from_byte(FROM[n].load(Ordering::Relaxed)))
}

/// The pads' buttons as the title gets them.
pub(super) fn apply(pad: &mut super::PadState) {
    let map = current();
    if map != PadMap::IDENTITY {
        pad.buttons = map.apply(pad.buttons);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_leave_every_button_alone_when_identity() {
        let all = ALL | 0x8000_0000;
        assert_eq!(PadMap::IDENTITY.apply(all), all);
        assert_eq!(PadMap::IDENTITY.apply(0), 0);
        for bit in BITS {
            assert_eq!(PadMap::IDENTITY.apply(bit), bit);
        }
    }

    #[test]
    fn should_swap_a_and_b_when_both_are_remapped() {
        let map = PadMap::IDENTITY.with(0, 1).with(1, 0);
        assert_eq!(map.apply(A), B);
        assert_eq!(map.apply(B), A);
        assert_eq!(map.apply(A | B | MENU), A | B | MENU);
        assert_eq!(map.apply(A | UP), B | UP);
    }

    #[test]
    fn should_match_beta22_face_button_cases() {
        // beta.22's remap_face_buttons tests, targets per A, B, X, Y.
        let face = |t: [usize; 4]| (0..4).fold(PadMap::IDENTITY, |m, i| m.with(i, t[i]));
        assert_eq!(face([1, 0, 2, 3]).apply(A | B | MENU), A | B | MENU);
        assert_eq!(face([3, 1, 2, 0]).apply(A | MENU), Y | MENU);
        assert_eq!(face([0, 1, 0, 0]).apply(X | Y), A);
    }

    #[test]
    fn should_drop_the_source_bit_when_moved_to_an_unpressed_button() {
        let map = PadMap::IDENTITY.with(4, 5); // LB gives RB
        assert_eq!(map.apply(LEFT_SHOULDER), RIGHT_SHOULDER);
        assert_eq!(map.apply(LEFT_SHOULDER | RIGHT_SHOULDER), RIGHT_SHOULDER);
        assert_eq!(map.apply(UP | LEFT_SHOULDER), UP | RIGHT_SHOULDER);
    }

    #[test]
    fn should_keep_bits_the_map_does_not_know() {
        let map = PadMap::IDENTITY.with(10, 11);
        assert_eq!(map.apply(0x4000 | UP), 0x4000 | DOWN);
    }

    #[test]
    fn should_pack_and_unpack_every_map() {
        let map = (0..COUNT).fold(PadMap::IDENTITY, |m, i| m.with(i, COUNT - 1 - i));
        assert_eq!(PadMap::unpack(map.pack()), map);
        assert_eq!(PadMap::unpack(PadMap::IDENTITY.pack()), PadMap::IDENTITY);
        // An out-of-range nibble reads as the button itself.
        assert_eq!(PadMap::unpack(0xF).target(0), 0);
    }

    #[test]
    fn should_parse_names_aliases_and_any_case() {
        for (i, name) in PAD_BUTTON_NAMES.iter().enumerate() {
            assert_eq!(parse_button(name), Some(i));
            assert_eq!(parse_button(&name.to_ascii_uppercase()), Some(i));
        }
        assert_eq!(parse_button(" cross "), Some(0));
        assert_eq!(parse_button("Start"), Some(9));
        assert_eq!(parse_button("back"), Some(8));
        assert_eq!(parse_button("dpad-up"), Some(10));
        assert_eq!(parse_button("R3"), Some(7));
        assert_eq!(parse_button("Z"), None);
        assert_eq!(parse_button(""), None);
    }

    #[test]
    fn should_be_identity_when_nothing_is_given() {
        let (map, from, bad) = resolve(None, |_| None, |_| None);
        assert_eq!(map, PadMap::IDENTITY);
        assert_eq!(from, [Origin::Default; COUNT]);
        assert!(bad.is_empty());
    }

    #[test]
    fn should_prefer_switches_over_controls_ini() {
        let (map, from, _) = resolve(
            None,
            |i| match i {
                0 => Some(("B".into(), false)),
                1 => Some(("A".into(), true)),
                _ => None,
            },
            |i| match i {
                0 | 2 => Some("Y".into()),
                _ => None,
            },
        );
        assert_eq!(map.target(0), 1);
        assert_eq!(map.target(1), 0);
        assert_eq!(map.target(2), 3);
        assert_eq!(from[0], Origin::Settings);
        assert_eq!(from[1], Origin::Environment);
        assert_eq!(from[2], Origin::ControlsIni);
        assert_eq!(from[3], Origin::Default);
    }

    #[test]
    fn should_fall_back_past_a_bad_or_default_value() {
        let (map, from, bad) = resolve(
            None,
            |i| match i {
                0 => Some(("nope".into(), true)),
                1 => Some(("default".into(), false)),
                2 => Some(("".into(), true)),
                _ => None,
            },
            |i| match i {
                0 => Some("X".into()),
                1 => Some("Y".into()),
                3 => Some("bad".into()),
                _ => None,
            },
        );
        assert_eq!(map.target(0), 2);
        assert_eq!(map.target(1), 3);
        assert_eq!(map.target(2), 2);
        assert_eq!(map.target(3), 3);
        assert_eq!(from[0], Origin::ControlsIni);
        assert_eq!(from[2], Origin::Default);
        assert_eq!(
            bad,
            vec![
                "VICTORY_PAD_A=nope".to_owned(),
                "controls.ini pad_y=bad".to_owned()
            ]
        );
    }

    #[test]
    fn should_tell_a_button_or_default_from_a_bad_value() {
        for ok in ["B", " right ", "cross", "", "  ", "Default"] {
            assert!(names_a_button_or_default(ok), "{ok:?}");
        }
        for bad in ["nope", "Z", "7"] {
            assert!(!names_a_button_or_default(bad), "{bad:?}");
        }
    }

    #[test]
    fn should_remap_nothing_when_the_master_switch_is_off() {
        for off in ["0", "off", " FALSE "] {
            let (map, from, _) = resolve(
                Some(off),
                |_| Some(("B".into(), true)),
                |_| Some("B".into()),
            );
            assert_eq!(map, PadMap::IDENTITY);
            assert_eq!(from, [Origin::Off; COUNT]);
        }
        let (map, _, _) = resolve(
            Some("1"),
            |i| (i == 0).then(|| ("B".into(), true)),
            |_| None,
        );
        assert_eq!(map.target(0), 1);
    }
}
