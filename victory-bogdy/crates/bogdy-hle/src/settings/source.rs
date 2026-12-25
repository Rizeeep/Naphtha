//! V3.0: one source of settings (`docs/settings-v3.md`). settings.ini is the
//! only place a value lives; this module gives the other views what they need:
//!
//! - the schema (`settings.schema.json`), generated from `bogdy_game::settings::SETTINGS`
//!   and the locales, so a row added to the table shows up in the launcher, in F10
//!   and in Bogdy Menu with nothing else to write;
//! - the values in force (`effective.json`): value, origin, lock, pending;
//! - get / set from outside the menu (Bogdy Menu's exports, the launcher's
//!   `settings.request` while the game runs), through the same path as an F10 change;
//! - a watcher of the data folder: the request file, and settings.ini edited by
//!   another program while the game runs.
//!
//! Plain files only, so the channel is the same on Windows, Wine/Proton and Linux.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use bogdy_game::settings::{Page, SETTINGS, Setting, Vendor, When};

use super::{Opt, State, file, menu, parse, read_settings, state};

/// The schema's format version.
pub const SCHEMA_VERSION: u32 = 1;
/// The engine line the schema is for.
pub const ENGINE_LINE: &str = "3.1.1";
pub const SCHEMA_FILE: &str = "settings.schema.json";
pub const EFFECTIVE_FILE: &str = "effective.json";
pub const REQUEST_FILE: &str = "settings.request";
/// How often the watcher looks at the data folder.
const POLL: Duration = Duration::from_millis(300);

/// The views' languages; every row has its label and description in each.
pub const LANGUAGES: [&str; 2] = ["en", "es"];

/// effective.json is out of date (a change was made).
static DIRTY: AtomicBool = AtomicBool::new(false);
/// What the last request file asked for: applied and refused lines.
static LAST_REQUEST: Mutex<Option<(Vec<String>, Vec<String>)>> = Mutex::new(None);

/// A change was made: effective.json is written again at the watcher's next look.
pub(super) fn effective_changed() {
    DIRTY.store(true, Ordering::Release);
}

// ---- JSON (no dependency: the texts are short and ours) ----

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn opt_str(text: Option<&str>) -> String {
    text.map_or_else(|| "null".to_owned(), esc)
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

fn strings<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    list(items.into_iter().map(esc))
}

// ---- The schema ----

/// A row's label in language `tag` (`None`: the catalog has none; English is the table's).
pub fn label_in(def: &Setting, tag: &str) -> Option<&'static str> {
    if tag == "en" {
        return Some(def.label);
    }
    bogdy_core::i18n::lookup_exact(tag, &format!("setting.{}.label", def.key))
}

/// A row's description in language `tag` (`None`: the catalog has none).
pub fn about_in(def: &Setting, tag: &str) -> Option<&'static str> {
    if tag == "en" {
        return Some(def.about);
    }
    bogdy_core::i18n::lookup_exact(tag, &format!("setting.{}.about", def.key))
}

/// A value's words in language `tag`, as F10 shows it where it has its own.
fn value_label(def: &Setting, value: &str, tag: &str) -> String {
    let id = value.to_ascii_lowercase().replace([' ', '-'], "_");
    let keys = if def.key == "picture_mode" {
        [format!("menu.choice.picture_mode.{id}"), String::new()]
    } else {
        [format!("menu.value.{id}"), format!("menu.choice.{id}")]
    };
    let find = |tag| keys.iter().find_map(|key| bogdy_core::i18n::lookup_exact(tag, key));
    find(tag).or_else(|| find("en")).unwrap_or(value).to_owned()
}

/// The group (F10's category) of a row, by its id.
pub fn group_of(def: &Setting) -> &'static str {
    group_id(menu::CATEGORIES[menu::category(def)].0)
}

/// `menu.cat.display` -> `display`.
fn group_id(locale_key: &'static str) -> &'static str {
    locale_key.rsplit('.').next().unwrap_or(locale_key)
}

fn apply_name(when: When) -> (&'static str, Option<&'static str>) {
    match when {
        When::Now => ("live", None),
        When::Reset => ("reset", None),
        When::Start(why) => ("restart", Some(why)),
    }
}

fn section(page: Page) -> &'static str {
    file::section(page)
}

fn setting_json(def: &Setting) -> String {
    let values: Vec<&str> = def.choices.iter().map(|c| c.text).collect();
    // V3.0 C: the schema writes the offers with the experimental frame
    // generation switches at their defaults (2x at most), so that it is the
    // same whatever environment writes it; 3x/4x are unlocked live by the rows
    // `fsr_fg_generated` / `fg_own_multi` (`Setting::offers`, checked on set).
    let offered: Vec<&str> = (0..def.choices.len())
        .filter(|&i| def.offers_with(i, Vendor::Amd, 1))
        .map(|i| def.choices[i].text)
        .collect();
    let pair = |f: fn(&Setting, &str) -> Option<&'static str>| {
        format!(
            "{{{}}}",
            LANGUAGES.iter().map(|tag| format!("{}: {}", esc(tag), esc(f(def, tag).unwrap_or(def.label)))).collect::<Vec<_>>().join(", ")
        )
    };
    let label = format!(
        "{{{}}}",
        LANGUAGES.iter().map(|tag| format!("{}: {}", esc(tag), esc(label_in(def, tag).unwrap_or(def.label)))).collect::<Vec<_>>().join(", ")
    );
    let about = pair(about_in);
    let value_labels = format!(
        "{{{}}}",
        LANGUAGES
            .iter()
            .map(|tag| {
                let words = values.iter().map(|v| format!("{}: {}", esc(v), esc(&value_label(def, v, tag)))).collect::<Vec<_>>();
                format!("{}: {{{}}}", esc(tag), words.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", ")
    );
    let implies = format!(
        "{{{}}}",
        values
            .iter()
            .filter_map(|v| {
                let sets = bogdy_game::settings::preset_sets(def.key, v);
                (!sets.is_empty()).then(|| {
                    format!("{}: {{{}}}", esc(v), sets.iter().map(|(k, x)| format!("{}: {}", esc(k), esc(x))).collect::<Vec<_>>().join(", "))
                })
            })
            .collect::<Vec<_>>()
            .join(", ")
    );
    let (apply, why) = apply_name(def.when);
    let vendor = match def.vendor() {
        Vendor::Amd => Some("amd"),
        Vendor::Any => None,
    };
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"key\": {}, \"group\": {}, \"section\": {}, \"label\": {label}, \"about\": {about}, \"type\": {}, \
         \"values\": {}, \"value_labels\": {value_labels}, \"offers\": {{\"amd\": {}}}, \"default\": \"default\", \
         \"layer_default\": {}, \"apply\": {}, \"restart_reason\": {}, \"prepare\": {}, \"requires\": {{\"vendor\": {}, \"rt\": {}}}, \
         \"force_env\": {}, \"alias_env\": {}, \"views\": {}, \"level\": {}, \"read_only\": {}, \"implies\": {implies}}}",
        esc(def.key),
        esc(group_of(def)),
        esc(section(def.page)),
        esc(if def.read_only() { "info" } else { "choice" }),
        strings(values.iter().copied()),
        strings(offered),
        opt_str(def.target.layer_default()),
        esc(apply),
        opt_str(why),
        def.needs_prepare(),
        opt_str(vendor),
        def.needs_rt(),
        esc(&super::force_var(def.key)),
        opt_str(def.env),
        strings(def.views().iter().copied()),
        esc(def.level().name()),
        def.read_only(),
    );
    out
}

/// The schema of every row (`docs/settings-v3.md`), one row a line.
pub fn schema_json() -> String {
    let groups = menu::CATEGORIES
        .iter()
        .map(|&(key, en, _, _)| {
            let es = bogdy_core::i18n::lookup_exact("es", key).unwrap_or(en);
            format!("    {{\"id\": {}, \"label\": {{\"en\": {}, \"es\": {}}}}}", esc(group_id(key)), esc(en), esc(es))
        })
        .collect::<Vec<_>>()
        .join(",\n");
    let rows = SETTINGS.iter().map(|d| format!("    {}", setting_json(d))).collect::<Vec<_>>().join(",\n");
    format!(
        "{{\n  \"schema\": {SCHEMA_VERSION},\n  \"engine\": {},\n  \"file\": \"settings.ini\",\n  \"groups\": [\n{groups}\n  ],\n  \"settings\": [\n{rows}\n  ]\n}}\n",
        esc(ENGINE_LINE)
    )
}

// ---- The values in force ----

fn choice_text(opt: &Opt, pick: super::Pick) -> &'static str {
    pick.map_or("default", |i| opt.def.choices[i].text)
}

/// One row's value in force, where it comes from, and what fixes it.
fn entry_json(s: &State, o: usize) -> String {
    let opt = &s.opts[o];
    let (value, origin) = if let Some((text, _)) = &opt.env {
        (text.clone(), "forced")
    } else if let Some(v) = opt.raised() {
        (opt.number(v), "preset")
    } else if let Some(i) = opt.running {
        (opt.def.choices[i].text.to_owned(), "file")
    } else if let Some((text, v)) = &opt.suggested {
        (if opt.def.read_only() { text.clone() } else { opt.number(*v) }, "suggested")
    } else if let Some((_, v)) = opt.preset.or(opt.layer) {
        (opt.number(v), "preset")
    } else {
        (opt.def.target.layer_default().map_or_else(|| opt.title.map_or_else(|| "default".to_owned(), |v| opt.number(v)), str::to_owned), "default")
    };
    let lock = if let Some((text, _)) = &opt.env {
        Some(if super::single_source() {
            format!("{}={text} (this session)", super::force_var(opt.def.key))
        } else {
            format!("{}={text} (environment)", opt.def.env.unwrap_or_default())
        })
    } else if opt.def.read_only() {
        Some(format!("read only ({})", opt.def.env.unwrap_or("the engine")))
    } else {
        None
    };
    let (apply, _) = apply_name(menu::effective(s, o, opt.wanted));
    format!(
        "{}: {{\"file\": {}, \"value\": {}, \"origin\": {}, \"lock\": {}, \"pending\": {}, \"apply\": {}}}",
        esc(opt.def.key),
        esc(choice_text(opt, opt.wanted)),
        esc(&value),
        esc(origin),
        opt_str(lock.as_deref()),
        menu::pending(s, o),
        esc(apply)
    )
}

fn effective_of(s: &State) -> String {
    let rows = (0..s.opts.len()).map(|o| format!("    {}", entry_json(s, o))).collect::<Vec<_>>().join(",\n");
    let last = LAST_REQUEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let last = last.map_or_else(
        || "null".to_owned(),
        |(ok, refused)| format!("{{\"ok\": {}, \"refused\": {}}}", strings(ok.iter().map(String::as_str)), strings(refused.iter().map(String::as_str))),
    );
    let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    format!(
        "{{\n  \"schema\": {SCHEMA_VERSION},\n  \"pid\": {},\n  \"written_ms\": {ms},\n  \"single_source\": {},\n  \"settings\": {{\n{rows}\n  }},\n  \"last_request\": {last}\n}}\n",
        std::process::id(),
        super::single_source()
    )
}

/// The values in force (effective.json's text); `None` before the settings are loaded.
pub fn list_json() -> Option<String> {
    state().as_ref().map(effective_of)
}

/// The file's value of row `key` (`default` or a choice's text); `None` for an
/// unknown row or before the settings are loaded.
pub fn get(key: &str) -> Option<String> {
    let guard = state();
    let s = guard.as_ref()?;
    let opt = s.opts.iter().find(|o| o.def.key == key)?;
    Some(choice_text(opt, opt.wanted).to_owned())
}

/// What a [`set`] did (the export's return value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum SetOutcome {
    Now = 0,
    Reset = 1,
    NextStart = 2,
    UnknownKey = -1,
    BadValue = -2,
    Forced = -3,
    ReadOnly = -4,
    NotLoaded = -5,
    NotSaved = -6,
}

impl SetOutcome {
    pub fn ok(self) -> bool {
        (self as i32) >= 0
    }

    fn why(self) -> &'static str {
        match self {
            SetOutcome::Now => "applied",
            SetOutcome::Reset => "applied by a frame reset",
            SetOutcome::NextStart => "saved for the next start",
            SetOutcome::UnknownKey => "unknown setting",
            SetOutcome::BadValue => "value not taken",
            SetOutcome::Forced => "forced this session",
            SetOutcome::ReadOnly => "read only",
            SetOutcome::NotLoaded => "settings not loaded",
            SetOutcome::NotSaved => "settings.ini could not be saved",
        }
    }
}

/// Row `key` becomes `value` (`default` or a choice's text or number), saved to
/// settings.ini and given to the game exactly as an F10 change is.
pub fn set(key: &str, value: &str) -> SetOutcome {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return SetOutcome::NotLoaded };
    set_in(s, key, value, super::start_gpu())
}

fn set_in(s: &mut State, key: &str, value: &str, gpu: Vendor) -> SetOutcome {
    let Some(o) = s.opts.iter().position(|o| o.def.key == key.trim()) else { return SetOutcome::UnknownKey };
    let def = s.opts[o].def;
    if def.read_only() {
        return SetOutcome::ReadOnly;
    }
    if s.opts[o].env.is_some() {
        return SetOutcome::Forced;
    }
    let Some(pick) = parse(def, value.trim()) else { return SetOutcome::BadValue };
    if pick.is_some_and(|i| !def.offers(i, gpu)) {
        return SetOutcome::BadValue;
    }
    let when = menu::effective(s, o, pick);
    menu::change(s, o, pick);
    if s.opts[o].wanted != pick {
        return SetOutcome::NotSaved;
    }
    effective_changed();
    match when {
        When::Now => SetOutcome::Now,
        When::Reset => SetOutcome::Reset,
        When::Start(_) => SetOutcome::NextStart,
    }
}

// ---- Files and the watcher ----

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The `key = value` lines of a request file (comments and blank lines left out).
pub fn request_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with(['#', ';', '[']))
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_owned(), v.split(['#', ';']).next().unwrap_or("").trim().to_owned())))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

/// Applies the launcher's request file, if there is one, and removes it.
fn take_request(dir: &Path) {
    let path = dir.join(REQUEST_FILE);
    if !path.exists() {
        return;
    }
    // Taken by a rename first: a launcher writing a new one meanwhile is not lost.
    let taking = dir.join(format!("{REQUEST_FILE}.{}.taking", std::process::id()));
    if std::fs::rename(&path, &taking).is_err() {
        return;
    }
    let text = std::fs::read_to_string(&taking).unwrap_or_default();
    let _ = std::fs::remove_file(&taking);
    let (mut ok, mut refused) = (Vec::new(), Vec::new());
    for (key, value) in request_lines(&text) {
        let outcome = set(&key, &value);
        let line = format!("{key}={value}: {}", outcome.why());
        println!("settings       launcher request {line}");
        if outcome.ok() { ok.push(format!("{key}={value}")) } else { refused.push(line) }
    }
    *LAST_REQUEST.lock().unwrap_or_else(|e| e.into_inner()) = Some((ok, refused));
    effective_changed();
}

/// settings.ini changed on disk by another program: each row whose value there
/// differs from ours is changed as F10 changes it. A row missing from the file
/// is left alone (a half-written file must not reset anything).
fn take_file_edit(path: &Path) {
    let Ok(Some(text)) = read_settings(path) else { return };
    let disk = file::File::parse(&text);
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let mut changed = Vec::new();
    for e in disk.entries() {
        let Some(o) = s.opts.iter().position(|o| o.def.key == e.key) else { continue };
        if s.opts[o].def.read_only() || s.opts[o].env.is_some() {
            continue;
        }
        let Some(pick) = parse(s.opts[o].def, e.value) else { continue };
        if s.opts[o].wanted != pick {
            changed.push((o, pick));
        }
    }
    for (o, pick) in changed {
        println!("settings       settings.ini edited outside the game: {} -> {}", s.opts[o].def.key, choice_text(&s.opts[o], pick));
        menu::change(s, o, pick);
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Writes the schema and the values in force beside the file, then watches the
/// folder (the request file, outside edits) for as long as the game runs.
pub(super) fn start(path: &Path) {
    let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
    match write_atomic(&dir.join(SCHEMA_FILE), &schema_json()) {
        Ok(()) => println!("settings       {} written ({} rows)", dir.join(SCHEMA_FILE).display(), SETTINGS.len()),
        Err(e) => tracing::warn!("settings: {} not written ({e})", dir.join(SCHEMA_FILE).display()),
    }
    write_effective(&dir);
    let ini: PathBuf = path.to_path_buf();
    let spawned = std::thread::Builder::new().name("bogdy-settings-watch".into()).spawn(move || {
        let mut seen = stamp(&ini);
        loop {
            std::thread::sleep(POLL);
            take_request(&dir);
            let now = stamp(&ini);
            if now != seen {
                take_file_edit(&ini);
                // Our own saves (and the one above) move the stamp too: take it after them.
                seen = stamp(&ini);
            }
            if DIRTY.swap(false, Ordering::AcqRel) {
                write_effective(&dir);
            }
        }
    });
    match spawned {
        Ok(_) => println!(
            "settings       watching {} ({REQUEST_FILE} from the launcher, outside edits) every {} ms; {EFFECTIVE_FILE} says the values in force",
            path.display(),
            POLL.as_millis()
        ),
        Err(e) => tracing::warn!("settings: no watcher ({e}); changes from outside the game wait for a restart"),
    }
}

fn write_effective(dir: &Path) {
    let Some(text) = list_json() else { return };
    if let Err(e) = write_atomic(&dir.join(EFFECTIVE_FILE), &text) {
        tracing::warn!("settings: {} not written ({e})", dir.join(EFFECTIVE_FILE).display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_of(text: &str) -> State {
        let f = file::File::parse(text);
        let opts = super::super::options(Path::new("settings.ini"), &f);
        State {
            path: std::env::temp_dir().join(format!("bogdy-source-test-{}-{}.ini", std::process::id(), text.len())),
            file: f,
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: true,
            applied: false,
        }
    }

    /// Every row a view shows has its label and description in every language,
    /// a group of F10's, and choices (or is an info row): a row added to the
    /// table without its Spanish text, or one no view can show, fails here.
    #[test]
    fn should_have_every_translation_and_view_for_every_row() {
        let mut missing = Vec::new();
        for def in SETTINGS {
            if def.views().is_empty() {
                continue;
            }
            for tag in LANGUAGES {
                if label_in(def, tag).is_none_or(str::is_empty) {
                    missing.push(format!("setting.{}.label ({tag})", def.key));
                }
                if about_in(def, tag).is_none_or(str::is_empty) {
                    missing.push(format!("setting.{}.about ({tag})", def.key));
                }
            }
            assert_eq!(def.views(), &["launcher", "f10", "bm"], "{}: every view shows it", def.key);
            assert!(def.read_only() || !def.choices.is_empty(), "{}: no choice to offer", def.key);
            assert!(menu::category(def) < menu::PAGE_COUNT, "{}", def.key);
        }
        assert!(missing.is_empty(), "translations missing in locales/*.json:\n{}", missing.join("\n"));
    }

    /// The parity rule itself: the schema lists every row of the table, and each
    /// row the schema gives to F10 is one F10 offers (and the other way round).
    #[test]
    fn should_list_every_row_of_the_table_in_the_schema_and_in_f10() {
        let schema = schema_json();
        for def in SETTINGS {
            assert!(schema.contains(&format!("{{\"key\": {}, ", esc(def.key))), "{} missing from the schema", def.key);
            let shown_in_f10 = def.in_menu(Vendor::Amd);
            assert_eq!(def.views().contains(&"f10"), shown_in_f10, "{}: schema and F10 disagree", def.key);
        }
        assert_eq!(schema.matches("\"key\": ").count(), SETTINGS.len());
    }

    /// The PS5 preset is a row of every view (user requirement), off written as off.
    #[test]
    fn should_offer_the_ps5_preset_in_every_view() {
        let def = SETTINGS.iter().find(|d| d.key == bogdy_game::preset_ps5::PRESET_KEY).unwrap();
        assert_eq!(def.views(), &["launcher", "f10", "bm"]);
        assert_eq!(def.choices.iter().map(|c| c.text).collect::<Vec<_>>(), ["off", "ps5"]);
        assert!(schema_json().contains("\"key\": \"bogdy_preset\""));
    }

    #[test]
    fn should_give_the_presets_rows_in_the_schema() {
        let schema = schema_json();
        assert!(schema.contains("\"8gb\": {\"texture_detail\": \"1 level down\", \"vram_target\": \"75%\"}"));
        assert!(schema.contains("\"1080p-fsr\": {\"resolution\": \"2560x1440\""));
        // Every value a preset writes is one its row takes.
        for def in SETTINGS {
            for c in def.choices {
                for (key, value) in bogdy_game::settings::preset_sets(def.key, c.text) {
                    let row = SETTINGS.iter().find(|d| d.key == *key).unwrap_or_else(|| panic!("{key}"));
                    assert!(parse(row, value).is_some(), "{}={} sets {key}={value}", def.key, c.text);
                }
            }
        }
    }

    /// The copy shipped in the package (`scripts/settings.schema.json`) is the
    /// table's: regenerate it with `BOGDY_WRITE_SCHEMA=1 cargo test -p bogdy-hle schema`.
    #[test]
    fn the_shipped_schema_is_the_tables() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/settings.schema.json");
        let now = schema_json();
        if std::env::var_os("BOGDY_WRITE_SCHEMA").is_some() {
            std::fs::write(&shipped, &now).unwrap();
        }
        let text = std::fs::read_to_string(&shipped).unwrap_or_default().replace("\r\n", "\n");
        assert!(text == now, "scripts/settings.schema.json is stale: BOGDY_WRITE_SCHEMA=1 cargo test -p bogdy-hle schema");
    }

    #[test]
    fn should_read_a_request_file() {
        let lines = request_lines("\u{feff}# from the launcher\nhdr = on\n\nbogdy_preset=off ; explicit off\n[picture]\nbad line\n=x\n");
        assert_eq!(lines, vec![("hdr".to_owned(), "on".to_owned()), ("bogdy_preset".to_owned(), "off".to_owned())]);
    }

    #[test]
    fn should_set_like_f10_and_refuse_what_it_must() {
        let mut s = state_of("[picture]\nfsr_hudless = off\n");
        assert_eq!(set_in(&mut s, "nothing", "on", Vendor::Amd), SetOutcome::UnknownKey);
        assert_eq!(set_in(&mut s, "vsync", "maybe", Vendor::Amd), SetOutcome::BadValue);
        assert_eq!(set_in(&mut s, "frame_generation", "4x", Vendor::Amd), SetOutcome::BadValue, "not offered on AMD");
        assert_eq!(set_in(&mut s, "kept_mips", "512", Vendor::Amd), SetOutcome::ReadOnly);
        let hdr = s.opts.iter().position(|o| o.def.key == "hdr").unwrap();
        s.opts[hdr].env = Some(("on".to_owned(), 1.0));
        assert_eq!(set_in(&mut s, "hdr", "off", Vendor::Amd), SetOutcome::Forced);
        // A start-time row is saved for the next start; the file holds it.
        assert_eq!(set_in(&mut s, "vsync", "on", Vendor::Amd), SetOutcome::NextStart);
        assert_eq!(s.file.entries().find(|e| e.key == "vsync").map(|e| e.value.to_owned()).as_deref(), Some("on"));
        // The texture preset writes its rows too, as F10's pick does.
        let out = set_in(&mut s, "texture_preset", "8gb", Vendor::Amd);
        assert!(out.ok(), "{out:?}");
        let v = |s: &State, k: &str| s.file.entries().find(|e| e.key == k).map(|e| e.value.to_owned());
        assert_eq!(v(&s, "texture_detail").as_deref(), Some("1 level down"));
        assert_eq!(v(&s, "vram_target").as_deref(), Some("75%"));
        // The PS5 preset's off is written as off, not left out.
        assert!(set_in(&mut s, "bogdy_preset", "ps5", Vendor::Amd).ok());
        assert!(set_in(&mut s, "bogdy_preset", "off", Vendor::Amd).ok());
        assert_eq!(v(&s, "bogdy_preset").as_deref(), Some("off"));
        let effective = effective_of(&s);
        assert!(effective.contains("\"hdr\": {\"file\": \"default\", \"value\": \"on\", \"origin\": \"forced\", \"lock\": \"VICTORY_FORCE_HDR=on (this session)\""), "{effective}");
        assert!(effective.contains("\"vsync\": {\"file\": \"on\", \"value\": \"off\"") || effective.contains("\"vsync\": {\"file\": \"on\""), "{effective}");
        let _ = std::fs::remove_file(&s.path);
    }
}
