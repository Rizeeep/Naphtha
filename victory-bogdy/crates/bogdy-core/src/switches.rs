//! Environment switches the settings file can also give.
//!
//! Some of the layer's options are environment variables read by the part
//! of the layer they change (`BOGDY_FSR_VERSION`, `BOGDY_DISPLAY_MODE`,
//! `BOGDY_ANISOTROPY`, ...). The settings file and the menu over the game
//! give a value for them here, without touching the process environment
//! (other threads read it, and changing it is not sound while they do).
//! A reader asks [`var`]: an explicitly set environment variable always
//! wins, as the settings file documents; the settings' value is used only
//! where the variable is not set.

//!
//! V3.0 (one source of settings, `docs/settings-v3.md`): a switch the settings
//! file owns ([`own`]) reads the other way round: the settings' value first, and
//! the environment only while the file leaves the option at default (an old
//! launcher's or script's value, a suggestion). A test or safe-mode run forces a
//! value with `VICTORY_FORCE_<KEY>`, which the settings hand over here as theirs.

use std::sync::RwLock;

/// The settings' values, by variable name.
static FROM_SETTINGS: RwLock<Vec<(&'static str, String)>> = RwLock::new(Vec::new());
/// V3.0: the switches whose value the settings file decides ([`own`]).
static OWNED: RwLock<Vec<&'static str>> = RwLock::new(Vec::new());
/// The values one start runs with whatever anything else says ([`force`]).
static FORCED: RwLock<Vec<(&'static str, &'static str)>> = RwLock::new(Vec::new());

/// The value of switch `name`: the environment's if the variable is set,
/// else the one the settings gave, else `None`. For a switch the settings own
/// ([`own`]): the settings' value, else the environment's.
pub fn var(name: &str) -> Option<String> {
    if let Some(value) = forced(name) {
        return Some(value.to_owned());
    }
    if owned(name) {
        return from_settings(name).or_else(|| std::env::var(name).ok());
    }
    std::env::var(name).ok().or_else(|| from_settings(name))
}

/// This start runs with `value` for switch `name`, over the environment and
/// the settings: the one safe start after the card was lost
/// (`bogdy_gpu::safestart`). Before anything reads the switch.
pub fn force(name: &'static str, value: &'static str) {
    let mut all = FORCED.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|(n, _)| *n != name);
    all.push((name, value));
}

/// The value [`force`] gave switch `name`.
pub fn forced(name: &str) -> Option<&'static str> {
    FORCED.read().unwrap_or_else(|e| e.into_inner()).iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

/// V3.0: the settings file decides switch `name` from now on ([`var`]).
pub fn own(name: &'static str) {
    let mut all = OWNED.write().unwrap_or_else(|e| e.into_inner());
    if !all.contains(&name) {
        all.push(name);
    }
}

/// Whether the settings file decides switch `name` ([`own`]).
pub fn owned(name: &str) -> bool {
    OWNED.read().unwrap_or_else(|e| e.into_inner()).iter().any(|n| *n == name)
}

/// Only the settings' value of switch `name` (for a reader that looks at
/// other environment variables first, such as an older alias).
pub fn from_settings(name: &str) -> Option<String> {
    FROM_SETTINGS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.clone())
}

/// The settings give `value` for switch `name` (`None`: none, the reader's
/// own default). Takes effect at the reader's next read.
pub fn set(name: &'static str, value: Option<&str>) {
    let mut all = FROM_SETTINGS.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|(n, _)| *n != name);
    if let Some(v) = value {
        all.push((name, v.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_value_is_used_and_cleared() {
        // A name no environment sets.
        const NAME: &str = "BOGDY_TEST_SWITCH_NEVER_SET_7F3A";
        assert_eq!(var(NAME), None);
        set(NAME, Some("borderless"));
        assert_eq!(var(NAME).as_deref(), Some("borderless"));
        set(NAME, Some("windowed"));
        assert_eq!(from_settings(NAME).as_deref(), Some("windowed"));
        set(NAME, None);
        assert_eq!(var(NAME), None);
    }

    #[test]
    fn should_read_the_settings_first_for_an_owned_switch() {
        // A variable every test environment sets (not `PATH`, which the test
        // below uses at the same time): an owned switch's value is the settings'
        // while they give one, the environment's (a suggestion) while not.
        const NAME: &str = if cfg!(windows) { "SystemRoot" } else { "HOME" };
        own(NAME);
        set(NAME, Some("from-settings"));
        assert_eq!(var(NAME).as_deref(), Some("from-settings"));
        set(NAME, None);
        assert_eq!(var(NAME), std::env::var(NAME).ok());
        OWNED.write().unwrap().retain(|n| *n != NAME);
    }

    #[test]
    fn should_put_a_forced_value_over_the_settings() {
        const NAME: &str = "BOGDY_TEST_SWITCH_NEVER_SET_51C2";
        set(NAME, Some("1"));
        force(NAME, "0");
        assert_eq!(var(NAME).as_deref(), Some("0"));
        assert_eq!(forced(NAME), Some("0"));
        FORCED.write().unwrap().retain(|(n, _)| *n != NAME);
        assert_eq!(var(NAME).as_deref(), Some("1"));
        set(NAME, None);
    }

    #[test]
    fn environment_wins_over_settings() {
        // `PATH` is set in every test environment.
        set("PATH", Some("from-settings"));
        assert_ne!(var("PATH").as_deref(), Some("from-settings"));
        set("PATH", None);
    }
}
