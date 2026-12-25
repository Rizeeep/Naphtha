//! 3.1 Deluxe: what every program of the AMD set that traces (`shaders/replace-amd`) keeps so that a
//! ray cannot run without end or read a hit that is not there, in the form the engine runs by
//! default (`AMD_VARIANT_HIT_GUARD`, with the candidate stop):
//! - each `Proceed()` loop ends its query after 4095 candidates, and a sun shadow ray it ends counts as the
//!   title's own stop counts it: shadowed;
//! - what only a committed triangle has (instance, geometry, primitive, front face, barycentrics) is
//!   read behind the test for one. DXR leaves it undefined on a miss, and with the ray tracing's empty
//!   scene every ray is a miss (#342, #452);
//! - every other loop has a literal bound;
//! - on a hit the guarded form reads the same getters into the same names as the unguarded one.

use std::collections::HashSet;
use std::path::PathBuf;

const GUARD: &str = "AMD_VARIANT_HIT_GUARD";
/// Getters of a committed triangle. `CommittedRayT` is not one: it is the query's own t, no read of
/// the structure, and every use of it is masked by the hit.
const HIT_ONLY: [&str; 7] = [
    ".CommittedTriangleFrontFace(",
    ".CommittedTriangleBarycentrics(",
    ".CommittedInstanceContributionToHitGroupIndex(",
    ".CommittedInstanceIndex(",
    ".CommittedInstanceID(",
    ".CommittedGeometryIndex(",
    ".CommittedPrimitiveIndex(",
];

/// The programs of the AMD set that trace, by file name.
fn programs() -> Vec<(String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace-amd");
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .expect("shaders/replace-amd")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "hlsl"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap()))
        .filter(|(_, text)| text.lines().any(|l| code(l).contains(".Proceed()")))
        .collect();
    found.sort();
    found
}

/// A line without its comments.
fn code(line: &str) -> String {
    let line = line.split("//").next().unwrap_or("");
    match (line.find("/*"), line.find("*/")) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &line[..a], &line[b + 2..]),
        _ => line.to_owned(),
    }
}

/// The lines the compiler sees with `defines` (the AMD forms' `#ifdef`/`#ifndef`/`#else`/`#endif`; any
/// other condition keeps both halves).
fn form(text: &str, defines: &[&str]) -> Vec<String> {
    let mut on: Vec<Option<bool>> = Vec::new();
    let mut out = Vec::new();
    for line in text.lines().map(code) {
        let t = line.trim();
        let asked = |name: &str| name.starts_with("AMD_VARIANT_").then(|| defines.contains(&name));
        if let Some(name) = t.strip_prefix("#ifdef ") {
            on.push(asked(name.trim()));
        } else if let Some(name) = t.strip_prefix("#ifndef ") {
            on.push(asked(name.trim()).map(|v| !v));
        } else if t.starts_with("#if") {
            on.push(None);
        } else if t.starts_with("#else") {
            let top = on.last_mut().expect("an #else inside an #if");
            *top = top.map(|v| !v);
        } else if t.starts_with("#endif") {
            on.pop().expect("an #endif of an #if");
        } else if on.iter().all(|v| *v != Some(false)) {
            out.push(line);
        }
    }
    assert!(on.is_empty());
    out
}

/// The name a declaration or assignment writes: the word before ` = `.
fn target(line: &str) -> Option<&str> {
    let (left, _) = line.split_once(" = ")?;
    left.split_whitespace().last()
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == word)
}

/// The reads of [`HIT_ONLY`] not inside a block entered only on a committed triangle.
fn unguarded(lines: &[String]) -> Vec<String> {
    let (mut status, mut hits) = (HashSet::<String>::new(), HashSet::<String>::new());
    // For each open brace, whether its block is entered only on a hit.
    let mut open: Vec<bool> = Vec::new();
    let (mut head, mut bad) = (String::new(), Vec::new());
    for line in lines {
        let t = line.trim();
        let is_test = |text: &str, status: &HashSet<String>, hits: &HashSet<String>| {
            let equals = |left: &str| {
                text.split(left).skip(1).any(|r| r.starts_with(" == 1u") || r.starts_with(" == COMMITTED_TRIANGLE_HIT"))
            };
            // One of a disjunction, or its opposite, would not be a test.
            !text.contains("||")
                && !text.contains('!')
                && (equals(".CommittedStatus()") || status.iter().any(|s| equals(s)) || hits.iter().any(|h| has_word(text, h)))
        };
        if let (Some(name), Some((_, value))) = (target(t), t.split_once(" = ")) {
            if value.ends_with(".CommittedStatus();") {
                status.insert(name.to_owned());
            } else if is_test(value, &status, &HashSet::new()) {
                hits.insert(name.to_owned());
            }
        }
        if HIT_ONLY.iter().any(|g| t.contains(g)) && !open.iter().any(|&on_hit| on_hit) {
            bad.push(t.to_owned());
        }
        for c in t.chars() {
            match c {
                '{' => open.push(head.contains("if (") && !head.starts_with("else") && is_test(&head, &status, &hits)),
                '}' => {
                    open.pop();
                }
                _ => {}
            }
        }
        if !t.is_empty() {
            head = t.to_owned();
        }
    }
    bad
}

#[test]
fn every_program_that_traces_has_both_guards_in_the_default_form() {
    let programs = programs();
    assert_eq!(programs.len(), 59);
    for (name, text) in &programs {
        assert_eq!(unguarded(&form(text, &[GUARD])), Vec::<String>::new(), "{name}");
    }
    // The check sees what it is for: the unguarded form of the probes' rays has every one of its reads.
    let (_, probes) = programs.iter().find(|(n, _)| n.starts_with("3592426e3e9142d8")).unwrap();
    assert_eq!(unguarded(&form(probes, &[])).len(), 49);
}

/// A loop: its head's line and its own lines, those of the loops inside it left out.
fn loops(lines: &[String]) -> Vec<Vec<&str>> {
    let starts = |t: &str| t.starts_with("for (") || t.starts_with("while (") || t.starts_with("[loop]") || t == "do";
    let end = |from: usize| {
        let (mut depth, mut seen) = (0i32, false);
        for (i, line) in lines.iter().enumerate().skip(from) {
            seen |= line.contains('{');
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if seen && depth <= 0 {
                return i;
            }
        }
        panic!("a loop without an end: {}", lines[from]);
    };
    let mut out = Vec::new();
    for i in (0..lines.len()).filter(|&i| starts(lines[i].trim())) {
        let (last, mut own, mut j) = (end(i), vec![lines[i].trim()], i + 1);
        while j <= last {
            if starts(lines[j].trim()) {
                j = end(j) + 1;
            } else {
                own.push(lines[j].trim());
                j += 1;
            }
        }
        out.push(own);
    }
    out
}

#[test]
fn every_loop_of_a_program_that_traces_has_an_end() {
    let (mut rays, mut others) = (0, 0);
    for (name, text) in programs() {
        for own in loops(&form(&text, &[GUARD])) {
            let query = own.iter().find_map(|l| l.split(".Proceed()").next().filter(|_| l.contains(".Proceed()")));
            if let Some(query) = query {
                rays += 1;
                let query = query.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next_back().unwrap();
                let stop = own.iter().position(|l| l.starts_with("if (") && l.ends_with(" >= 4095u)"));
                let stop = stop.unwrap_or_else(|| panic!("{name}: {query} has no candidate stop"));
                assert_eq!(own[stop + 2], format!("{query}.Abort();"), "{name}");
                // (CollisionRaytraced sets the title's cap flag before it leaves, the sun shadows' the count: the tests below.)
                let leave = own[stop + 3..].iter().find(|l| **l != CAP_FLAG && **l != CAP_COUNT).unwrap();
                assert!(*leave == "break;" || leave.ends_with(" = false;"), "{name}: {leave}");
                // Its count goes up by one on each pass (in a few before the pass goes round again).
                let count = own[stop].trim_start_matches("if (").trim_end_matches(" >= 4095u)");
                let up = [format!("{count} += 1u;"), format!("{count} = {count} + 1u;"), format!("{count}++;"), format!("++{count};")];
                let counted = own.iter().position(|l| up.iter().any(|u| u == l));
                let counted = counted.unwrap_or_else(|| panic!("{name}: {count} is not counted"));
                // No pass goes round again before it is counted.
                assert!(!own[..counted].contains(&"continue;"), "{name}: a pass that skips the count");
            } else {
                others += 1;
                let bound = |l: &&str| {
                    ["< 4096u", "< 65536u", "< 1048576u", "< 65535u", ">= 4096u", "== 4096u", "> 65534u"].iter().any(|b| l.contains(b))
                };
                let counted = own[0].starts_with("for (")
                    && own[0].split(';').nth(1).and_then(|t| t.split('<').nth(1)).is_some_and(|n| {
                        n.trim_start_matches('=').trim().starts_with(|c: char| c.is_ascii_digit())
                    });
                assert!(counted || own.iter().any(|l| bound(&l)), "{name}: a loop without a bound: {}", own[0]);
            }
        }
    }
    // 45 loops of the 20 programs V2.3 stopped, and every other.
    assert!(rays > 300 && others > 0, "{rays} ray loops, {others} others");
}

/// The title's cap flag in caf96a3229145fa6: all ones is a hit with the cap's result.
const CAP_FLAG: &str = "_4662 = 4294967295u;";

/// CollisionRaytraced takes a ray stopped at its cap as a hit (its flag): the earlier host stop leaves
/// the loop with the same statements as the title's own, not as a miss.
#[test]
fn the_collision_rays_leave_the_host_stop_as_they_leave_the_titles() {
    let programs = programs();
    let (name, text) = programs.iter().find(|(n, _)| n.starts_with("caf96a3229145fa6")).unwrap();
    let lines = form(text, &[GUARD]);
    let block = |head: &str| -> Vec<&str> {
        let at = lines.iter().position(|l| l.trim() == head).unwrap_or_else(|| panic!("{name}: no {head}"));
        lines[at + 1..].iter().map(|l| l.trim()).take_while(|l| *l != "}").collect()
    };
    let host = block("if (rq_count >= 4095u)");
    assert_eq!(host, ["{", "rq.Abort();", CAP_FLAG, "break;"]);
    assert_eq!(host, block("if (rq_count > 65534u)"));
}

/// What a loop of RTShadowTrace32 leaves its count at when the host stops it: the title's cap, which the
/// code after the loop takes as shadowed (`65534u < count`).
const CAP_COUNT: &str = "rq_count = 65535u;";

/// The 20 programs of the title's RTShadowTrace32 (sun shadows): the count of passes leaves the loop, and a ray past
/// 0xfffe is in shadow. The host's stop at 4095 without a hit must say the same, not leave a lit ray.
#[test]
fn a_sun_shadow_ray_the_host_stops_is_shadowed_as_one_the_title_stops() {
    let named = |text: &str| text.lines().take(8).any(|l| l.contains("compute: RTShadowTrace32"));
    let (mut found, mut loops_seen) = (0, 0);
    for (name, text) in programs() {
        let leaves = text.lines().filter(|l| code(l).trim_end().ends_with(" = rq_count;")).count();
        if !named(&text) {
            assert!(!text.contains(CAP_COUNT), "{name}");
            continue;
        }
        found += 1;
        // Its count is tested against the title's cap, under this name or that of a value it is handed on to.
        assert!(text.contains(" = 65534u < _"), "{name}");
        for defines in [&[][..], &[GUARD]] {
            let form = form(&text, defines);
            let queries: Vec<_> = loops(&form).into_iter().filter(|own| own.iter().any(|l| l.contains(".Proceed()"))).collect();
            assert_eq!(queries.len(), leaves, "{name}: a loop whose count does not leave it");
            for own in &queries {
                let stop = own.iter().position(|l| *l == "if (rq_count >= 4095u)").unwrap();
                assert_eq!(own[stop + 1..stop + 6], ["{", "rq.Abort();", CAP_COUNT, "break;", "}"], "{name}");
                // A hit leaves the loop at once, so a stopped ray has none; its count is only ever the title's cap.
                assert!(own.iter().any(|l| *l == "if (!(65535u > rq_count))"), "{name}");
            }
            loops_seen += queries.len();
        }
        // Without the host's stop the program is the title's alone.
        assert!(!form(&text, &["AMD_VARIANT_NO_CAND_CAP"]).iter().any(|l| l.trim() == CAP_COUNT), "{name}");
    }
    assert_eq!((found, loops_seen), (20, 2 * 256));
}

#[test]
fn on_a_hit_the_guarded_form_reads_what_the_unguarded_one_reads() {
    // (name, getter) of each read, in order.
    let reads = |lines: &[String]| -> Vec<(String, String)> {
        lines
            .iter()
            .map(|l| l.trim())
            .filter(|l| HIT_ONLY.iter().any(|g| l.contains(g)))
            .map(|l| {
                let (_, value) = l.split_once(" = ").unwrap_or(("", l));
                // Some programs select a getter's value by the hit in the unguarded form: `h ? value : 0u;`.
                let value = value.trim_end_matches(';');
                let value = match value.split_once("_hit ? ").and_then(|(_, v)| v.strip_suffix(" : 0u")) {
                    Some(v) => v.strip_prefix('(').and_then(|v| v.strip_suffix(')')).unwrap_or(v),
                    None => value,
                };
                (target(l).unwrap_or_default().to_owned(), value.to_owned())
            })
            .collect()
    };
    let mut both = 0;
    for (name, text) in programs().into_iter().filter(|(_, t)| t.contains(GUARD)) {
        both += 1;
        assert_eq!(reads(&form(&text, &[GUARD])), reads(&form(&text, &[])), "{name}");
    }
    assert_eq!(both, 13);
}

/// Every form of every program that traces compiles as `apps/bogdy/build.rs` compiles it. With
/// `BOGDY_REPLACE_BASE` naming a folder of the sources before the candidate stop reached them all,
/// their form without it (`rt-uncapped`) is that program byte for byte.
#[test]
#[ignore = "runs dxc (DXC names it) over 59 programs in four forms: minutes"]
fn every_form_of_a_program_that_traces_compiles() {
    let dxc = std::env::var("DXC").expect("DXC names dxc.exe");
    let base = std::env::var_os("BOGDY_REPLACE_BASE").map(PathBuf::from);
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace-amd");
    let out = std::env::temp_dir().join(format!("bogdy-ray-forms-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let compile = |from: PathBuf, to: &str, defines: &[&str]| -> Vec<u8> {
        let to = out.join(to);
        let mut run = std::process::Command::new(&dxc);
        run.args(["-nologo", "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect"]);
        for d in defines {
            run.args(["-D", &format!("{d}=1")]);
        }
        let run = run.arg(&from).arg("-Fo").arg(&to).output().expect("dxc starts");
        assert!(run.status.success(), "{} {defines:?}: {}", from.display(), String::from_utf8_lossy(&run.stderr));
        std::fs::read(&to).unwrap()
    };
    const UNCAPPED: &str = "AMD_VARIANT_NO_CAND_CAP";
    let work = std::sync::Mutex::new(programs().into_iter());
    let same = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some((name, text)) = work.lock().unwrap().next() else { return };
                    let usual = compile(folder.join(&name), &format!("{name}.0"), &[]);
                    let uncapped = compile(folder.join(&name), &format!("{name}.1"), &[UNCAPPED]);
                    assert_ne!(usual, uncapped, "{name}");
                    if text.contains(GUARD) {
                        assert_ne!(compile(folder.join(&name), &format!("{name}.2"), &[GUARD]), usual, "{name}");
                        compile(folder.join(&name), &format!("{name}.3"), &[UNCAPPED, GUARD]);
                    }
                    if let Some(base) = &base {
                        let was = std::fs::read_to_string(base.join(&name)).unwrap();
                        // (the 20 of V2.3 had the switch already: their usual form is what it was)
                        let had = was.contains(UNCAPPED);
                        let before = compile(base.join(&name), &format!("{name}.4"), &[]);
                        assert!(before == if had { usual } else { uncapped }, "{name}: not the program it was");
                        same.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    println!("same as before without the new stop: {}", same.into_inner());
    std::fs::remove_dir_all(&out).unwrap();
}
