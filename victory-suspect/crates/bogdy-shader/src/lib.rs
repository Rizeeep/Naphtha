//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod spill;
pub mod structure;

pub use dxbc::{Container, FourCC, Part};
pub use dxil::{DxilProgram, ShaderKind, XboxExtras};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

// Adapted from hodenbaer's #1505 (bbc4959765855a2c1938f800e5d4c37eae6aa3af).
/// Pipeline workers catch translation panics and reuse the thread. Restore
/// each temporary mode on unwind too, before another shader can inherit it.
fn with_translation_setting<T: Copy + 'static, R>(
    key: &'static std::thread::LocalKey<std::cell::Cell<T>>,
    value: T,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore<'a, T: Copy>(&'a std::cell::Cell<T>, T);
    impl<T: Copy> Drop for Restore<'_, T> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }

    key.with(|cell| {
        let _restore = Restore(cell, cell.replace(value));
        f()
    })
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
    /// Valid code the translator cannot handle yet: an opcode name or a construct.
    #[error("GFX10 code at {offset:#x}: {what} is not supported")]
    Unsupported { offset: usize, what: &'static str },
}

/// The translator's own sources, by which translations kept on disk tell
/// whether this translator made them (`bogdy-gpu` `shader_cache`): a
/// rebuild that changed no file here keeps them (the fork upstream,
/// 4436f8f1). Every source file of the crate but the data files of the
/// rules by hash (`emit/by_hash/*.rs` and `emit/sites/table.rs`, the
/// tables read by the code of `emit::by_hash` and `emit::sites`): each
/// translation is kept by what of them applies to its program instead
/// ([`emit::rules_for`]).
pub fn sources() -> &'static [&'static str] {
    &[
        include_str!("bvh.rs"),
        include_str!("dxbc.rs"),
        include_str!("dxil.rs"),
        include_str!("emit/abi.rs"),
        include_str!("emit/alike.rs"),
        include_str!("emit/bitcode.rs"),
        include_str!("emit/bitcode/d2.rs"),
        include_str!("emit/bitcode/loops.rs"),
        include_str!("emit/bitcode/opt.rs"),
        include_str!("emit/bitcode/opt/bounded_loops.rs"),
        include_str!("emit/bitcode/opt/guarded.rs"),
        include_str!("emit/bitcode/opt/mesh_fold.rs"),
        include_str!("emit/bitcode/opt/mesh_fold_v2.rs"),
        include_str!("emit/bitcode/opt/sink_lca.rs"),
        // A single-wave compute group with a divergent loop barrier can need
        // lane pairs even without an entry in the rules by hash.
        include_str!("emit/bitcode/pairs.rs"),
        include_str!("emit/by_hash.rs"),
        include_str!("emit/container.rs"),
        include_str!("emit/counted.rs"),
        include_str!("emit/f16native.rs"),
        include_str!("emit/halves.rs"),
        include_str!("emit/host.rs"),
        include_str!("emit/interphigh.rs"),
        include_str!("emit/intersect.rs"),
        include_str!("emit/lds_join.rs"),
        include_str!("emit/key.rs"),
        include_str!("emit/lower.rs"),
        include_str!("emit/made.rs"),
        include_str!("emit/meshcounts.rs"),
        include_str!("emit/meshexact.rs"),
        include_str!("emit/mod.rs"),
        include_str!("emit/own_bits.rs"),
        include_str!("emit/passes101.rs"),
        include_str!("emit/postfx.rs"),
        include_str!("emit/rect.rs"),
        include_str!("emit/bary_gs.rs"),
        include_str!("emit/rayquery.rs"),
        include_str!("emit/sampler.rs"),
        include_str!("emit/shader.rs"),
        include_str!("emit/sites.rs"),
        include_str!("emit/threading.rs"),
        include_str!("emit/validator.rs"),
        include_str!("emit/wave.rs"),
        include_str!("gfx10/fields.rs"),
        include_str!("gfx10/mod.rs"),
        include_str!("gfx10/opcodes.rs"),
        include_str!("gfx10/sp3.rs"),
        include_str!("io.rs"),
        include_str!("ir.rs"),
        include_str!("lib.rs"),
        include_str!("native.rs"),
        include_str!("resource.rs"),
        include_str!("spill.rs"),
        include_str!("structure.rs"),
    ]
}

/// The switches the translation of a shader reads (`SUSPECT_...`): part of
/// what a kept translation was made with. The screen effect options
/// (`SUSPECT_DEPTH_OF_FIELD`, `SUSPECT_VIGNETTE`, `SUSPECT_DARK_EDGES` and their `F10`
/// rows) are not among them: the translator reads none of them, `bogdy-gpu`'s
/// `shader_cache` takes them from the settings and keys only the programs they change
/// ([`emit::with_postfx_strips`]). Both caches include the effective
/// [`emit::shader_opt`] mask directly, so `SUSPECT_AMD_FAST_FP` changes their
/// keys through the raw override as well as the effective mask.
pub const SWITCHES: &[&str] = &[
    "SUSPECT_ABI_WIDE_LOADS",
    "SUSPECT_ADA_FEEDBACK",
    "SUSPECT_BINDLESS_WIDE",
    "SUSPECT_BOUNDED_LOOPS",
    "SUSPECT_BOUNDED_ROOT_BYTES",
    "SUSPECT_BUNDLE_TABLE_SRVS",
    "SUSPECT_BVH_FENCES",
    "SUSPECT_CLASSIFIER_UINT",
    "SUSPECT_CMP_SAMPLER_FIX",
    "SUSPECT_COHERENT_VIEWS",
    "SUSPECT_EARLY_DEPTH_RECOVER",
    "SUSPECT_EXACT_VIEW_ID",
    "SUSPECT_EXEC_CLEANUP",
    "SUSPECT_EXEC_EDGES",
    "SUSPECT_F16_NATIVE",
    "SUSPECT_FORWARD_RAW_LANES",
    "SUSPECT_GFX_REG_OPT",
    "SUSPECT_HALF_INDEX",
    "SUSPECT_HEAP_FIRST_LANE",
    "SUSPECT_INPUT_CASTS",
    "SUSPECT_INTERP_HIGH_HALF",
    "SUSPECT_JOINED_TABLES",
    "SUSPECT_JOIN_EDGES",
    "SUSPECT_LDS_JOIN",
    "SUSPECT_LIGHTING_GATES",
    "SUSPECT_LOCAL_INPUTS",
    "SUSPECT_LOCAL_LANE_READS",
    "SUSPECT_LOOP_EXIT",
    "SUSPECT_LOOP_LIGHTING_GATES",
    "SUSPECT_LOOP_REPORT",
    "SUSPECT_LOOP_SHAPE",
    "SUSPECT_LOOP_SHAPE_DEMOTE",
    "SUSPECT_LOOP_SHAPE_OFF",
    "SUSPECT_MATERIAL_READS",
    "SUSPECT_MESH_EDGE_FLAGS",
    "SUSPECT_MESH_EXACT",
    "SUSPECT_MESH_FOLD",
    "SUSPECT_MESH_THREAD_BOUNDS",
    "SUSPECT_NEXTGEN_CODEGEN",
    "SUSPECT_NO_LIVE_QUADS",
    "SUSPECT_PACKED_SHIFTS",
    "SUSPECT_PAIRED_SHADOWS",
    "SUSPECT_PINGPONG_EXCHANGE",
    "SUSPECT_PIXEL_WAVE_SKIP",
    "SUSPECT_PLAIN_INTS",
    "SUSPECT_PROMOTED_CBV_SHIFT",
    "SUSPECT_PROMOTE_BINDINGS",
    "SUSPECT_PROMOTE_CBVS",
    "SUSPECT_PROMOTE_SAMPLERS",
    "SUSPECT_PROMOTE_SRVS",
    "SUSPECT_PROMOTE_TABLE_SRVS",
    "SUSPECT_PROMOTE_TABLE_UAVS",
    "SUSPECT_REMATERIALIZE",
    "SUSPECT_ROOT_BUDGET_GUARD",
    "SUSPECT_SCHED_LOADS",
    "SUSPECT_SHADER_D2",
    "SUSPECT_SHADER_LOOP_LIMIT",
    "SUSPECT_SHADER_OPT",
    "SUSPECT_SHADER_PACK_101",
    "SUSPECT_SHADER_SINK_LCA",
    "SUSPECT_SHADOW_CS_RELIEF",
    "SUSPECT_SMEM_VEC",
    "SUSPECT_STAGE_WEIGHTS",
    "SUSPECT_UNIFIED_ABI_PLANNER",
    "SUSPECT_UNIFORM_FIRST_LANE",
    "SUSPECT_WAVE32_INTRINSICS",
    "SUSPECT_WAVE_FAST_SKIP",
    "SUSPECT_WAVE_UNIFORM_OPT",
    "SUSPECT_WHOLE_WAVES_101",
];

/// Keep the paired-code allocator fallback and the three paired shadow routes
/// independently reversible via `SUSPECT_PAIRED_SHADOWS=0` (adapted from
/// @frizzynero / nerofrizzy/Whiskey v0.1.1).
pub(crate) fn paired_shadows() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("SUSPECT_PAIRED_SHADOWS")
            .is_ok_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off"))
    })
}

#[cfg(test)]
mod sources_completeness_tests {
    use std::path::{Path, PathBuf};

    fn collect_rs(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                collect_rs(&path, root, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }

    #[test]
    fn sources_includes_emit_abi_and_every_non_table_translator_file() {
        let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&src_root, &src_root, &mut files);
        let listed = super::sources();
        // Explicitly verify the new promoted-ABI planner is hashed into shader cache keys.
        let abi_src = std::fs::read_to_string(src_root.join("emit/abi.rs")).unwrap();
        assert!(
            listed.iter().any(|&s| s == abi_src),
            "bogdy_shader::sources() must include emit/abi.rs"
        );
        for rel in files {
            // Excluded per sources() contract: per-hash rule tables and test-only files.
            if rel.starts_with("emit/by_hash/")
                || rel == "emit/sites/table.rs"
                || rel.ends_with("_tests.rs")
                || rel.ends_with("/tests.rs")
                || rel == "emit/fixture_log.rs"
            {
                continue;
            }
            let content = std::fs::read_to_string(src_root.join(&rel)).unwrap();
            assert!(
                listed.iter().any(|&s| s == content),
                "bogdy_shader::sources() is missing {rel}"
            );
        }
    }
}
