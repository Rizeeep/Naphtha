//! V2.8: the shared tile handoff of the five 32-thread shadow-ray replacements of the AMD set
//! (`shaders/replace-amd`). One lane stores the tile's slot in group memory and the others read
//! it; without a group barrier between them the compiler may let a lane read the slot before the
//! store lands (shadows that flicker or come out in blocks). Each barrier sits where every lane
//! of the group reaches it. Idea and checks from larp #313 (5c252054e, GPL-3.0-or-later, credited
//! in NOTICE.md), applied to our own replacement texts.

const SYNC: &str = "GroupMemoryBarrierWithGroupSync();";

fn body(source: &str) -> String {
    let (_, main) = source.split_once("void comp_main()").expect("compute body");
    let (body, _) = main.split_once("[WaveSize(32)]").expect("entry point");
    body.lines().map(|line| line.split("//").next().unwrap_or("").trim()).collect()
}

fn depth(code: &str) -> usize {
    code.matches('{').count() - code.matches('}').count()
}

/// Whether the first barrier comes after `write`, before any `read` that follows it, at brace
/// depth `level` (the checkerboard pass at function scope, the others in one uniform mode check).
fn ordered(code: &str, write: &str, read: &str, level: usize) -> bool {
    let Some((before, after)) = code.split_once(SYNC) else {
        return false;
    };
    let Some((_, pending)) = before.split_once(write) else {
        return false;
    };
    depth(before) == level && !pending.contains(read) && after.contains(read)
}

#[test]
fn checkerboard() {
    let code = body(include_str!("../../../shaders/replace-amd/559d9f0184e15fe3.compute.hlsl"));
    assert!(ordered(&code, "_67[0u] = _5529;", "_67[0u]", 1));
}

#[test]
fn half() {
    let code = body(include_str!("../../../shaders/replace-amd/002e93a6cc2aa355.compute.hlsl"));
    assert!(ordered(&code, "_79[512u] = _17861;", "_79[512u]", 2));
}

#[test]
fn quarter() {
    let code = body(include_str!("../../../shaders/replace-amd/0e64f14fae060d04.compute.hlsl"));
    assert!(code.contains("uint _19578 = (_19174 + 2080u) >> 2u;"));
    assert!(ordered(&code, "_91[(_19174 + 2080u) >> 2u] = _19544;", "_91[_19578]", 2));
}

#[test]
fn eighth() {
    let code = body(include_str!("../../../shaders/replace-amd/96ccb14ef981fd85.compute.hlsl"));
    assert!(code.contains("uint _22651 = (_22213 + 2112u) >> 2u;"));
    assert!(ordered(&code, "_92[(_22213 + 2112u) >> 2u] = _22614;", "_92[_22651]", 2));
}

#[test]
fn full_adaptive() {
    let code = body(include_str!("../../../shaders/replace-amd/dbdbf36298727135.compute.hlsl"));
    assert!(ordered(&code, "_77[512u] = _33649;", "_77[512u]", 2));
    let (before, after) = code.split_once(SYNC).expect("tile barrier");
    let (outer, lanes) = before.split_once("if (_35269)").expect("outer lane branch");
    assert!(outer.contains("bool runTail = false;"));
    assert_eq!(code.matches("runTail").count(), 3);
    let (_, producer) = lanes.split_once("if (_35315){").expect("inner lane branch");
    assert!(producer.contains("runTail = true;}_35267 = _36554;}else{_35267 = _36543;}"));
    let tail = after.strip_prefix("if (runTail){").expect("guarded tail");
    let (inputs, _) = tail.split_once("_77[512u]").expect("tile read");
    assert!(!inputs.contains('}'), "read escaped runTail");
    for (operand, usage) in [
        ("_33227", "_33777 = 0.5f + float(_33227);"),
        ("_33228", "_33660 = float(_33228);"),
        ("_33229", "_33772 = float(_33229);"),
        ("_33231", "_33676 = 0.5f + float(_33231);"),
    ] {
        assert!(outer.contains(&format!("uint {operand};")), "{operand} must survive both branches");
        assert_eq!(producer.matches(&format!("{operand} = ")).count(), 2, "missing {operand} assignment");
        assert!(tail.contains(usage), "lost {operand} in tail");
    }
}

#[test]
fn rejects_missing_or_late_sync() {
    let check = |code: &str| ordered(code, "store;", "load;", 1);
    assert!(check(&format!("{{store;{SYNC}load;}}")));
    assert!(!check("{store;load;}"));
    assert!(!check(&format!("{{store;load;{SYNC}}}")));
}

#[test]
fn rejects_sync_inside_either_lane_branch() {
    let check = |code: &str| ordered(code, "_77[512u] = _33649;", "_77[512u]", 2);
    let start = "{{if (_35269){if (_35315){_77[512u] = _33649;";
    let end = "if (runTail){uint x = _77[512u];}}}";
    assert!(check(&[start, "}}", SYNC, end].concat()));
    assert!(!check(&[start, "}", SYNC, "}", end].concat()));
    assert!(!check(&[start, SYNC, "}}", end].concat()));
}
