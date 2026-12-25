//! Ultrawide and any-resolution support, built into BOGDY.
//!
//! This is VI-Ultrawide v0.1.11 by outcome (<https://github.com/outcome/VI-Ultrawide>,
//! commit b97f616, MIT: `LICENSE` here), vendored as a library
//! with local changes for the options directory, image selection, and BOGDY's
//! Resolution option and memory budgets. Its `dxgi.dll` proxy, Wine check, test
//! pad and the workarounds for another host (0.1.10) are left out.
//!
//! [`start`] reads (or creates) `uw-options.ini` in the given folder and
//! starts the in-memory patcher, which waits for the title image to be mapped.
#![allow(unsafe_code, clippy::all)]
#[cfg(test)]
mod image_check;
mod options;
mod patches;
mod sys;
mod tiles;
mod window;

use std::path::PathBuf;

use sys::{SetEnvironmentVariableW, wide};

fn set_env(k: &str, v: &str) {
    unsafe { SetEnvironmentVariableW(wide(k).as_ptr(), wide(v).as_ptr()) };
}

/// What [`start`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    /// The resolution the title is patched for, when one is set (res_x/res_y or auto_res).
    pub res: Option<(u32, u32)>,
    /// UI target including hud_scale and the pause map adjustment.
    pub ui: Option<(u32, u32)>,
    /// BOGDY owns the heap, alias pool and back-buffer sizes.
    pub hosted: bool,
    /// True when any memory patch was asked for (and the patcher thread started).
    pub patching: bool,
    /// The options file.
    pub ini: PathBuf,
}

/// The primary monitor's size in pixels, DPI aware; None outside 640x360..7680x4320.
pub fn monitor() -> Option<(u32, u32)> {
    options::screen_size()
}

/// Whether a screen of this size is wider than 16:9 (beyond 1366x768's rounding): 17:9, 21:9, 32:9. 16:10 is not.
pub fn wider_than_16_9((w, h): (u32, u32)) -> bool {
    u64::from(w) * 100 > u64::from(h) * 185
}

/// A `lines`-high size in the monitor's shape: the monitor's own at its height, else an even width.
pub fn fitted((mw, mh): (u32, u32), lines: u32) -> (u32, u32) {
    if lines == mh || mh == 0 {
        return (mw, mh);
    }
    let even = |n: u64, d: u64| ((n + d) / (2 * d) * 2) as u32;
    let w = even(u64::from(mw) * u64::from(lines), u64::from(mh));
    if w > 7680 {
        return (7680, even(7680 * u64::from(mh), u64::from(mw)));
    }
    (w, lines)
}

fn resolve_options(
    custom: Option<(u32, u32)>,
    size: Option<(u32, u32)>,
    ini: impl FnOnce() -> options::Options,
) -> options::Options {
    if let Some(res) = custom {
        return options::Options { res: Some(res), hosted: true, ..Default::default() };
    }
    let mut o = ini();
    // The host's size takes the automatic one's place; the file's own res_x/res_y stay.
    if o.auto_sized && size.is_some() {
        o.res = size;
    }
    options::Options { hosted: patches::host_covers(&o), ..o }
}

/// Reads `uw-options.ini` in `dir` (created there on first start) and starts
/// the patcher and the borderless watcher it asks for. `game_dir` is the
/// title's folder, for the version check (its `MicrosoftGame.Config`).
/// Call once, before the title is mapped.
pub fn start(dir: PathBuf, game_dir: Option<PathBuf>) -> Started {
    start_at(dir, game_dir, None, None)
}

/// [`start`] uses BOGDY's pools where they cover the ini settings. With
/// an explicit `custom` size, always use BOGDY's pools and apply only
/// the resolution, aspect and UI patches at that size, for BOGDY's own
/// Resolution option asking for a size the title does not list (3440x1440 or 16:10).
/// `uw-options.ini` is then neither read nor made, and the back-buffer
/// block, the render-target heaps and the page pool are left to BOGDY
/// ([`options::Options::hosted`]). `size`, without `custom`, is used where
/// the ini leaves the resolution to the monitor (`auto_res`).
pub fn start_at(
    dir: PathBuf,
    game_dir: Option<PathBuf>,
    custom: Option<(u32, u32)>,
    size: Option<(u32, u32)>,
) -> Started {
    let _ = std::fs::create_dir_all(&dir);
    let _ = sys::DIR.set(dir.clone());
    if let Some(game) = game_dir
        && std::env::var_os("VICTORY_GAME_DIR").is_none()
    {
        set_env("VICTORY_GAME_DIR", &game.to_string_lossy());
    }
    patches::restore_exe();
    let o = resolve_options(custom, size, options::options);
    let ui = patches::ui_size(&o);
    if o.disable_upscaling != options::DisableUpscaling::Off {
        set_env("VICTORY_RENDER_SCALE", "1");
    }
    let patching = patches::wanted(&o) && {
        let o2 = o.clone();
        std::thread::Builder::new()
            .name("ultrawide-patcher".into())
            .spawn(move || patches::memory_patcher(o2))
            .is_ok()
    };
    if o.borderless != options::Borderless::Off {
        let (mode, res) = (o.borderless, o.res);
        std::thread::Builder::new()
            .name("ultrawide-window".into())
            .spawn(move || window::borderless_watcher(mode, res))
            .ok();
    }
    Started { res: o.res, ui, hosted: o.hosted, patching, ini: dir.join("uw-options.ini") }
}

/// BOGDY: whether the patches [`start_at`] asked for are in the game, for
/// sizing memory from them: true once every patch of its list is written
/// (waiting while they are being written); otherwise false, and the
/// patcher then writes none for the rest of the run (no late patch to a
/// size the host has already gone without). Call once the game image is
/// loaded, before what depends on the answer.
pub fn settle() -> bool {
    patches::GATE.settle()
}

/// The size the UI is laid out at for a `res` output with the default
/// `hud_scale`, including the pause map adjustment, which the Series S
/// UI plane's target is sized to:
/// BOGDY's back-buffer budget for a [`start_at`] `hosted` run makes room for it.
pub fn ui_size(res: (u32, u32)) -> (u32, u32) {
    let o = options::Options {
        res: Some(res),
        ..Default::default()
    };
    patches::ui_size(&o).unwrap_or(res)
}

#[cfg(test)]
mod tests {
    use super::{fitted, options, patches, resolve_options, wider_than_16_9};

    #[test]
    fn only_screens_wider_than_16_9_count_as_wide() {
        for s in [(2560, 1080), (3440, 1440), (3840, 1600), (3840, 1080), (5120, 1440), (5120, 2160), (4096, 2160)] {
            assert!(wider_than_16_9(s), "{s:?}");
        }
        for s in [(1920, 1080), (2560, 1440), (3840, 2160), (1366, 768), (1360, 768), (1920, 1200), (2560, 1600), (1280, 1024)] {
            assert!(!wider_than_16_9(s), "{s:?}");
        }
    }

    #[test]
    fn a_size_takes_the_monitors_shape_at_its_lines() {
        assert_eq!(fitted((3440, 1440), 1440), (3440, 1440), "21:9 at its own lines");
        assert_eq!(fitted((3440, 1440), 1080), (2580, 1080));
        assert_eq!(fitted((2560, 1080), 1440), (3414, 1440));
        assert_eq!(fitted((5120, 1440), 1080), (3840, 1080), "32:9");
        assert_eq!(fitted((3840, 1600), 1440), (3456, 1440));
        assert_eq!(fitted((2560, 1600), 1440), (2304, 1440), "16:10");
        assert_eq!(fitted((2560, 1440), 1440), (2560, 1440), "16:9 keeps its sizes");
        assert_eq!(fitted((1920, 1080), 1440), (2560, 1440));
        assert_eq!(fitted((5120, 1440), 2400), (7680, 2160), "capped at 7680 wide");
    }

    #[test]
    fn the_hosts_size_replaces_only_the_automatic_one() {
        let auto = || options::Options { res: Some((3440, 1440)), auto_sized: true, ..Default::default() };
        assert_eq!(resolve_options(None, Some((2580, 1080)), auto).res, Some((2580, 1080)));
        assert_eq!(resolve_options(None, None, auto).res, Some((3440, 1440)));
        let set = || options::Options { res: Some((3440, 1440)), ..Default::default() };
        assert_eq!(resolve_options(None, Some((2580, 1080)), set).res, Some((3440, 1440)), "res_x/res_y stay");
    }

    #[test]
    fn every_aspect_gets_a_ui_in_its_own_shape() {
        for res in [(1920, 1200), (2560, 1600), (2560, 1080), (3440, 1440), (3840, 1600), (3840, 1080), (5120, 1440), (5120, 2160)] {
            let (w, h) = crate::ui_size(res);
            let (want, got) = (f64::from(res.0) / f64::from(res.1), f64::from(w) / f64::from(h));
            assert!((want - got).abs() < 0.002, "{res:?}: UI {w}x{h}");
            assert!(w >= res.0 && h >= res.1, "{res:?}: UI {w}x{h} smaller than the picture");
        }
    }

    #[test]
    fn toggle_path_is_hosted_while_preserving_ini_options() {
        let ini_opts = options::Options {
            res: Some((3440, 1440)),
            fov: Some(1.15),
            hud_scale: Some(0.8),
            loading_fill: true,
            hosted: false,
            ..Default::default()
        };
        let resolved = resolve_options(None, None, || ini_opts);
        assert!(resolved.hosted);
        assert_eq!(resolved.res, Some((3440, 1440)));
        assert_eq!(resolved.fov, Some(1.15));
        assert_eq!(resolved.hud_scale, Some(0.8));
        assert!(resolved.loading_fill);
        assert_eq!(patches::ui_size(&resolved), Some((6450, 2700)));
    }

    #[test]
    fn oversized_ui_keeps_the_mods_pools_and_scale() {
        let resolved = resolve_options(None, None, || options::Options {
            res: Some((5120, 2160)),
            hud_scale: Some(0.8),
            ..Default::default()
        });
        assert!(!resolved.hosted);
        assert_eq!(patches::ui_size(&resolved), Some((6400, 2700)));
    }

    #[test]
    fn explicit_hosted_size_ignores_ini_options() {
        let mut called = false;
        let resolved = resolve_options(Some((2560, 1600)), None, || {
            called = true;
            options::Options { res: Some((3440, 1440)), ..Default::default() }
        });
        assert!(!called);
        assert!(resolved.hosted);
        assert_eq!(resolved.res, Some((2560, 1600)));
        assert_eq!(resolved.hud_scale, None);
        assert_eq!(patches::ui_size(&resolved), Some((3840, 2400)));
    }
}
