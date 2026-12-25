//! Environment switches the settings file can also give.
//!
//! Some of the layer's options are environment variables read by the part
//! of the layer they change (`SUSPECT_FSR_VERSION`, `SUSPECT_DISPLAY_MODE`,
//! `SUSPECT_ANISOTROPY`, ...). The settings file and the menu over the game
//! give a value for them here, without touching the process environment
//! (other threads read it, and changing it is not sound while they do).
//! A reader asks [`var`]: an explicitly set environment variable always
//! wins, as the settings file documents; the settings' value is used only
//! where the variable is not set.

use std::sync::RwLock;

/// The settings' values, by variable name.
static FROM_SETTINGS: RwLock<Vec<(&'static str, String)>> = RwLock::new(Vec::new());

/// The value of switch `name`: the environment's if the variable is set,
/// else the one the settings gave, else `None`.
pub fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().or_else(|| from_settings(name))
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
        const NAME: &str = "SUSPECT_TEST_SWITCH_NEVER_SET_7F3A";
        assert_eq!(var(NAME), None);
        set(NAME, Some("borderless"));
        assert_eq!(var(NAME).as_deref(), Some("borderless"));
        set(NAME, Some("windowed"));
        assert_eq!(from_settings(NAME).as_deref(), Some("windowed"));
        set(NAME, None);
        assert_eq!(var(NAME), None);
    }

    #[test]
    fn environment_wins_over_settings() {
        // `PATH` is set in every test environment.
        set("PATH", Some("from-settings"));
        assert_ne!(var("PATH").as_deref(), Some("from-settings"));
        set("PATH", None);
    }
}
