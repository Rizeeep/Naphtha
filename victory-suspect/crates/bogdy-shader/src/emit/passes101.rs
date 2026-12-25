//! v1.0.1: the switches of the exact passes ported from the family's translators (see
//! NOTICE.md), each off by default so the default translation stays byte for byte as before.
//!
//! Each switch is an environment variable read once: `1`, `on`, `true` or `yes` turn it on;
//! `0`, `off`, `false` or `no` turn it off; unset or anything else gives its default, which is
//! off unless [`PACK`] (`SUSPECT_SHADER_PACK_101`) is on, which turns every pass below on together
//! for one A/B with a single preparation (an explicit `0` on one switch still leaves that pass
//! out). Every name is one of the translator's switches ([`crate::SWITCHES`]), so part of the key
//! of every kept translation: a run with a switch on keeps its translations apart and never
//! replaces those of the default run. Turning one on prepares the shaders again.

use std::cell::Cell;
use std::sync::OnceLock;

/// `Some` for the words that turn a switch on or off, `None` for anything else.
pub(crate) fn switch_word(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// `SUSPECT_SHADER_PACK_101`: every pass of this module on, unless its own switch says `0`.
pub const PACK: &str = "SUSPECT_SHADER_PACK_101";

#[allow(non_upper_case_globals)]
mod cells {
    use super::Cell;
    macro_rules! cells {
        ($($name:ident)*) => { thread_local! { $(pub(crate) static $name: Cell<Option<bool>> = const { Cell::new(None) };)* } };
    }
    cells! { pack shader_d2 sink_lca bounded_loops mesh_fold smem_vec whole_waves }
}

/// [`PACK`] for this run (a test may set it on its thread with [`with_pack`]).
pub(crate) fn pack() -> bool {
    cells::pack.get().unwrap_or_else(|| {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| switch_word(std::env::var(PACK).ok().as_deref()).unwrap_or(false))
    })
}

/// Runs `f` with [`PACK`] set to `on` on this thread.
#[allow(dead_code)]
pub(crate) fn with_pack<R>(on: bool, f: impl FnOnce() -> R) -> R {
    crate::with_translation_setting(&cells::pack, Some(on), f)
}

/// The value of a pass's switch from its variable's value: its own word, else [`pack`].
fn resolved(own: Option<bool>) -> bool {
    own.unwrap_or_else(pack)
}

/// Declares a pass switch: its function, the function that runs a closure with it set on this
/// thread (tests compare both ways), and its variable.
macro_rules! switch {
    ($(#[$doc:meta])* $name:ident, $with:ident, $var:literal) => {
        $(#[$doc])*
        pub(crate) fn $name() -> bool {
            cells::$name.get().unwrap_or_else(|| {
                static OWN: OnceLock<Option<bool>> = OnceLock::new();
                resolved(*OWN.get_or_init(|| switch_word(std::env::var($var).ok().as_deref())))
            })
        }

        /// Runs `f` with the switch set to `on` on this thread.
        #[allow(dead_code)]
        pub(crate) fn $with<R>(on: bool, f: impl FnOnce() -> R) -> R {
            crate::with_translation_setting(&cells::$name, Some(on), f)
        }
    };
}

switch!(
    /// `SUSPECT_SHADER_D2`: wave operations on values the wave holds alike folded, and the exchange
    /// between the halves of a console wave cut in two left out for a value the whole group holds
    /// alike; unsigned compares and min/max settled from value ranges; handles, size queries and
    /// constant reads out of loops; barriers and fences proved needless left out (`bitcode::d2`).
    shader_d2, with_shader_d2, "SUSPECT_SHADER_D2"
);
switch!(
    /// `SUSPECT_SHADER_SINK_LCA`: a value without an effect is made in the block where its uses
    /// meet, not above it, and never into a loop it was outside of.
    sink_lca, with_sink_lca, "SUSPECT_SHADER_SINK_LCA"
);
switch!(
    /// `SUSPECT_BOUNDED_LOOPS`: the iteration guard of a loop proved to end before the limit is
    /// left out (`bitcode::opt::bounded_loops`).
    bounded_loops, with_bounded_loops, "SUSPECT_BOUNDED_LOOPS"
);
switch!(
    /// `SUSPECT_MESH_FOLD`: on a host of 32-lane waves, a mesh program of 64 to 128 threads whose
    /// lanes never meet runs as one wave of 32 that loops (`bitcode::opt::mesh_fold`).
    mesh_fold, with_mesh_fold, "SUSPECT_MESH_FOLD"
);
switch!(
    /// `SUSPECT_SMEM_VEC`: a scalar buffer load of several dwords (and a global load of two to four)
    /// reads up to four of them with one raw load instead of one load, offset sum and wrap test per
    /// dword (`lower.rs` `raw_load_dwords`). The same bytes, but where a read starts within 12
    /// bytes below 2^32, an offset no console view holds.
    smem_vec, with_smem_vec, "SUSPECT_SMEM_VEC"
);
switch!(
    /// `SUSPECT_WHOLE_WAVES_101`: the compute programs of `by_hash::WHOLE_101` run as whole
    /// console waves (two console lanes to a thread, or the branches around their cross-lane
    /// code taken by the whole wave), and lane pairs also take groups of several console waves
    /// with group memory of their own (also for the programs already paired by hash); a program
    /// the form refuses keeps its other form.
    whole_waves, with_whole_waves, "SUSPECT_WHOLE_WAVES_101"
);

/// The variables of this module, [`PACK`] first: each is in [`crate::SWITCHES`].
pub const NAMES: [&str; 7] = [
    PACK,
    "SUSPECT_SHADER_D2",
    "SUSPECT_SHADER_SINK_LCA",
    "SUSPECT_BOUNDED_LOOPS",
    "SUSPECT_MESH_FOLD",
    "SUSPECT_SMEM_VEC",
    "SUSPECT_WHOLE_WAVES_101",
];

/// The switches of this module that are on in this run, for the log at the first translation.
pub fn summary() -> Vec<&'static str> {
    let on = [
        pack(),
        shader_d2(),
        sink_lca(),
        bounded_loops(),
        mesh_fold(),
        smem_vec(),
        whole_waves(),
    ];
    NAMES.iter().zip(on).filter(|&(_, on)| on).map(|(&n, _)| n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_switch_is_part_of_the_translations_key() {
        for name in NAMES {
            assert!(crate::SWITCHES.contains(&name), "{name}");
        }
    }

    #[test]
    fn switch_words_parse_and_anything_else_is_the_default() {
        for on in ["1", "on", "TRUE", " yes "] {
            assert_eq!(switch_word(Some(on)), Some(true), "{on}");
        }
        for off in ["0", "off", "False", "no"] {
            assert_eq!(switch_word(Some(off)), Some(false), "{off}");
        }
        for other in [None, Some(""), Some("2"), Some("maybe")] {
            assert_eq!(switch_word(other), None, "{other:?}");
        }
    }

    #[test]
    fn every_pass_is_off_by_default_and_the_pack_turns_them_on_unless_one_says_no() {
        // (Unset on this thread's overrides; the run's variables are unset in the tests.)
        if std::env::var_os(PACK).is_some() || NAMES.iter().any(|n| std::env::var_os(n).is_some()) {
            return;
        }
        assert_eq!(summary(), Vec::<&str>::new());
        assert!(!resolved(None));
        with_pack(true, || {
            assert!(resolved(None));
            assert!(!resolved(Some(false)));
            assert!(shader_d2() && sink_lca() && bounded_loops() && mesh_fold() && smem_vec() && whole_waves());
            with_sink_lca(false, || assert!(!sink_lca() && shader_d2()));
        });
        assert!(!shader_d2());
    }
}
