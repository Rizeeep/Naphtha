//! One source of settings (`docs/settings-v3.md`): the value of a settings row
//! comes from the settings (this start's `VICTORY_FORCE_<KEY>`, else the file) or
//! through `bogdy_core::switches::var`, never straight from the row's old
//! variable, which is a suggestion only. Every direct read is named here with why
//! it may stay; a new one fails this test.

use std::path::{Path, PathBuf};

use bogdy_game::settings::SETTINGS;

/// Direct reads that stay: the file, the variable, why.
const ALLOWED: &[(&str, &str, &str)] = &[
    ("crates/bogdy-gpu/src/hdr.rs", "BOGDY_HDR", "the settings' value goes first (`asked_from`)"),
    ("crates/bogdy-gpu/src/dlss.rs", "BOGDY_UPSCALER", "the forced row and the file's choice go first (`wanted_from`)"),
    ("crates/bogdy-gpu/src/fsrfg_proxy.rs", "BOGDY_FRAME_GENERATION", "the forced row and the file's choice go first (`fixed_off`)"),
    ("apps/bogdy/src/mods.rs", "BOGDY_ULTRAWIDE", "read before the settings are; the forced row goes first"),
    ("apps/bogdy/src/mods.rs", "BOGDY_RESOLUTION", "read before the settings are; the forced row goes first"),
    ("crates/bogdy-core/src/i18n.rs", "BOGDY_LANGUAGE", "the start's texts; the settings set the language after"),
    ("crates/bogdy-gpu/src/cardmem.rs", "BOGDY_VRAM_TARGET_PCT", "only while the settings give no target"),
    ("crates/bogdy-gpu/src/host.rs", "BOGDY_DISPLAY_MODE", "only while the settings asked for no mode (`startup_borderless`)"),
    ("crates/bogdy-hle/src/settings/menu.rs", "VICTORY_PICTURE_MODE", "names the launcher's mode beside a picked size"),
    ("crates/bogdy-gpu/src/core3/mod.rs", "BOGDY_CORE_V3", "a test that steps aside where it is set"),
    ("crates/bogdy-gpu/src/core3/status.rs", "BOGDY_CORE_V3", "a test that steps aside where it is set"),
    ("crates/bogdy-gpu/src/threadcap.rs", "BOGDY_CPU_PROFILE", "a test that steps aside where it is set"),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a source folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_none_or(|n| n != "target" && n != "tests") {
                rust_files(&path, into);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

/// The names given to `var(` or `var_os(` in `text`, but for those of
/// `switches::var`: a text as it is, or a constant of the same file.
fn direct_reads(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for call in ["var(", "var_os("] {
        for (at, _) in text.match_indices(call) {
            let before = &text[..at];
            let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
            let whole = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
            if !whole || before.ends_with("switches::") || before.ends_with('.') || line.trim_start().starts_with("//") {
                continue;
            }
            let Some(argument) = text[at + call.len()..].split(')').next() else { continue };
            let argument = argument.trim();
            if let Some(name) = argument.strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                found.push(name.to_owned());
            } else if let Some(value) = text.split(&format!("const {argument}: &str = \"")).nth(1) {
                found.extend(value.split('"').next().map(str::to_owned));
            }
        }
    }
    found
}

#[test]
fn should_find_a_direct_read_and_not_one_through_the_switches() {
    let text = "const A: &str = \"X_A\";\nlet a = std::env::var(A);\nlet b = std::env::var_os(\"X_B\");\n\
                let c = bogdy_core::switches::var(\"X_C\");\n// std::env::var(\"X_D\")\nlet e = var(\"X_E\");\nforce_var(\"X_F\");\n";
    assert_eq!(direct_reads(text), ["X_A", "X_E", "X_B"]);
}

#[test]
fn should_read_no_settings_row_straight_from_its_variable() {
    let root = root();
    let mut files = Vec::new();
    for dir in ["crates", "apps"] {
        rust_files(&root.join(dir), &mut files);
    }
    let mut unexpected = Vec::new();
    let mut seen = vec![false; ALLOWED.len()];
    for path in files {
        let name = path.strip_prefix(&root).expect("under the root").to_string_lossy().replace('\\', "/");
        let text = std::fs::read_to_string(&path).expect("a source file");
        for read in direct_reads(&text) {
            // (A read-only row shows what its variable says: it has no other source.)
            if !SETTINGS.iter().any(|s| s.env == Some(read.as_str()) && !s.read_only()) {
                continue;
            }
            match ALLOWED.iter().position(|(file, var, _)| *file == name && *var == read) {
                Some(i) => seen[i] = true,
                None => unexpected.push(format!("{name}: {read}")),
            }
        }
    }
    assert!(unexpected.is_empty(), "read through the settings or `switches::var`: {unexpected:#?}");
    let gone: Vec<_> = ALLOWED.iter().zip(&seen).filter(|(_, seen)| !**seen).map(|(a, _)| a).collect();
    assert!(gone.is_empty(), "no longer read directly, drop them from the list: {gone:?}");
}
