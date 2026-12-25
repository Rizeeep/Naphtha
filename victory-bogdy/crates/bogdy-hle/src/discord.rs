// SPDX-License-Identifier: GPL-3.0-or-later
//! Discord Rich Presence, VIctory Bogdy's (ported from victory-beta22
//! `apps/victory/src/discord_presence.rs`, unchanged in what it does): an
//! optional local helper, isolated from rendering and title memory. It is
//! PowerShell 7 running the embedded, reviewed script
//! `discord_presence.ps1`, which speaks only to the local Discord IPC pipe
//! (`\\.\pipe\discord-ipc-N`, current user only): no webhook, no other
//! network, no account data logged. It sets the activity for this process,
//! clears it when stopped, and quits by itself when this process ends.
//!
//! On by default; the settings file's `discord_presence` (the menu, at
//! once) or `VICTORY_DISCORD_PRESENCE=0` turns it off.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// The helper while it runs.
static HELPER: Mutex<Option<Child>> = Mutex::new(None);
/// Why it could not start, for the menu (empty: no failure).
static NOT_STARTED: Mutex<String> = Mutex::new(String::new());

/// Whether the setting (the environment's or the menu's text) leaves
/// presence on: any value but `0` or `off`, as in VIctory Bogdy.
pub(crate) fn enabled(setting: Option<&str>) -> bool {
    !setting.is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// PowerShell 7 by absolute path from `path` (the PATH value): the first
/// absolute entry holding `pwsh.exe` (a file or the Store's execution alias,
/// a reparse point: `present`), never the runtime's own folder `own_dir` nor a
/// relative entry. A bare `pwsh` is looked for in the executable's folder
/// first, where a file left beside an extracted release would run instead.
pub(crate) fn find_pwsh(
    path: Option<&std::ffi::OsStr>,
    own_dir: Option<&std::path::Path>,
    present: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    let same = |a: &std::path::Path, b: &std::path::Path| {
        let norm = |p: &std::path::Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
        norm(a) == norm(b)
    };
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .filter(|dir| own_dir.is_none_or(|own| !same(dir, own)))
        .map(|dir| dir.join("pwsh.exe"))
        .find(|candidate| present(candidate))
}

/// Starts the helper (`on`) if it does not run, or stops it (`!on`), which
/// clears the activity. Never waits on the helper.
pub fn set(on: bool) {
    // (Tests never start a process.)
    if cfg!(test) {
        return;
    }
    let mut helper = HELPER.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        if let Some(mut child) = helper.take() {
            // Closing the connection clears the activity.
            let _ = child.kill();
            let _ = child.wait();
            println!("discord        Rich Presence stopped");
        }
        return;
    }
    if let Some(child) = helper.as_mut() {
        match child.try_wait() {
            Ok(None) => return,
            _ => *helper = None,
        }
    }
    *helper = start();
}

fn start() -> Option<Child> {
    use std::os::windows::process::CommandExt;
    let failed = |why: &str| {
        *NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()) = why.to_owned();
        println!("discord        Rich Presence unavailable ({why}); title continues");
        None
    };
    // The script is embedded from reviewed source. Only this numeric PID
    // is substituted; no shell path, account data or title input is used.
    let script = format!(
        "& {{ {} }} -RuntimePid {}",
        include_str!("discord_presence.ps1"),
        std::process::id()
    );
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    let Some(pwsh) = find_pwsh(std::env::var_os("PATH").as_deref(), own_dir.as_deref(), |p| {
        std::fs::symlink_metadata(p).is_ok()
    }) else {
        return failed("PowerShell 7 not found on PATH");
    };
    let child = Command::new(pwsh)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: owned background helper.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(child) => {
            NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()).clear();
            println!("discord        Rich Presence: optional local helper started");
            Some(child)
        }
        Err(_) => failed("the helper could not start"),
    }
}

/// For the settings menu: whether the helper runs, or why it could not
/// start; empty with nothing to say.
pub fn status() -> String {
    let why = NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !why.is_empty() {
        return bogdy_core::i18n::format("status.discord_unavailable", &[&why]);
    }
    let running = HELPER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    if running {
        bogdy_core::i18n::text("status.discord_running").to_owned()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn presence_is_on_unless_the_variable_is_0() {
        assert!(super::enabled(None));
        assert!(super::enabled(Some("1")));
        assert!(super::enabled(Some("")));
        assert!(!super::enabled(Some("0")));
        assert!(!super::enabled(Some(" 0 ")));
        assert!(!super::enabled(Some("off")));
        assert!(super::enabled(Some("on")));
    }

    /// PowerShell is found by absolute path on PATH, never in the runtime's
    /// own folder (however it is spelled) nor through a relative entry.
    #[test]
    fn presence_helper_never_runs_a_pwsh_beside_the_runtime() {
        use std::path::{Path, PathBuf};
        let own = Path::new(r"D:\Games\victory-beta7");
        let path = std::env::join_paths([
            r"D:\Games\victory-beta7\",
            r"d:\games\VICTORY-BETA7",
            ".",
            r"tools",
            r"E:\Profile\Microsoft\WindowsApps",
            r"C:\Program Files\PowerShell\7",
        ])
        .expect("join");
        let everywhere = |_: &Path| true;
        assert_eq!(
            super::find_pwsh(Some(&path), Some(own), everywhere),
            Some(PathBuf::from(r"E:\Profile\Microsoft\WindowsApps\pwsh.exe"))
        );
        let only_installed = |p: &Path| p.starts_with(r"C:\Program Files");
        assert_eq!(
            super::find_pwsh(Some(&path), Some(own), only_installed),
            Some(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"))
        );
        let only_beside = |p: &Path| p.starts_with(r"D:\Games");
        assert_eq!(super::find_pwsh(Some(&path), Some(own), only_beside), None);
        assert_eq!(super::find_pwsh(None, Some(own), everywhere), None);
    }
}

#[cfg(test)]
mod release_name_tests {
    /// V2.3 shipped saying "V2.2" on Discord: the helper's text must name the release the start
    /// script's header names.
    #[test]
    fn presence_names_this_release() {
        let play = include_str!("../../../scripts/PLAY_AMD.ps1");
        let release = play
            .lines()
            .find_map(|l| l.split_once("VIctory Bogdy ")?.1.split(':').next())
            .expect("PLAY_AMD.ps1 names its release");
        assert!(include_str!("discord_presence.ps1").contains(&format!("state='VIctory Bogdy {release}'")));
    }
}
