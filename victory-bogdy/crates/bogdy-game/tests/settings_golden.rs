//! Golden check of the title's settings table: V2.6 with every V2.6 switch off must offer the same options,
//! with the same defaults, choices, pages and env names as V2.5.0 (10ad6aef). Needs no GPU.
//!
//! The golden file is `tests/golden/settings-defaults-10ad6aef.txt`. It is regenerated only on that commit:
//! `BOGDY\_UPDATE\_GOLDEN=1 cargo test -p bogdy-game --test settings_golden`.

use bogdy_game::settings::{FPS_MODES, PICTURE_MODES, SETTINGS, TITLE_SIZES, Target};
use std::fmt::Write;

fn dump() -> String {
    let mut out = String::from(
        "# SETTINGS, FPS_MODES, PICTURE_MODES and TITLE_SIZES of V2.5.0 (10ad6aef), one line per entry.\n",
    );
    // Rows added later (V2.8's PS5 preset, V3.0's rows): not in V2.5.0's table.
    for s in SETTINGS.iter().filter(|s| s.key != bogdy_game::preset_ps5::PRESET_KEY && !V30_ROWS.contains(&s.key)) {
        let default = s.target.layer_default().unwrap_or("-");
        let switch = match s.target {
            Target::Switch(sw) => format!("{} / {:?}", sw.var(), sw.default_value()),
            _ => "-".into(),
        };
        let line = format!("setting {:?} | layer default {default} | switch {switch}", s);
        writeln!(out, "{}", without_v30_choices(&line)).unwrap();
    }
    for (i, p) in FPS_MODES.iter().enumerate() {
        writeln!(
            out,
            "fps_mode {i} people {:?} cars {:?} sets {:?}",
            p.people, p.cars, p.sets
        )
        .unwrap();
    }
    for p in PICTURE_MODES {
        writeln!(out, "picture_mode {p:?}").unwrap();
    }
    writeln!(out, "title_sizes {TITLE_SIZES:?}").unwrap();
    out
}

/// V3.0 rows new since V2.5.0, left out of both sides; every other row still matches.
/// T3 (image): each at a default that keeps the V2.5.0 picture or a measured one
/// (`bogdy_gpu::mip_bias`); the table tests of `bogdy_game::settings` check them.
/// T5 (one source of settings): rows added (`texture_preset`) or remade from a read-only
/// readout into a live row (`vram_target`), and the T1/T2/T7/T8 switches as rows.
const V30_ROWS: &[&str] = &[
    "hdr_paper_white",
    "hdr_peak_nits",
    "image_preset",
    "mip_bias",
    "mip_bias_static",
    "texture_preset",
    "vram_target",
    "fsr_fg_generated",
    "fg_own_multi",
    "fg_own_multi_min_fps",
    "cpu_profile",
    "core_v3",
    "core_v3_pipelines",
    "list_fence_early",
    "list_fence_alarm_mb",
    "fg_vram_reserve_mb",
    // V3.1 Deluxe, off by default.
    "panel_shift",
    // V3.1 Deluxe: shows before the title's first screen only.
    "start_picture",
];

/// V3.0: choices added to a V2.5.0 row, never its default (the upscaler's
/// 0.72 "high quality"), left out of the comparison.
/// V3.1 C: the frame generator's "bogdy" (experimental, never the default).
const V30_CHOICES: &[&str] = &[
    "Choice { text: \"high quality\", value: 0.72 }, ",
    ", Choice { text: \"bogdy\", value: 4.0 }",
];

fn without_v30_choices(line: &str) -> String {
    V30_CHOICES.iter().fold(line.to_owned(), |l, c| l.replace(c, ""))
}

#[test]
fn should_leave_out_only_the_v30_additions() {
    let mode = SETTINGS.iter().find(|s| s.key == "upscaler_mode").unwrap();
    let line = format!("{mode:?}");
    assert!(line.contains(V30_CHOICES[0]), "the choice is spelled as the mask says: {line}");
    assert!(!without_v30_choices(&line).contains("0.72"));
    for key in V30_ROWS {
        assert!(SETTINGS.iter().any(|s| s.key == *key), "{key}");
    }
}

/// V2.8 (AMD only): the NVIDIA-only rows the engine no longer has. Every other
/// row must still match V2.5.0 exactly.
const RETIRED_NVIDIA_KEYS: &[&str] = &[
    "nvapi_cvv",
    "reflex",
    "frame_warp",
    "ray_reconstruction",
    "neural_rendering",
    "neural_rendering_scale",
    "dlss_preset",
    "upscaler_sharpener",
];

#[test]
fn should_have_no_row_of_a_retired_nvidia_key() {
    for key in RETIRED_NVIDIA_KEYS {
        assert!(!SETTINGS.iter().any(|s| s.key == *key), "{key} is retired in V2.8");
    }
}

/// V2.8 and later: rows whose help text (`about`) was reworded on purpose, with the
/// commit. Only that text is left out of the comparison: key, label, page,
/// choices, default and env still match V2.5.0. The golden file itself stays
/// the V2.5.0 bytes (CHECK_V27_CONTRACT pins it), and the old wording is not
/// copied here.
const REWORDED_ABOUT: &[(&str, &str)] = &[
    // FSR 4 upscaling runs on RX 6000 and newer; FSR 4 frame generation is RX 9000 only.
    ("fsr_version", "04614b62"),
    // AMD-only wording of the frame generation rows.
    ("frame_generation", "809aa6e3"),
    ("frame_generator", "809aa6e3"),
    // 3.1 Deluxe: an off runs the lowest preset on Radeon cards from RDNA 2 on.
    ("host_ray_tracing", "4462f352"),
    // V3.1.1: third parties are named in NOTICE and CHANGELOG only.
    ("ultrawide", "V3.1.1"),
];

/// `line` with its `about` text replaced by a marker when its key is in [`REWORDED_ABOUT`].
fn mask_reworded(line: &str) -> String {
    let reworded = REWORDED_ABOUT
        .iter()
        .any(|(key, _)| line.starts_with(&format!("setting Setting {{ key: \"{key}\",")));
    if reworded {
        if let Some(start) = line.find("about: \"") {
            let from = start + "about: \"".len();
            if let Some(len) = line[from..].find("\", target: ") {
                return format!("{}(reworded in V2.8){}", &line[..from], &line[from + len..]);
            }
        }
    }
    line.to_string()
}

/// `text` with [`mask_reworded`] applied to every line.
fn masked(text: &str) -> String {
    text.lines().map(|line| format!("{}\n", mask_reworded(line))).collect()
}

/// `golden` without the lines of [`RETIRED_NVIDIA_KEYS`].
fn without_retired_nvidia_rows(golden: &str) -> String {
    golden
        .lines()
        .filter(|line| {
            !RETIRED_NVIDIA_KEYS
                .iter()
                .chain(V30_ROWS)
                .any(|key| line.starts_with(&format!("setting Setting {{ key: \"{key}\",")))
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

#[test]
fn should_mask_only_the_about_text_of_each_reworded_row() {
    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/settings-defaults-10ad6aef.txt"
    ))
    .expect("golden file");
    for (key, _) in REWORDED_ABOUT {
        let line = golden
            .lines()
            .find(|l| l.starts_with(&format!("setting Setting {{ key: \"{key}\",")))
            .unwrap_or_else(|| panic!("{key}: no row in the golden file"));
        let row = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("{key}: no row now"));
        let out = mask_reworded(line);
        assert!(out.contains("about: \"(reworded in V2.8)\", target: "), "{key}: {out}");
        assert!(!line.contains(&format!("about: {:?}", row.about)), "{key}: the text is not reworded, drop it from the list");
    }
}
#[test]
fn should_have_the_same_default_settings_as_v25_when_all_v26_switches_are_off() {
    let now = dump();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/settings-defaults-10ad6aef.txt"
    );
    if std::env::var_os(concat!("BOGDY", "_UPDATE_GOLDEN")).is_some() {
        std::fs::write(path, &now).unwrap();
        return;
    }
    let golden = without_retired_nvidia_rows(
        &std::fs::read_to_string(path)
            .expect("golden file")
            .replace("\r\n", "\n"),
    );
    let (golden, now) = (masked(&golden), masked(&now));
    if golden != now {
        let (g, n): (Vec<&str>, Vec<&str>) = (golden.lines().collect(), now.lines().collect());
        let diff: Vec<String> = (0..g.len().max(n.len()))
            .filter(|i| g.get(*i) != n.get(*i))
            .take(6)
            .map(|i| {
                format!(
                    "line {}:\n  V2.5.0: {}\n  now:    {}",
                    i + 1,
                    g.get(i).unwrap_or(&"(none)"),
                    n.get(i).unwrap_or(&"(none)")
                )
            })
            .collect();
        panic!(
            "the settings table differs from V2.5.0 (first differences):\n{}",
            diff.join("\n")
        );
    }
}
