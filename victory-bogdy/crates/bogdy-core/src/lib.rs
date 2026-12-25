//! Shared plumbing for every bogdy crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.

pub mod config;
// VIctory Bogdy V3.0 C: frame generation past 2x (experimental, off by default).
pub mod fgmulti;
// VIctory Bogdy: the overlay's display language (ES/EN, `locales\`).
pub mod i18n;
pub mod logging;
pub mod pad;
pub mod policy;
pub mod switch;
// VIctory Bogdy: BOGDY_* switches that F10 can also set at run time.
pub mod switches;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// Temporary test directory. Never remove a pre-existing folder.
#[cfg(test)]
struct Scratch(std::path::PathBuf);

#[cfg(test)]
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("bogdy-core-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
