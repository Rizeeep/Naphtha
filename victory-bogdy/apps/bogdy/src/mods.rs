//! Native mods: every `.dll` and `.asi` in the `mods` folder beside
//! `bogdy.exe` (and in `BOGDY_MODS_DIR`, when set) is loaded before the title
//! starts. Ported code (see NOTICE.md: the `mods\`
//! loader; its MFG Unlocker, `winmm.dll` and host-name parts are not part of
//! this port). `BOGDY_NO_MODS=1` turns it off.
//!
//! The Ultrawide option (`BOGDY_ULTRAWIDE`, or the settings file's) starts the built-in
//! VI-Ultrawide by outcome (outcome/VI-Ultrawide, crate
//! `bogdy-ultrawide`), its options in `ultrawide\uw-options.ini`. Choosing 3440x1440
//! or a 16:10 preset through `BOGDY_RESOLUTION` starts only the resolution,
//! aspect and UI patches at the requested size.
//!
//! The `.asi` files beside a plugin host ([`ASI_HOSTS`], ViceHook) are left
//! to that host, which loads them itself once it has loaded; if it fails to
//! load, they are loaded here as without it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Plugin hosts that load the `.asi` files beside them themselves.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    /// Loaded.
    Loaded(PathBuf),
    /// `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded
    /// here as well, it would run twice, or fail with error 126 when it sorts
    /// before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated UTF-16 path; the module stays loaded for the process.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        // SAFETY: plain query of this thread's last error.
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files, the
/// folders in search order) with `load`, by file name within a folder, a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host, the `.asi` files wait
/// for the host's result: left to the host once it has loaded, else loaded
/// after it, as without a host.
fn load_folders(folders: Vec<Vec<PathBuf>>, mut load: impl FnMut(&Path) -> Result<(), u32>, mut event: impl FnMut(ModEvent)) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name) {
                continue;
            }
            if host.is_some() && has_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

/// The folders mods are read from, in order: `BOGDY_MODS_DIR` when set, then
/// `mods` beside the executable.
fn mod_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("BOGDY_MODS_DIR").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("mods"))) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Pending resolution patches. The title can still report a listed size
/// when the mod renders to a different output and UI target.
#[derive(Clone, Copy)]
pub struct UltrawideTarget {
    pub output: (u32, u32),
    pub ui: (u32, u32),
    pub hosted: bool,
}

static ULTRAWIDE_TARGET: std::sync::OnceLock<UltrawideTarget> = std::sync::OnceLock::new();

pub fn ultrawide_target() -> Option<UltrawideTarget> {
    ULTRAWIDE_TARGET.get().copied()
}

/// The Ultrawide option: this start's forced row (`VICTORY_FORCE_ULTRAWIDE`), else
/// `BOGDY_ULTRAWIDE` (the launcher's On / Off, or a caller's), else the settings file's value
/// as the start scripts hand it on (`VICTORY_ULTRAWIDE`), else off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wish {
    Off,
    On,
    /// On a monitor wider than 16:9 only.
    Auto,
}

fn wish(fixed: Option<&str>, saved: Option<&str>) -> Wish {
    let text = fixed.filter(|v| !v.trim().is_empty()).or(saved).unwrap_or_default();
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" => Wish::On,
        "auto" => Wish::Auto,
        _ => Wish::Off,
    }
}

/// What this start patches into the title's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    Nothing,
    /// A Resolution the title does not list: only its resolution, aspect and UI patches.
    Custom((u32, u32)),
    /// Ultrawide with `uw-options.ini`, at this size where the file leaves it to the monitor.
    Wide(Option<(u32, u32)>),
}

/// The size of this start and whether it is somebody's own pick ([`plan`]): the `forced` one,
/// which is; else `BOGDY_RESOLUTION`'s, unless its `source` says `default`.
fn output(forced: Option<(u32, u32)>, given: Option<(u32, u32)>, source: Option<&str>) -> (Option<(u32, u32)>, bool) {
    match forced {
        Some(size) => (Some(size), true),
        None => (given, source != Some("default")),
    }
}

/// `resolution` is `BOGDY_RESOLUTION`'s size, `exact` that it is the player's (or a caller's)
/// own pick rather than the template's or a picture mode's ([`bogdy_ultrawide::fitted`] may
/// then give it the monitor's shape).
fn plan(wish: Wish, resolution: Option<(u32, u32)>, exact: bool, monitor: Option<(u32, u32)>) -> Plan {
    if let Some((w, h)) = resolution.filter(|&(w, h)| !bogdy_game::settings::title_lists(w, h)) {
        return Plan::Custom((w, h));
    }
    let picked = resolution.filter(|_| exact);
    let fitted = || resolution.zip(monitor).map(|((_, h), m)| bogdy_ultrawide::fitted(m, h));
    match wish {
        Wish::Off => Plan::Nothing,
        Wish::Auto if picked.is_some() || !monitor.is_some_and(bogdy_ultrawide::wider_than_16_9) => Plan::Nothing,
        Wish::Auto | Wish::On => Plan::Wide(picked.or_else(fitted)),
    }
}

/// Starts the built-in VI-Ultrawide ([`bogdy_ultrawide`]) as [`plan`] says, its options in
/// `ultrawide\uw-options.ini` beside the executable. A Resolution the title does not list
/// (21:9, 32:9, 16:10) needs its resolution, aspect and UI patches whatever the Ultrawide
/// option says: the ini is not used then. The back-buffer block, heaps and page pool stay
/// this layer's where they cover the size (`hooks` capacities and `backbuffer_budget`).
/// `game_dir` is the title's folder (its version check).
pub fn start_ultrawide(game_dir: Option<&Path>) {
    let var = |name: &str| std::env::var(name).ok();
    // The rows this start forces first, as the settings take them (they are loaded later, and
    // forcing one of these fixes the title's row too).
    let forced = bogdy_gpu::dlss::forced_row;
    let wish = wish(forced("ultrawide").or_else(|| var("BOGDY_ULTRAWIDE")).as_deref(), var("VICTORY_ULTRAWIDE").as_deref());
    let size_of = |text: String| bogdy_game::settings::output_choice(&text);
    let (resolution, exact) = output(
        forced("resolution").and_then(size_of),
        var("BOGDY_RESOLUTION").and_then(size_of),
        var("VICTORY_RESOLUTION_SOURCE").as_deref(),
    );
    let monitor = bogdy_ultrawide::monitor();
    let plan = plan(wish, resolution, exact, monitor);
    tracing::info!(?wish, ?resolution, exact, ?monitor, ?plan, "ultrawide");
    let (custom, size) = match plan {
        Plan::Nothing => return,
        Plan::Custom(size) => (Some(size), None),
        Plan::Wide(size) => (None, size),
    };
    let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("ultrawide"))) else {
        return;
    };
    let started = bogdy_ultrawide::start_at(dir, game_dir.map(Path::to_path_buf), custom, size);
    if started.patching
        && let Some(output) = started.res
    {
        let _ = ULTRAWIDE_TARGET.set(UltrawideTarget {
            output,
            ui: started.ui.unwrap_or(output),
            hosted: started.hosted,
        });
        bogdy_hle::settings::any_size_patches(bogdy_ultrawide::settle);
        if output.0 * 9 != output.1 * 16 {
            bogdy_hle::settings::wide_output();
        }
    }
    let res = started.res.map_or("the title's own".to_string(), |(w, h)| format!("{w}x{h}"));
    tracing::info!(res = %res, patching = started.patching, hosted = started.hosted, "ultrawide on");
    match custom {
        Some(_) => eprintln!(
            "Resolution {res} requests the built-in ultrawide patches. This preset ignores uw-options.ini."
        ),
        None => eprintln!(
            "Ultrawide on: {res} resolution; options in {}.",
            started.ini.display()
        ),
    }
}

/// Loads the `.dll` and `.asi` mods ([`mod_dirs`], [`load_folders`]), unless
/// `BOGDY_NO_MODS=1`.
pub fn load_mods() {
    if std::env::var("BOGDY_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        tracing::info!("mods: off (BOGDY_NO_MODS=1)");
        return;
    }
    crate::menu_theme::seed_all(&mod_dirs());
    let folders: Vec<Vec<PathBuf>> = mod_dirs()
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (has_ext(p, "dll") || has_ext(p, "asi")))
                .collect()
        })
        .collect();
    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            let name = file_stem(&dll);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(mod_name = %name, path = %asi.display(), host = %host.display(), "mod left to its plugin host");
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{ModEvent, Plan, Wish, load_folders, output, plan, wish};
    use std::path::PathBuf;

    fn run(folders: Vec<Vec<&str>>, fail: &[&str]) -> Vec<ModEvent> {
        let folders = folders.into_iter().map(|f| f.into_iter().map(PathBuf::from).collect()).collect();
        let mut events = Vec::new();
        load_folders(
            folders,
            |p| if fail.iter().any(|f| p.ends_with(f)) { Err(126) } else { Ok(()) },
            |e| events.push(e),
        );
        events
    }

    #[test]
    fn should_take_a_forced_resolution_before_the_scripts_own() {
        let (wide, full) = (Some((3440, 1440)), Some((1920, 1080)));
        assert_eq!(output(full, wide, Some("default")), (full, true));
        assert_eq!(output(None, wide, Some("default")), (wide, false));
        assert_eq!(output(None, wide, None), (wide, true));
        // A safe start that forces a listed size and ultrawide off patches nothing.
        let (size, exact) = output(full, wide, Some("picked"));
        assert_eq!(wish(Some("off"), Some("on")), Wish::Off);
        assert_eq!(plan(Wish::Off, size, exact, wide), Plan::Nothing);
    }

    #[test]
    fn loads_dlls_and_asis_and_skips_duplicate_names() {
        let events = run(vec![vec!["a/menu.dll", "a/trainer.asi"], vec!["b/MENU.dll", "b/other.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("a/menu.dll".into()),
                ModEvent::Loaded("a/trainer.asi".into()),
                ModEvent::Loaded("b/other.dll".into()),
            ]
        );
    }

    #[test]
    fn asis_beside_vicehook_are_left_to_it_unless_it_fails() {
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("m/ViceHook.dll".into()),
                ModEvent::LeftToHost { asi: "m/x.asi".into(), host: "m/ViceHook.dll".into() },
            ]
        );
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &["ViceHook.dll"]);
        assert_eq!(
            events,
            vec![ModEvent::Failed("m/ViceHook.dll".into(), 126), ModEvent::Loaded("m/x.asi".into())]
        );
    }
}

#[cfg(test)]
mod ultrawide_plan_tests {
    use super::{Plan, Wish, plan, wish};

    const HD: Option<(u32, u32)> = Some((2560, 1440));

    #[test]
    fn the_launchers_value_wins_over_the_files() {
        assert_eq!(wish(None, None), Wish::Off);
        assert_eq!(wish(None, Some("auto")), Wish::Auto);
        assert_eq!(wish(Some("off"), Some("auto")), Wish::Off);
        assert_eq!(wish(Some("on"), Some("off")), Wish::On);
        assert_eq!(wish(Some("1"), None), Wish::On);
        assert_eq!(wish(Some("0"), Some("on")), Wish::Off);
    }

    #[test]
    fn a_16_9_or_16_10_monitor_keeps_v23_behaviour_on_auto() {
        for monitor in [(1920, 1080), (2560, 1440), (3840, 2160), (1366, 768), (2560, 1600), (1920, 1200)] {
            for resolution in [None, HD, Some((1920, 1080))] {
                for exact in [false, true] {
                    assert_eq!(plan(Wish::Auto, resolution, exact, Some(monitor)), Plan::Nothing, "{monitor:?}");
                }
            }
        }
    }

    #[test]
    fn a_wide_monitor_widens_the_unchosen_size_only() {
        for (monitor, size) in [((3440, 1440), (3440, 1440)), ((5120, 1440), (5120, 1440)), ((2560, 1080), (3414, 1440))] {
            assert_eq!(plan(Wish::Auto, HD, false, Some(monitor)), Plan::Wide(Some(size)));
            assert_eq!(plan(Wish::Auto, HD, true, Some(monitor)), Plan::Nothing, "a picked 16:9 size is used as it is");
            assert_eq!(plan(Wish::Auto, None, false, Some(monitor)), Plan::Wide(None), "the monitor's own");
            assert_eq!(plan(Wish::Off, HD, false, Some(monitor)), Plan::Nothing);
        }
    }

    #[test]
    fn every_offered_size_is_applied_exactly_when_picked() {
        let monitors = [(1920, 1080), (3440, 1440), (5120, 1440), (2560, 1600)];
        let choices = bogdy_game::settings::SETTINGS.iter().find(|s| s.key == "resolution").unwrap().choices;
        for c in choices {
            let size = bogdy_game::settings::output_choice(c.text).unwrap();
            for monitor in monitors {
                for wish in [Wish::Off, Wish::Auto, Wish::On] {
                    match plan(wish, Some(size), true, Some(monitor)) {
                        // The title's own list takes it without patches.
                        Plan::Nothing => assert!(bogdy_game::settings::title_lists(size.0, size.1), "{}", c.text),
                        Plan::Custom(got) => assert_eq!(got, size, "{}", c.text),
                        Plan::Wide(got) => assert_eq!(got, Some(size), "{}", c.text),
                    }
                }
            }
        }
    }

    #[test]
    fn on_matches_the_monitors_shape() {
        assert_eq!(plan(Wish::On, HD, false, Some((2560, 1600))), Plan::Wide(Some((2304, 1440))), "16:10");
        assert_eq!(plan(Wish::On, HD, false, Some((2560, 1440))), Plan::Wide(HD));
        assert_eq!(plan(Wish::On, None, false, None), Plan::Wide(None));
    }
}
