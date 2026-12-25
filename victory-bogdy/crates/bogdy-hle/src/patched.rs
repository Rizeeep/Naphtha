//! The places in the title's code (RVAs of Series X 1.0.2.1) that the engine
//! writes over, so that a test can say that no two hooks want the same bytes.
//! Every hook compares the bytes first, so the second one on a place would only
//! say in the log that it was not put in: a guard that is on and does nothing.
//!
//! [`all`] has the fixed places of this crate and of `bogdy-loader`; the tables of
//! `bogdy-game` (what `apps/bogdy` hooks) are read by the test, and
//! the two places `apps/bogdy` names itself are checked there. Not in it: the
//! ultrawide mod's optional patches (`bogdy-ultrawide`).

/// `len` bytes at `at` (an RVA) written over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patched {
    pub at: usize,
    pub len: usize,
    pub what: &'static str,
}

impl Patched {
    pub(crate) const fn new(at: usize, len: usize, what: &'static str) -> Self {
        Self { at, len, what }
    }
}

/// Every fixed place, whatever the switches say.
pub fn all() -> Vec<Patched> {
    let mut all = [
        crate::pengvin::patched(),
        crate::crashguard::patched(),
        crate::recguard::patched(),
        crate::joinwake::patched(),
        crate::native_actions::patched(),
        crate::vehicle::patched(),
        crate::mouselook::patched(),
    ]
    .concat();
    #[cfg(windows)]
    {
        all.extend(crate::modules::gameinput::patched());
        all.push(Patched::new(bogdy_loader::vehicle_notch::CALL_SITE, 5, "the call of the vehicle's trigger producer"));
        all.push(Patched::new(bogdy_loader::ps5_rumble::SLOT, 8, "the single-strength rumble's slot"));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(at, len, what)` of each `rva: N, <bytes>: [..]` in the `Debug` text of a
    /// table: every function, call, load and patch in it, those added later too.
    fn in_table(text: &str) -> Vec<(usize, usize, String)> {
        let mut found = Vec::new();
        for (i, _) in text.match_indices(" rva: ") {
            let rest = &text[i + 6..];
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap();
            let at = rest[..digits].parse().unwrap();
            // The next field is the bytes there, or this names data (a table of `subrender`).
            let Some((name, bytes)) = rest[digits..].strip_prefix(", ").and_then(|r| r.split_once(": ")) else { continue };
            let Some(bytes) = bytes.strip_prefix('[').filter(|_| matches!(name, "entry" | "bytes" | "old" | "expect")) else {
                continue;
            };
            let len = bytes[..bytes.find(']').unwrap()].split(',').filter(|b| !b.trim().is_empty()).count();
            let before = &text[..i];
            let field = before[..before.rfind(['{', '[']).unwrap_or(0)].rsplit([',', '{', '[']).next().unwrap_or("").trim();
            found.push((at, len, format!("bogdy-game's table, {field}")));
        }
        found
    }

    /// The places of `bogdy-game`'s tables for the supported build.
    fn games() -> Vec<(usize, usize, String)> {
        let build = &bogdy_game::KNOWN_BUILDS[0];
        assert!(crate::pengvin::known(build.blake3));
        let hooks = bogdy_game::hooks::hooks(build.blake3).unwrap();
        let mips = bogdy_game::mips::mips(build.blake3).unwrap();
        let mut all = in_table(&format!("{hooks:?}"));
        all.extend(in_table(&format!("{mips:?}")));
        all.extend(in_table(&format!("{:?}{:?}", build.denoiser_filters, build.denoiser_histories)));
        assert!(all.len() > 150, "{} places read of the tables", all.len());
        let mut push = |at: usize, len: usize, what: &str| all.push((at, len, what.to_owned()));
        let prompts = &build.key_prompts;
        push(prompts.class_lookup.0 as usize, prompts.class_lookup_entry.len(), "the prompts' class lookup");
        for &at in hooks.constant_alignments {
            push(at, 6, "a constant upload's alignment");
        }
        if let Some(v) = &hooks.aim_vignette {
            v.jumps().into_iter().for_each(|at| push(at, 2, "the aim vignette's jump"));
        }
        if let Some(c) = &hooks.capacities {
            c.wc_heap.into_iter().for_each(|(at, _)| push(at, 8, "the write-combined heap's size"));
            c.alias_pages.into_iter().for_each(|(at, ..)| push(at, 5, "the alias pool's page count"));
            c.alias_page_table_uses.into_iter().for_each(|(at, _)| push(at, 7, "a use of the alias pool's page table"));
            c.backbuffer_budget.into_iter().for_each(|(at, ..)| push(at, 5, "the back buffers' budget"));
        }
        all
    }

    /// The pairs of `places` that share a byte.
    fn overlaps(mut places: Vec<(usize, usize, String)>) -> Vec<String> {
        places.sort();
        let mut bad = Vec::new();
        for (i, a) in places.iter().enumerate() {
            for b in places[i + 1..].iter().take_while(|b| b.0 < a.0 + a.1) {
                bad.push(format!("+{:#x}..{:#x} ({}) and +{:#x}..{:#x} ({})", a.0, a.0 + a.1, a.2, b.0, b.0 + b.1, b.2));
            }
        }
        bad
    }

    #[test]
    fn should_patch_no_byte_of_the_title_twice() {
        let mut places: Vec<_> = all().into_iter().map(|p| (p.at, p.len, p.what.to_owned())).collect();
        assert!(places.iter().all(|p| p.0 != 0 && p.1 != 0));
        places.extend(games());
        for (at, len, what) in &places {
            println!("+{at:#09x} {len:2} {what}");
        }
        println!("{} places", places.len());
        let bad = overlaps(places);
        assert!(bad.is_empty(), "patched twice:\n{}", bad.join("\n"));
    }

    #[test]
    fn should_see_an_overlap_and_no_neighbour() {
        let at = |at, len| (at, len, String::new());
        assert!(overlaps(vec![at(0x10, 5), at(0x15, 5)]).is_empty());
        assert_eq!(overlaps(vec![at(0x14, 1), at(0x10, 5)]).len(), 1);
        assert_eq!(overlaps(vec![at(0x10, 5), at(0x10, 5), at(0x14, 9)]).len(), 3);
    }

    /// A file of this crate that writes over the title's code must name the places in a `patched`.
    #[test]
    fn should_have_a_list_in_every_file_that_patches() {
        const WRITES: [&str; 8] = [
            "bogdy_loader::patch(",
            "bogdy_loader::detour(",
            "bogdy_loader::call_site(",
            "bogdy_loader::call_stub(",
            "bogdy_loader::replace(",
            "callhook::hook_entry(",
            "callhook::redirect_call(",
            "callhook::patch_bytes(",
        ];
        // `spatial_fallback` hooks a place of `bogdy-game`'s table; this file names the calls.
        const NOT: [&str; 2] = ["spatial_fallback.rs", "patched.rs"];
        let mut folders = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut seen = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || NOT.iter().any(|n| path.ends_with(n)) {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                if WRITES.iter().any(|w| text.contains(w)) {
                    seen += 1;
                    assert!(text.contains("fn patched() -> Vec<"), "{} patches the title and lists no place", path.display());
                }
            }
        }
        assert!(seen >= 17, "{seen} files that patch");
    }
}
