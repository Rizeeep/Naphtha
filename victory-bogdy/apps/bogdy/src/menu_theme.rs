//! Bogdy Menu's look on a new install: the package carries the theme
//! `victory_deluxe.ini` with its pictures, and a player who never chose a
//! look starts with it. The menu keeps its choice in
//! `mods/BogdyMenu/settings.ini`, as `theme_file` or, for the looks built in,
//! `accent`; a file that names either is the player's and is never touched.
//!
//! The launcher has a copy of the player's menu settings and puts it only
//! into a version without a `settings.ini`. Where it may still have one to
//! bring, none is written here: it would take his one's place.

use std::io;
use std::path::Path;

const THEME: &str = "victory_deluxe.ini";
/// The theme as the package brings it. Turning the menu off in the launcher
/// deletes its folder, and the launcher's copy of the menu has no such theme.
const FILES: [(&str, &[u8]); 4] = [
    ("victory_deluxe/banner.jpg", include_bytes!("../../../packaging/bogdy-menu-theme/victory_deluxe/banner.jpg")),
    ("victory_deluxe/logo.png", include_bytes!("../../../packaging/bogdy-menu-theme/victory_deluxe/logo.png")),
    ("victory_deluxe/select.png", include_bytes!("../../../packaging/bogdy-menu-theme/victory_deluxe/select.png")),
    (THEME, include_bytes!("../../../packaging/bogdy-menu-theme/victory_deluxe.ini")),
];
/// The launcher's notes in a version's mods folder: what the package brought,
/// and what its starts put in (a line `carried` once the player's files of
/// the version played before were taken).
const INSTALLED: &str = ".victory-launcher-packaged-menu.txt";
const DELIVERED: &str = ".victory-launcher-bogdy-menu.txt";

/// Whether `line` is `key = value`, the key in any case.
fn names(line: &str, key: &str) -> bool {
    line.split_once('=').is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(key))
}

/// The settings with the theme added; `None` when the player already has a
/// look (even an empty choice), or any settings of a menu that has run: it
/// writes `accent` at its first save.
fn themed(settings: &str) -> Option<String> {
    if settings.trim_start_matches('\u{feff}').lines().any(|l| names(l, "theme_file") || names(l, "accent")) {
        return None;
    }
    let mut out = settings.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("theme_file={THEME}\n"));
    Some(out)
}

/// Whether the launcher may still have menu settings of the player's for
/// `mods`: `copies` is its folder of menus (`None`: not known where), there
/// only on a PC where it was used. Before launcher 2.5.0 no start says
/// `carried`, so the answer stays yes.
fn launcher_may_bring(mods: &Path, copies: Option<&Path>) -> bool {
    let delivered = std::fs::read_to_string(mods.join(DELIVERED)).ok();
    let used = delivered.is_some() || mods.join(INSTALLED).exists() || copies.is_none_or(Path::exists);
    let all_in = delivered.is_some_and(|note| note.lines().any(|l| l.trim() == "carried"));
    used && !(all_in && copies.is_some_and(|dir| !dir.join("menu-bogdy/BogdyMenu/settings.ini").exists()))
}

/// Puts the theme's files back where the player's settings name it and its
/// file is gone. `true` if it did.
fn restore(mods: &Path) -> io::Result<bool> {
    let folder = mods.join("BogdyMenu");
    let themes = folder.join("themes");
    if !mods.join("BogdyMenu.asi").is_file() || themes.join(THEME).exists() {
        return Ok(false);
    }
    let settings = match std::fs::read_to_string(folder.join("settings.ini")) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let named = |l: &str| names(l, "theme_file") && l.split_once('=').is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case(THEME));
    if !settings.trim_start_matches('\u{feff}').lines().any(named) {
        return Ok(false);
    }
    std::fs::create_dir_all(themes.join("victory_deluxe"))?;
    // The theme's own file last: with it there, nothing is missing.
    for (name, bytes) in FILES {
        if !themes.join(name).exists() {
            std::fs::write(themes.join(name), bytes)?;
        }
    }
    Ok(true)
}

/// Gives the menu in the mods folder `mods` its first look. `true` if it
/// wrote it. Without the theme's file or the menu there, nothing is done, nor
/// where no settings are and the launcher may bring them.
fn seed(mods: &Path, copies: Option<&Path>) -> io::Result<bool> {
    let folder = mods.join("BogdyMenu");
    if !mods.join("BogdyMenu.asi").is_file() || !folder.join("themes").join(THEME).is_file() {
        return Ok(false);
    }
    let settings = folder.join("settings.ini");
    let text = match std::fs::read_to_string(&settings) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if launcher_may_bring(mods, copies) {
                return Ok(false);
            }
            String::new()
        }
        Err(error) => return Err(error),
    };
    let Some(new) = themed(&text) else { return Ok(false) };
    // Beside it first: the player's file is whole at every moment.
    let beside = folder.join(format!("settings.ini.{}.new", std::process::id()));
    std::fs::write(&beside, new)
        .and_then(|()| std::fs::rename(&beside, &settings))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&beside);
        })?;
    Ok(true)
}

/// [`restore`] and [`seed`] for each folder mods are read from, before any is
/// loaded.
pub fn seed_all(folders: &[std::path::PathBuf]) {
    let copies = std::env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("VIctoryBogdy").join("mods"));
    for mods in folders {
        match restore(mods) {
            Ok(true) => tracing::info!(mods = %mods.display(), theme = THEME, "Bogdy Menu: theme put back"),
            Ok(false) => {}
            Err(error) => tracing::warn!(mods = %mods.display(), %error, "Bogdy Menu: theme not put back"),
        }
        match seed(mods, copies.as_deref()) {
            Ok(true) => tracing::info!(mods = %mods.display(), theme = THEME, "Bogdy Menu: first look set"),
            Ok(false) => {}
            Err(error) => tracing::warn!(mods = %mods.display(), %error, "Bogdy Menu: first look not set"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_who_chose_a_look_keeps_it() {
        assert_eq!(themed("").as_deref(), Some("theme_file=victory_deluxe.ini\n"));
        assert_eq!(themed("menu_x=0.1").as_deref(), Some("menu_x=0.1\ntheme_file=victory_deluxe.ini\n"));
        for chosen in ["theme_file=bogdy_neon_rosa.ini\n", "accent=3\ntheme_file=\n", "a=1\r\n Accent = 0\r\n", "\u{feff}theme_file=x.ini"] {
            assert_eq!(themed(chosen), None, "{chosen:?}");
        }
    }

    #[test]
    fn the_first_look_is_written_once_and_only_with_the_theme_there() {
        let mods = std::env::temp_dir().join(format!("bogdy-menu-theme-{}", std::process::id()));
        let folder = mods.join("BogdyMenu");
        let no_launcher = mods.join("no launcher");
        std::fs::create_dir_all(folder.join("themes")).unwrap();
        std::fs::write(mods.join("BogdyMenu.asi"), "").unwrap();
        assert!(!seed(&mods, Some(&no_launcher)).unwrap(), "no theme in the package");
        std::fs::write(folder.join("themes").join(THEME), "name = VIctory Deluxe\n").unwrap();
        std::fs::rename(mods.join("BogdyMenu.asi"), mods.join("menu.off")).unwrap();
        assert!(!seed(&mods, Some(&no_launcher)).unwrap(), "no menu");
        assert!(!folder.join("settings.ini").exists());
        std::fs::rename(mods.join("menu.off"), mods.join("BogdyMenu.asi")).unwrap();
        assert!(seed(&mods, Some(&no_launcher)).unwrap());
        assert_eq!(std::fs::read_to_string(folder.join("settings.ini")).unwrap(), "theme_file=victory_deluxe.ini\n");
        assert!(!seed(&mods, Some(&no_launcher)).unwrap(), "chosen by now");
        std::fs::write(folder.join("settings.ini"), "accent=2\ntheme_file=mine.ini\n").unwrap();
        assert!(!seed(&mods, Some(&no_launcher)).unwrap());
        assert_eq!(std::fs::read_to_string(folder.join("settings.ini")).unwrap(), "accent=2\ntheme_file=mine.ini\n");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "nothing left beside");
        std::fs::remove_dir_all(mods).unwrap();
    }

    /// Mods folder and launcher's folder of a test, the theme's package in.
    fn pc(name: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("bogdy-menu-theme-{name}-{}", std::process::id()));
        let (mods, copies) = (root.join("version/mods"), root.join("launcher"));
        std::fs::create_dir_all(mods.join("BogdyMenu/themes")).unwrap();
        std::fs::write(mods.join("BogdyMenu.asi"), "").unwrap();
        std::fs::write(mods.join("BogdyMenu/themes").join(THEME), "").unwrap();
        (root, mods, copies)
    }

    #[test]
    fn play_cmd_before_the_launcher_leaves_the_place_of_the_players_settings_free() {
        let (root, mods, copies) = pc("launcher");
        let settings = mods.join("BogdyMenu/settings.ini");
        assert!(!seed(&mods, None).unwrap(), "unknown whether there is a launcher");
        // Installed by the launcher, or by one before 2.5.0, which notes nothing.
        std::fs::write(mods.join(INSTALLED), "").unwrap();
        assert!(!seed(&mods, Some(&copies)).unwrap());
        std::fs::remove_file(mods.join(INSTALLED)).unwrap();
        let his = copies.join("menu-bogdy/BogdyMenu/settings.ini");
        std::fs::create_dir_all(his.parent().unwrap()).unwrap();
        std::fs::write(&his, "menu_key=F3\n").unwrap();
        assert!(!seed(&mods, Some(&copies)).unwrap());
        // His settings of the version before not taken yet; then a copy that did not reach this one.
        std::fs::write(mods.join(DELIVERED), "BogdyMenu.asi 00\r\nViceHook.dll 00").unwrap();
        assert!(!seed(&mods, Some(&copies)).unwrap());
        std::fs::write(mods.join(DELIVERED), "BogdyMenu.asi 00\r\ncarried").unwrap();
        assert!(!seed(&mods, Some(&copies)).unwrap());
        assert!(!settings.exists());
        // The launcher's start is done and it has none of his: a first look.
        std::fs::remove_file(&his).unwrap();
        assert!(seed(&mods, Some(&copies)).unwrap());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "theme_file=victory_deluxe.ini\n");
        // Settings the launcher brought, without a look: his lines stay.
        std::fs::write(&settings, "menu_key=F3\n").unwrap();
        assert!(seed(&mods, Some(&copies)).unwrap());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "menu_key=F3\ntheme_file=victory_deluxe.ini\n");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_theme_is_back_after_the_menu_was_off_only_for_who_uses_it() {
        let (root, mods, _) = pc("off-on");
        let (folder, themes) = (mods.join("BogdyMenu"), mods.join("BogdyMenu/themes"));
        std::fs::remove_dir_all(&themes).unwrap();
        assert!(!restore(&mods).unwrap(), "no settings");
        std::fs::write(folder.join("settings.ini"), "accent=1\ntheme_file=mine.ini\n").unwrap();
        assert!(!restore(&mods).unwrap() && !themes.exists(), "another theme");
        std::fs::write(folder.join("settings.ini"), "accent=1\ntheme_file=victory_deluxe.ini\n").unwrap();
        assert!(restore(&mods).unwrap());
        for (name, bytes) in FILES {
            assert_eq!(std::fs::read(themes.join(name)).unwrap(), bytes, "{name}");
        }
        std::fs::write(themes.join(THEME), "his own colours").unwrap();
        assert!(!restore(&mods).unwrap());
        assert_eq!(std::fs::read_to_string(themes.join(THEME)).unwrap(), "his own colours");
        std::fs::remove_dir_all(root).unwrap();
    }
}
