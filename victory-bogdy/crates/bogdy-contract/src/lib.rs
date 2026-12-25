//! Contract tests of the V2.6 engine. They read the source and the scripts as text, so they need no GPU,
//! no D3D12 and no build of the engine (seconds, and they also run on Linux).
//!
//! * `should_classify_every_new_bogdy_switch_as_runtime_or_identity`: every `BOGDY_*` switch added after
//!   V2.5.0 (commit 10ad6aef) is listed in `scripts/v26-vendor-table.txt` with the class it really has in the
//!   pipeline manifest (`RUNTIME_ONLY`: a run keeps the prepared cache; `identity`: it asks for a new PREPARE).
//! * `should_keep_new_vendor_switches_gated_to_their_own_vendor`: a new AMD switch is read only where the AMD
//!   vendor is known, a new NVIDIA switch only where the NVIDIA vendor is known.
//!
//! `BOGDY\_CONTRACT\_ROOT` points the source scan at another checkout (a branch's worktree) to audit it; the
//! table and the golden files are always the ones of this checkout.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// This checkout (the tables and the golden files).
pub fn own_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The checkout whose source is scanned.
pub fn scan_root() -> PathBuf {
    std::env::var_os(concat!("BOGDY", "_CONTRACT_ROOT")).map_or_else(own_root, PathBuf::from)
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// The double-quoted literals of `text` (no escapes are expected in switch names).
fn literals(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn strip_line_comment(line: &str) -> &str {
    // A `//` inside a literal does not occur in the lists this reads.
    line.find("//").map_or(line, |i| &line[..i])
}

/// Which variables keep a prepared cache, as `pipeline/manifest.rs` decides it (`affects_blobs`).
pub struct Manifest {
    runtime: BTreeSet<String>,
    prefixes: Vec<String>,
    excepted: BTreeSet<String>,
}

impl Manifest {
    pub fn parse(source: &str) -> Self {
        let list = |marker: &str| -> Vec<String> {
            let start = source
                .find(marker)
                .unwrap_or_else(|| panic!("`{marker}` not found in manifest.rs"));
            let rest = &source[start..];
            let body = &rest[rest.find('=').expect("`=`")..];
            let end = body.find("];").expect("end of the list");
            body[..end]
                .lines()
                .map(strip_line_comment)
                .flat_map(literals)
                .collect()
        };
        let runtime = list("const RUNTIME_ONLY: &[&str]").into_iter().collect();
        let prefixes = list("const RUNTIME_ONLY_PREFIXES");
        let start = source.find("fn affects_blobs").expect("fn affects_blobs");
        let body = &source[start..];
        let body = &body[..body.find("\n}\n").expect("end of affects_blobs")];
        let excepted = body
            .lines()
            .map(strip_line_comment)
            .filter(|l| l.contains("key !="))
            .flat_map(literals)
            .collect();
        Self {
            runtime,
            prefixes,
            excepted,
        }
    }

    /// `true`: the variable is part of the cache identity (a change asks for a new PREPARE).
    pub fn affects_blobs(&self, name: &str) -> bool {
        let key = name.to_ascii_uppercase();
        (key.starts_with("BOGDY_") || key.starts_with("VKD3D_"))
            && !self.excepted.contains(&key)
            && !self.runtime.contains(&key)
            && !self.prefixes.iter().any(|p| key.starts_with(p.as_str()))
    }

    pub fn class(&self, name: &str) -> &'static str {
        if self.affects_blobs(name) {
            "identity"
        } else {
            "runtime"
        }
    }
}

/// One row of `scripts/v26-vendor-table.txt`.
#[derive(Debug, Clone)]
pub struct Row {
    pub name: String,
    /// AMD, NVIDIA, INTEL or ALL.
    pub vendor: String,
    pub default: String,
    pub class: String,
}

pub fn vendor_table(text: &str) -> Vec<Row> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split('|').map(str::trim).collect();
            assert!(f.len() >= 4, "bad row in v26-vendor-table.txt: {l}");
            assert!(
                matches!(f[1], "AMD" | "NVIDIA" | "INTEL" | "ALL"),
                "unknown vendor in: {l}"
            );
            assert!(
                matches!(f[3], "runtime" | "identity"),
                "unknown class in: {l}"
            );
            Row {
                name: f[0].into(),
                vendor: f[1].into(),
                default: f[2].into(),
                class: f[3].into(),
            }
        })
        .collect()
}

pub fn switch_names(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// `NAME class` lines of the golden file made from V2.5.0.
pub fn golden_classes(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (n, c) = l.split_once(' ').expect("NAME class");
            (n.to_owned(), c.trim().to_owned())
        })
        .collect()
}

/// The source up to the tests module (`#[cfg(test)]` followed by `mod`, at the end of the file by the repo's
/// convention; a `#[cfg(test)]` on a single item before it does not cut).
fn non_test(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let cut = source.find("#[cfg(test)]\nmod ").unwrap_or(source.len());
    source[..cut].to_owned()
}

/// The non-test part of a Rust file, with
/// literals and comments blanked: what is left is code, so `amd` in a comment or in a switch name never counts.
pub fn code_only(source: &str) -> Vec<String> {
    non_test(source).lines().map(blank_literals).collect()
}

fn blank_literals(line: &str) -> String {
    let line = strip_line_comment(line);
    let mut out = String::with_capacity(line.len());
    let mut inside = false;
    for c in line.chars() {
        if c == '"' {
            inside = !inside;
            out.push('"');
        } else if !inside {
            out.push(c);
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether `token` is in `text` as a whole word (`::` and `(` are not word characters).
pub fn has_token(text: &str, token: &str) -> bool {
    let mut from = 0;
    while let Some(i) = text[from..].find(token) {
        let at = from + i;
        let before = text[..at].chars().next_back();
        let after = text[at + token.len()..].chars().next();
        let first = token.chars().next().is_some_and(is_word);
        let last = token.chars().next_back().is_some_and(is_word);
        if (!first || !before.is_some_and(is_word)) && (!last || !after.is_some_and(is_word)) {
            return true;
        }
        from = at + token.len();
    }
    false
}

/// Words that show the vendor is known at that place.
pub fn gate_tokens(vendor: &str) -> &'static [&'static str] {
    match vendor {
        "AMD" => &[
            "is_amd",
            "host_is_amd",
            "Vendor::Amd",
            "amd",
            "amd_card",
            "start_gpu",
            "is_radeon",
        ],
        "NVIDIA" => &[
            "is_nvidia",
            "host_nvidia",
            "Vendor::Nvidia",
            "nvidia",
            "nvonly",
            "start_gpu",
            "is_geforce",
        ],
        "INTEL" => &[
            "is_intel",
            "host_intel",
            "Vendor::Intel",
            "intel",
            "start_gpu",
        ],
        _ => &[],
    }
}

/// One place a switch is read.
#[derive(Debug)]
pub struct Read {
    pub file: String,
    pub line: usize,
    pub function: String,
    pub gated: bool,
}

struct Function {
    name: String,
    start: usize,
    end: usize,
}

fn functions(lines: &[String]) -> Vec<Function> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        let rest = ["pub(crate) ", "pub(super) ", "pub ", ""]
            .iter()
            .find_map(|p| t.strip_prefix(p))
            .unwrap_or(t);
        let rest = ["const ", "unsafe ", "async ", ""]
            .iter()
            .find_map(|p| rest.strip_prefix(p))
            .unwrap_or(rest);
        if let Some(sig) = rest.strip_prefix("fn ") {
            let name: String = sig.chars().take_while(|c| is_word(*c)).collect();
            let (mut depth, mut seen, mut j) = (0i32, false, i);
            while j < lines.len() {
                for c in lines[j].chars() {
                    match c {
                        '{' => {
                            depth += 1;
                            seen = true;
                        }
                        '}' => depth -= 1,
                        ';' if !seen && depth == 0 => {
                            seen = true;
                            depth = 0;
                        }
                        _ => {}
                    }
                }
                if seen && depth <= 0 {
                    break;
                }
                j += 1;
            }
            out.push(Function {
                name,
                start: i,
                end: j.min(lines.len() - 1),
            });
        }
        i += 1;
    }
    out
}

/// Every non-test read of `name` under `root` (`crates` and `apps`), directly by its literal or through a
/// `const X: &str = "NAME"`, and whether the enclosing function or one of its callers names the vendor.
pub fn reads_of(root: &Path, name: &str, vendor: &str) -> Vec<Read> {
    let mut files = Vec::new();
    for dir in ["crates", "apps"] {
        collect_rs(&root.join(dir), &mut files);
    }
    let sources: Vec<(String, Vec<String>, String)> = files
        .iter()
        .filter(|p| {
            !p.to_string_lossy()
                .replace('\\', "/")
                .contains("/bogdy-contract/")
        })
        .map(|p| {
            let raw = std::fs::read_to_string(p).unwrap_or_default();
            let rel = p
                .strip_prefix(root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            (rel, code_only_keep_strings(&raw), raw)
        })
        .collect();
    let mut aliases = BTreeSet::new();
    for (_, lines, _) in &sources {
        for l in lines {
            if l.contains(&format!("\"{name}\""))
                && l.contains("const ")
                && l.contains(": &str")
                && let Some(c) = l.split("const ").nth(1)
            {
                aliases.insert(c.split(':').next().unwrap_or("").trim().to_owned());
            }
        }
    }
    let gate = gate_tokens(vendor);
    let gated_text = |lines: &[String], f: &Function| {
        let text: String = lines[f.start..=f.end]
            .iter()
            .map(|l| blank_literals(l))
            .collect::<Vec<_>>()
            .join("\n");
        gate.iter().any(|t| has_token(&text, t))
    };
    let mut reads = Vec::new();
    for (rel, lines, _) in &sources {
        let fns = functions(lines);
        for (i, l) in lines.iter().enumerate() {
            let direct = l.contains(&format!("\"{name}\""));
            let alias = aliases.iter().any(|a| has_token(l, a)) && !l.contains("const ");
            if !(direct || alias) || (direct && l.contains("const ") && l.contains(": &str")) {
                continue;
            }
            // The innermost function that holds the line.
            let Some(f) = fns
                .iter()
                .filter(|f| f.start <= i && i <= f.end)
                .min_by_key(|f| f.end - f.start)
            else {
                continue;
            };
            let mut gated = gated_text(lines, f);
            if !gated {
                // The name may be handed to a helper of the same file that does the vendor check.
                gated = callees(l).iter().any(|callee| {
                    fns.iter()
                        .filter(|g| &g.name == callee && g.name != f.name)
                        .any(|g| gated_text(lines, g))
                });
            }
            if !gated {
                // One level up: a caller of this function that names the vendor.
                'callers: for (_, other, _) in &sources {
                    let ofns = functions(other);
                    for (j, ol) in other.iter().enumerate() {
                        if has_token(&blank_literals(ol), &f.name)
                            && !ol.contains(&format!("fn {}", f.name))
                            && let Some(g) = ofns
                                .iter()
                                .filter(|g| g.start <= j && j <= g.end)
                                .min_by_key(|g| g.end - g.start)
                            && gated_text(other, g)
                        {
                            gated = true;
                            break 'callers;
                        }
                    }
                }
            }
            reads.push(Read {
                file: rel.clone(),
                line: i + 1,
                function: f.name.clone(),
                gated,
            });
        }
    }
    reads
}

/// The names called (`name(`) on a line.
fn callees(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c == '(' && i > 0 && is_word(chars[i - 1]) {
            let mut s = i;
            while s > 0 && is_word(chars[s - 1]) {
                s -= 1;
            }
            out.push(chars[s..i].iter().collect());
        }
    }
    out
}

/// Like [`code_only`] but literals stay (to find `"NAME"`); comments are removed.
fn code_only_keep_strings(source: &str) -> Vec<String> {
    non_test(source)
        .lines()
        .map(|l| strip_line_comment(l).to_owned())
        .collect()
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n == "tests" || n == "third-party")
            {
                continue;
            }
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = "tests/golden/engine-switches-v25.txt";
    const TABLE: &str = "scripts/v26-vendor-table.txt";

    fn manifest() -> Manifest {
        Manifest::parse(&read(
            &scan_root().join("crates/bogdy-gpu/src/pipeline/manifest.rs"),
        ))
    }

    #[test]
    fn should_parse_the_manifest_the_way_the_engine_classifies() {
        // Known members of each class, taken from the engine's own tests in manifest.rs.
        let m = manifest();
        for runtime in [
            "BOGDY_AMD_VRAM_PCT",
            "BOGDY_PRELOAD_THREADS",
            "BOGDY_LOG_FILE",
            "BOGDY_AMD_FAST_FP",
            "BOGDY_NV_PRELOAD_L3",
        ] {
            assert_eq!(m.class(runtime), "runtime", "{runtime}");
        }
        for identity in [
            "BOGDY_MIP_BIAS",
            "BOGDY_RT",
            "BOGDY_SHADER_REPLACE",
            "VKD3D_CONFIG",
            "BOGDY_MFG_UNLOCKER",
        ] {
            assert_eq!(m.class(identity), "identity", "{identity}");
        }
    }

    /// Regenerates the golden file from this checkout: `BOGDY\_UPDATE\_GOLDEN=1 cargo test -p bogdy-contract` on 10ad6aef.
    #[test]
    fn should_match_the_golden_classes_of_v25_for_every_switch_that_already_existed() {
        let m = manifest();
        let names = switch_names(&read(&scan_root().join("scripts/engine-switches.txt")));
        let path = own_root().join(GOLDEN);
        if std::env::var_os(concat!("BOGDY", "_UPDATE_GOLDEN")).is_some() {
            let mut text = String::from(
                "# BOGDY_* switch and its cache class at V2.5.0 (10ad6aef). Regenerate only on that commit.\n",
            );
            for n in &names {
                text.push_str(&format!("{n} {}\n", m.class(n)));
            }
            std::fs::write(&path, text).unwrap();
            return;
        }
        let golden = golden_classes(&read(&path));
        // identity -> runtime spares a PREPARE and is reported; runtime -> identity forces one and fails.
        for (n, c) in golden
            .iter()
            .filter(|(n, c)| c.as_str() == "identity" && m.class(n) == "runtime")
        {
            println!("note: {n} was {c} in V2.5.0 and is runtime now (a prepared cache is kept)");
        }
        let changed: Vec<String> = golden
            .iter()
            .filter(|(n, c)| c.as_str() == "runtime" && m.class(n) == "identity")
            .map(|(n, c)| format!("{n}: V2.5.0 {c}, now {}", m.class(n)))
            .collect();
        assert!(
            changed.is_empty(),
            "a V2.5.0 runtime-only switch is now part of the cache identity (it would force a new PREPARE; decide it on purpose and regenerate the golden):\n{}",
            changed.join("\n")
        );
    }

    #[test]
    fn should_classify_every_new_bogdy_switch_as_runtime_or_identity() {
        let m = manifest();
        let golden = golden_classes(&read(&own_root().join(GOLDEN)));
        let rows = vendor_table(&read(&own_root().join(TABLE)));
        let listed: BTreeMap<&str, &Row> = rows.iter().map(|r| (r.name.as_str(), r)).collect();
        let names = switch_names(&read(&scan_root().join("scripts/engine-switches.txt")));
        let mut problems = Vec::new();
        for name in names.iter().filter(|n| !golden.contains_key(*n)) {
            match listed.get(name.as_str()) {
                None => problems.push(format!(
                    "{name}: new switch without a row in {TABLE} (it is {} in the manifest)",
                    m.class(name)
                )),
                Some(row) if row.class != m.class(name) => problems.push(format!(
                    "{name}: the table says {} but pipeline/manifest.rs makes it {}{}",
                    row.class,
                    m.class(name),
                    if row.class == "runtime" {
                        " (add it to RUNTIME_ONLY: using it would recompile the whole cache)"
                    } else {
                        ""
                    }
                )),
                Some(_) => {}
            }
        }
        // Rows whose switch is not in engine-switches.txt yet: not enforced, but listed (they are another
        // branch's switches that the integration has to bring in with the right class).
        let pending: Vec<String> = rows
            .iter()
            .filter(|r| !names.contains(&r.name) && !golden.contains_key(&r.name))
            .map(|r| {
                format!(
                    "{} (table {}, manifest {})",
                    r.name,
                    r.class,
                    m.class(&r.name)
                )
            })
            .collect();
        for p in &pending {
            println!("pending (not in engine-switches.txt of the scanned checkout): {p}");
        }
        assert!(
            problems.is_empty(),
            "unclassified or misclassified V2.6 switches:\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn should_keep_new_vendor_switches_gated_to_their_own_vendor() {
        let golden = golden_classes(&read(&own_root().join(GOLDEN)));
        let rows = vendor_table(&read(&own_root().join(TABLE)));
        let names = switch_names(&read(&scan_root().join("scripts/engine-switches.txt")));
        let root = scan_root();
        let mut problems = Vec::new();
        // A new switch named for a vendor must be in the table with that vendor.
        for name in names.iter().filter(|n| !golden.contains_key(*n)) {
            let named = if name.starts_with(concat!("BOGDY", "_AMD_")) {
                "AMD"
            } else if name.starts_with("BOGDY_NV_") {
                "NVIDIA"
            } else {
                continue;
            };
            match rows.iter().find(|r| &r.name == name) {
                Some(r) if r.vendor != named => {
                    problems.push(format!("{name}: named {named}, table says {}", r.vendor))
                }
                Some(_) => {}
                None => problems.push(format!(
                    "{name}: new {named} switch without a row in {TABLE}"
                )),
            }
        }
        // Every table row of a vendor: each non-test read sits where that vendor is known.
        for row in rows.iter().filter(|r| r.vendor != "ALL") {
            let reads = reads_of(&root, &row.name, &row.vendor);
            let new = !golden.contains_key(&row.name);
            for r in &reads {
                println!(
                    "{} {} {}:{} in {}() : {}",
                    if new { "new   " } else { "legacy" },
                    row.name,
                    r.file,
                    r.line,
                    r.function,
                    if r.gated {
                        format!("{} known", row.vendor)
                    } else {
                        "no vendor check found".into()
                    }
                );
                if new && !r.gated {
                    problems.push(format!(
                        "{}: read at {}:{} in {}() without a {} check there or in a caller",
                        row.name, r.file, r.line, r.function, row.vendor
                    ));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "vendor gating of new switches:\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn should_see_a_vendor_token_only_as_a_whole_word_in_code() {
        let name = concat!("BOGDY", "_AMD_X");
        let src = "#[cfg(test)]\nuse x;\nfn f(amd: bool) {\n    // amd only\n    let x = \"NAME_HERE\";\n}\n#[cfg(test)]\nmod tests { fn t() { is_amd } }\n".replace("NAME_HERE", name);
        let lines = code_only(&src);
        let text = lines.join("\n");
        assert!(has_token(&text, "amd"));
        assert!(!has_token(&text, "is_amd"), "tests are cut");
        assert!(!has_token(&text, name));
        assert!(!has_token("let amd_night = 1;", "amd"));
        assert!(has_token("Vendor::Amd => 1", "Vendor::Amd"));
        let ungated = code_only("fn f() {\n    // amd\n    let x = \"amd\";\n}\n");
        assert!(!has_token(&ungated.join("\n"), "amd"));
    }
}
