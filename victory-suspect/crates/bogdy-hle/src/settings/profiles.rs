//! Beside the settings file: the last settings that held a stretch of play
//! (`settings.stable.ini`), the player's own profiles
//! (`profiles\personal-N.ini`), and starting a run from the first.
//!
//! They are settings files like the one they come from. Nothing here puts a
//! value in force: the menu stages what differs and the player applies it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bogdy_game::settings::{Page, Setting};

use super::{Opt, Pick, State, file, parse, read_settings, save};

/// How long the game runs with the same settings before they count as stable.
const STABLE_AFTER: Duration = Duration::from_secs(300);
/// The player's own profiles.
pub(super) const SLOTS: usize = 3;

pub(super) fn stable_path(settings: &Path) -> PathBuf {
    settings.with_file_name("settings.stable.ini")
}

pub(super) fn slot_path(settings: &Path, slot: usize) -> PathBuf {
    settings.with_file_name("profiles").join(format!("personal-{}.ini", slot + 1))
}

/// `SUSPECT_SETTINGS_FROM=stable`: this start takes the last stable settings in
/// place of the file's, which is kept beside them (`settings.before.ini`). The
/// way back where the game does not start with a change and F10 is out of reach.
pub(super) fn start_from(settings: &Path) {
    if std::env::var("SUSPECT_SETTINGS_FROM").is_ok_and(|v| v.trim().eq_ignore_ascii_case("stable")) {
        match restore(settings) {
            Ok(()) => println!("settings       the last stable settings taken (SUSPECT_SETTINGS_FROM); the former ones are in settings.before.ini"),
            Err(e) => tracing::warn!(%e, "settings: no stable settings to start from, the file is left as it is"),
        }
    }
}

fn restore(settings: &Path) -> std::io::Result<()> {
    let stable = read_settings(&stable_path(settings))?.ok_or(std::io::ErrorKind::NotFound)?;
    let now = read_settings(settings)?;
    if now.as_deref() == Some(stable.as_str()) {
        return Ok(());
    }
    if let Some(now) = &now {
        std::fs::write(settings.with_file_name("settings.before.ini"), now)?;
    }
    save(settings, now.as_deref(), &stable)
}

/// The choices a settings file says, for the rows of `opts`: an index into
/// them and the pick (a key it does not have: the default).
pub(super) fn picks(opts: &[Opt], path: &Path) -> Option<Vec<(usize, Pick)>> {
    let file = file::File::parse(&read_settings(path).ok()??);
    Some(
        opts.iter()
            .enumerate()
            .filter(|(_, o)| o.def.in_menu() && !o.def.read_only())
            .map(|(i, o)| {
                let said = file.entries().filter(|e| e.key == o.def.key).last();
                (i, said.and_then(|e| parse(o.def, e.value)).flatten())
            })
            .collect(),
    )
}

/// What a profile holds: the picture's and the performance's rows. Not the
/// screen's (its size, mode and HDR), the language, the controller or the
/// monitor, which do not go with a profile.
pub(super) fn in_profile(def: &Setting) -> bool {
    const SCREEN: [&str; 8] =
        ["resolution", "picture_mode", "display_mode", "hdr", "ultrawide", "language", "discord_presence", "skip_intro"];
    let page = matches!(def.page, Page::Picture | Page::Textures | Page::RayTracing);
    def.in_menu() && !def.read_only() && ((page && !SCREEN.contains(&def.key)) || matches!(def.key, "vram_zones" | "texture_thinning"))
}

/// Keeps the chosen values of a profile's rows as the player's profile `slot`.
pub(super) fn keep_slot(s: &State, slot: usize) -> std::io::Result<()> {
    let path = slot_path(&s.path, slot);
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let mut text = file::File::parse("; VIctory Suspect: a profile of the player's.\n");
    for o in s.opts.iter().filter(|o| in_profile(o.def)) {
        text.set(o.def.key, o.wanted.map_or("default", |i| o.def.choices[i].text), o.def.page);
    }
    let before = read_settings(&path)?;
    save(&path, before.as_deref(), &text.text())
}

/// How long this run has played with the same settings.
#[derive(Default)]
pub(super) struct Watch {
    last: Option<Instant>,
    played: Duration,
    kept: bool,
}

impl Watch {
    /// The settings changed: the stretch begins anew.
    pub(super) fn restart(&mut self) {
        *self = Watch { last: self.last, ..Watch::default() };
    }

    /// A second or so passed, with frames shown or not; `true` once, when the
    /// stretch is long enough.
    fn step(&mut self, now: Instant, playing: bool) -> bool {
        let Some(last) = self.last.replace(now) else { return false };
        if playing {
            self.played += now.saturating_duration_since(last).min(Duration::from_secs(2));
        }
        if self.kept || self.played < STABLE_AFTER {
            return false;
        }
        self.kept = true;
        true
    }

    fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(1))
    }
}

/// At each poll of the input: once a second, counts the play; after
/// [`STABLE_AFTER`] of it the settings in force are written as the stable ones,
/// by a thread of its own.
pub(super) fn tick(s: &mut State) {
    let now = Instant::now();
    if !s.menu.stable.due(now) {
        return;
    }
    // A card past its last line is not a stable run, whatever it lasted.
    let playing = bogdy_gpu::metrics::last_second().is_some() && bogdy_gpu::vramzones::now() != bogdy_gpu::vramzones::Zone::Critical;
    if !s.menu.stable.step(now, playing) {
        return;
    }
    let (path, text) = (stable_path(&s.path), stable_text(s));
    let _ = std::thread::Builder::new().name("suspect-settings".into()).spawn(move || {
        let written = read_settings(&path).and_then(|before| {
            if before.as_deref() == Some(text.as_str()) { Ok(()) } else { save(&path, before.as_deref(), &text) }
        });
        match written {
            Ok(()) => tracing::info!("settings: kept as the last stable ones ({} minutes of play)", STABLE_AFTER.as_secs() / 60),
            Err(e) => tracing::warn!(%e, "settings: the stable ones are not kept"),
        }
    });
}

/// The file with what this run really ran with: not a change that waits for
/// the next start, nor one the launcher gave for this start alone.
fn stable_text(s: &State) -> String {
    let mut out = file::File::parse(&s.file.text());
    for o in s.opts.iter().filter(|o| o.env.is_none() && !o.def.read_only()) {
        let said = s.file.entries().filter(|e| e.key == o.def.key).last().and_then(|e| parse(o.def, e.value)).flatten();
        if said != o.running {
            out.set(o.def.key, o.running.map_or("default", |i| o.def.choices[i].text), o.def.page);
        }
    }
    out.text()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{menu, options};

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("suspect-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root.join("settings.ini")
    }

    fn state(path: &Path, text: &str) -> State {
        std::fs::write(path, text).unwrap();
        let file = file::File::parse(text);
        let opts = options(path, &file);
        State { path: path.to_owned(), file, opts, menu: menu::Menu::default(), manager: None, live: false, applied: false }
    }

    #[test]
    fn should_call_stable_only_five_minutes_of_play_with_the_same_settings() {
        let (mut w, start) = (Watch::default(), Instant::now());
        let at = |s: u64| start + Duration::from_secs(s);
        for s in 0..300 {
            assert!(!w.step(at(s), true), "second {s}");
        }
        w.restart();
        assert!(!w.step(at(300), true));
        // A load of ten minutes is not play.
        assert!(!w.step(at(900), false));
        let told: Vec<u64> = (901..1400).filter(|&s| w.step(at(s), true)).collect();
        assert_eq!(told, [1199]);
    }

    /// A change that waits for the next start has not been tried: the stable
    /// file has what ran.
    #[test]
    fn should_keep_what_ran_and_not_what_waits() {
        let path = folder("stable");
        let mut s = state(&path, "[picture]\n; mine\nupscaler = dlss\nfuture_key = 7\n");
        let o = s.opts.iter().position(|o| o.def.key == "upscaler").unwrap();
        s.file.set("upscaler", "off", Page::Picture);
        s.opts[o].wanted = s.opts[o].def.choices.iter().position(|c| c.text == "off");
        let text = stable_text(&s);
        assert!(text.contains("upscaler = dlss") && text.contains("; mine") && text.contains("future_key = 7"), "{text}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_restore_the_stable_file_and_keep_the_former_one() {
        let path = folder("restore");
        std::fs::write(&path, "[picture]\nupscaler = fsr\n").unwrap();
        assert!(restore(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[picture]\nupscaler = fsr\n");
        std::fs::write(stable_path(&path), "[picture]\nupscaler = dlss\n").unwrap();
        restore(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[picture]\nupscaler = dlss\n");
        assert_eq!(std::fs::read_to_string(path.with_file_name("settings.before.ini")).unwrap(), "[picture]\nupscaler = fsr\n");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_read_a_profile_back_without_the_screen_or_the_language() {
        let path = folder("slot");
        let s = state(&path, "[picture]\nupscaler_mode = quality\nresolution = 2560x1440\nlanguage = es\n[textures]\ntexture_detail = full\n");
        keep_slot(&s, 1).unwrap();
        let text = std::fs::read_to_string(slot_path(&path, 1)).unwrap();
        assert!(text.contains("upscaler_mode = quality") && text.contains("texture_detail = full"), "{text}");
        assert!(!text.contains("resolution") && !text.contains("language"), "{text}");
        let read = picks(&s.opts, &slot_path(&path, 1)).unwrap();
        for (o, pick) in read.into_iter().filter(|&(o, _)| in_profile(s.opts[o].def)) {
            assert_eq!(pick, s.opts[o].wanted, "{}", s.opts[o].def.key);
        }
        assert!(picks(&s.opts, &slot_path(&path, 0)).is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
