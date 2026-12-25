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

/// Only a public Discord application number can be supplied. The embedded helper
/// expects a canonical nonzero decimal value, without any surrounding markup.
fn public_application_id(data: &[u8]) -> Option<u64> {
    let digits = data.strip_suffix(b"\r\n").or_else(|| data.strip_suffix(b"\n")).unwrap_or(data);
    if !(17..=20).contains(&digits.len()) || digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse::<u64>().ok().filter(|v| *v != 0)
}

fn configured_application(dir: &std::path::Path) -> Option<u64> {
    use std::io::Read;
    let path = dir.join("discord-app-id.txt");
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > 22 {
        return None;
    }
    // Read one byte past the accepted size in case the file grew after the check.
    let mut bytes = Vec::with_capacity(23);
    std::fs::File::open(&path).ok()?.take(23).read_to_end(&mut bytes).ok()?;
    public_application_id(&bytes)
}

fn presence_script() -> &'static str {
    include_str!("discord_presence.ps1")
}

fn start() -> Option<Child> {
    use std::os::windows::process::CommandExt;
    let failed = |why: &str| {
        *NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()) = why.to_owned();
        println!("discord        Rich Presence unavailable ({why}); title continues");
        None
    };
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    let Some(application_id) = own_dir.as_deref().and_then(configured_application) else {
        return failed("no valid public Discord application ID was configured");
    };
    // The script is embedded from reviewed source. Only this numeric PID
    // is substituted; no shell path, account data or title input is used.
    let script = format!(
        "& {{ {} }} -RuntimePid {} -ApplicationId $env:SUSPECT_PRESENCE_APP_ID",
        presence_script(),
        std::process::id()
    );
    let Some(pwsh) = find_pwsh(std::env::var_os("PATH").as_deref(), own_dir.as_deref(), |p| {
        std::fs::symlink_metadata(p).is_ok()
    }) else {
        return failed("PowerShell 7 not found on PATH");
    };
    let child = Command::new(pwsh)
        .env("SUSPECT_PRESENCE_APP_ID", application_id.to_string())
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
        return bogdy_core::i18n::format("status.discord_unavailable", &[&bogdy_core::i18n::known("status.why", &why)]);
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
    #[test]
    fn should_name_this_edition_and_no_other_projects_application() {
        let helper = super::presence_script();
        assert!(helper.contains("ImageKey") && helper.contains("logo"));
        assert!(helper.contains("VIctory Suspect 1.2.0") && helper.contains("[string]$ApplicationId = ''"));
        assert!(!helper.contains("discord.gg") && !helper.to_ascii_lowercase().contains("by bogdy"));
    }
}
#[cfg(test)]
mod public_id_tests {
    use super::*;
    #[test]
    fn decimal_id_accepts_only_canonical_numbers_and_line_ends() {
        assert_eq!(public_application_id(b"12345678901234567"), Some(12345678901234567));
        assert_eq!(public_application_id(b"1234567890123456789\n"), Some(1234567890123456789));
        assert_eq!(public_application_id(b"18446744073709551615\r\n"), Some(u64::MAX));
        for data in [
            b"".as_slice(), b"1234567890123456", b"01234567890123456", b"00000000000000000",
            b"18446744073709551616", b"100000000000000000000", b"12345678901234567 ",
            b" 12345678901234567", b"12345678901234567\n\n", b"1234\n5678901234567",
            b"12345678901234567;", b"+12345678901234567", b"12345678901234567\xff",
            b"12345678901234567\0", b"12345678901234567\r", b"\xef\xbb\xbf12345678901234567",
        ] {
            assert!(public_application_id(data).is_none());
        }
    }

    #[test]
    fn missing_invalid_and_oversized_sidecars_are_inactive() {
        let path = std::env::temp_dir().join(format!("suspect-public-id-test-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("discord-app-id.txt");
        assert_eq!(configured_application(&path), None);
        std::fs::write(&file, b"12345678901234567\r\n").unwrap();
        assert_eq!(configured_application(&path), Some(12345678901234567));
        std::fs::write(&file, b"1234567890123456x").unwrap();
        assert_eq!(configured_application(&path), None);
        std::fs::write(&file, [b'7'; 23]).unwrap();
        assert_eq!(configured_application(&path), None);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
