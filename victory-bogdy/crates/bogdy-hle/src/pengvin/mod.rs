//! V2.8, AMD cards only: fixes of the title's own code ported from PengVIn
//! (GPL-3.0-or-later, credited in NOTICE.md). PengVIn is a Linux port of the
//! same title build (Series X 1.0.2.1); only the title-side fixes are taken,
//! re-done here on our loader. Every site is an RVA from the preferred base
//! `0x140000000`, and its bytes are compared with the mapped image before
//! anything is written: another build, or a site another layer of ours has
//! already changed, leaves the title as it was.
//!
//! None of these touch shaders or pipelines: they are runtime only (the
//! prepared pipeline cache stays valid).

pub mod atpool;
pub mod cbufguard;
pub mod constheap;
pub mod cullarea;
pub mod jobcontexts;
pub mod jobworkers;
pub mod phoneexposure;
pub mod poolfull;
pub mod scenequeue;
pub mod spinfixes;
pub mod titleguards;
pub mod watchdog;

use crate::patched::Patched;

/// The first 16 hex digits of the supported build's BLAKE3 hash.
pub(crate) const KNOWN_BUILD: &str = "b99f876b74d4a77f";

/// A place in the title's code: its RVA, what it is, and its bytes there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Site {
    pub at: usize,
    pub what: &'static str,
    pub bytes: &'static [u8],
}

impl Site {
    /// The first `len` bytes of the site, written over.
    pub(crate) fn first(&self, len: usize) -> Patched {
        debug_assert!(len <= self.bytes.len());
        Patched::new(self.at, len, self.what)
    }

    /// The whole site, written over.
    pub(crate) fn whole(&self) -> Patched {
        self.first(self.bytes.len())
    }
}

/// The sites whose bytes are not the ones expected in the image of `size`
/// bytes at `base`, each as a line for the log.
///
/// # Safety
/// `base..base + size` is the mapped title image.
pub(crate) unsafe fn differing(base: usize, size: usize, sites: &[&Site]) -> Vec<String> {
    let mut bad = Vec::new();
    for site in sites {
        if site.at + site.bytes.len() > size {
            bad.push(format!(
                "+{:#x} ({}): outside the image",
                site.at, site.what
            ));
            continue;
        }
        // SAFETY: inside the mapped image (checked above).
        let got =
            unsafe { std::slice::from_raw_parts((base + site.at) as *const u8, site.bytes.len()) };
        if got != site.bytes {
            bad.push(format!("+{:#x} ({}): {got:02x?}", site.at, site.what));
        }
    }
    bad
}

/// A switch that is on unless `0`/`off`/`false`/`no`.
pub(crate) fn on_unless_off(raw: Option<&str>) -> bool {
    !raw.map(str::trim).is_some_and(|v| {
        v == "0"
            || v.eq_ignore_ascii_case("off")
            || v.eq_ignore_ascii_case("false")
            || v.eq_ignore_ascii_case("no")
    })
}

/// A switch that is off unless `1`/`on`/`true`/`yes`.
pub(crate) fn on_if_asked(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| {
        v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    })
}

/// The value of a guard's own switch `name`; without one, what
/// `BOGDY_TITLE_GUARDS` says for all of them (`1`: on, `0`: off, else nothing).
pub(crate) fn guard(name: &str) -> Option<String> {
    let all = bogdy_core::switches::var(titleguards::SWITCH);
    guard_from(bogdy_core::switches::var(name), all.as_deref())
}

fn guard_from(own: Option<String>, all: Option<&str>) -> Option<String> {
    own.or_else(|| {
        if on_if_asked(all) {
            Some("1".to_owned())
        } else if !on_unless_off(all) {
            Some("0".to_owned())
        } else {
            None
        }
    })
}

/// The places in the title's code the fixes here write over (`crate::patched`):
/// those of all of them, whatever the switches say.
pub(crate) fn patched() -> Vec<Patched> {
    [
        atpool::patched(),
        watchdog::patched(),
        constheap::patched(),
        scenequeue::patched(),
        cbufguard::patched(),
        jobcontexts::patched(),
        poolfull::patched(),
        jobworkers::patched(),
        spinfixes::patched(),
        cullarea::patched(),
        phoneexposure::patched(),
        titleguards::patched(),
    ]
    .concat()
}

/// Whether this is the supported build (`blake3_hex` the image's hash).
pub(crate) fn known(blake3_hex: &str) -> bool {
    blake3_hex.to_ascii_lowercase().starts_with(KNOWN_BUILD)
}

/// Installs every PengVIn fix its switch asks for, on the supported build
/// and an AMD card only.
///
/// # Safety
/// The image of `size` bytes at `base` is the mapped title whose hash is
/// `blake3_hex`, it stays mapped, and no title thread runs yet.
pub unsafe fn install(blake3_hex: &str, base: usize, size: usize) {
    if !bogdy_gpu::vendor::is_amd() || !known(blake3_hex) {
        return;
    }
    // SAFETY (each): the caller's promise.
    unsafe {
        atpool::install(base, size);
        watchdog::install(base, size);
        constheap::install(base, size);
        scenequeue::install(base, size);
        cbufguard::install(base, size);
        jobcontexts::install(base, size);
        poolfull::install(base, size);
        jobworkers::install(base, size);
        spinfixes::install(base, size);
        cullarea::install(base, size);
        phoneexposure::install(base, size);
        titleguards::install(base, size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_switches_both_ways() {
        for v in [None, Some(""), Some("1"), Some("on"), Some("anything")] {
            assert!(on_unless_off(v), "{v:?}");
        }
        for v in ["0", "off", " OFF ", "false", "no"] {
            assert!(!on_unless_off(Some(v)), "{v}");
        }
        for v in ["1", "on", " On ", "true", "yes"] {
            assert!(on_if_asked(Some(v)), "{v}");
        }
        for v in [
            None,
            Some(""),
            Some("0"),
            Some("off"),
            Some("2"),
            Some("report"),
        ] {
            assert!(!on_if_asked(v), "{v:?}");
        }
    }

    #[test]
    fn should_take_the_shared_switch_where_a_guard_has_none_of_its_own() {
        let own = |v: &str| Some(v.to_owned());
        assert_eq!(guard_from(None, None), None);
        assert_eq!(guard_from(None, Some("0")), own("0"));
        assert_eq!(guard_from(None, Some("on")), own("1"));
        assert_eq!(guard_from(None, Some("32")), None, "a number is one guard's");
        assert_eq!(guard_from(own("0"), Some("1")), own("0"));
        assert_eq!(guard_from(own("32"), Some("0")), own("32"));
    }

    #[test]
    fn should_know_only_the_supported_build() {
        assert!(known("B99F876B74D4A77F0123"));
        assert!(!known("0000000000000000"));
    }

    #[test]
    fn should_report_every_differing_site() {
        let image = [0x11u8, 0x22, 0x33, 0x44];
        let base = image.as_ptr() as usize;
        let same = Site {
            at: 1,
            what: "same",
            bytes: &[0x22, 0x33],
        };
        let other = Site {
            at: 2,
            what: "other",
            bytes: &[0x00],
        };
        let outside = Site {
            at: 3,
            what: "outside",
            bytes: &[0x44, 0x55],
        };
        // SAFETY: a buffer of ours standing for the image.
        let bad = unsafe { differing(base, image.len(), &[&same, &other, &outside]) };
        assert_eq!(bad.len(), 2);
        assert!(bad[0].contains("other") && bad[1].contains("outside"));
    }
}
