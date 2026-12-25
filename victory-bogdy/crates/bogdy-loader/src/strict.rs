//! `BOGDY_LOADER_STRICT`: the checks of an image's header values against
//! its size in memory, before they are used as addresses.
//!
//! On unless the variable is `0` (or `off`, `false`, `no`), which gives the
//! loader of V2.6.0 back: the way out if a title's image is ever refused by
//! mistake. The checks only refuse what no image the Windows loader maps
//! can have; anything else they find is logged as a warning.

use std::ffi::OsStr;
use std::sync::OnceLock;

const NAME: &str = "BOGDY_LOADER_STRICT";

/// Whether the checks are on (read once).
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = setting(std::env::var_os(NAME).as_deref());
        if !on {
            tracing::warn!(
                "{NAME}=0: the loader does not check the image's header values (as V2.6.0)"
            );
        }
        on
    })
}

/// On for anything but an off word.
fn setting(value: Option<&OsStr>) -> bool {
    let Some(value) = value else { return true };
    let value = value.to_string_lossy();
    !["0", "off", "false", "no"]
        .iter()
        .any(|off| value.trim().eq_ignore_ascii_case(off))
}

/// How many bytes from `base` on belong to the mapping `base` is in (for an
/// image, the view the Windows loader made of it); `None` if the system
/// cannot say.
#[cfg(windows)]
pub(crate) fn mapped_len(base: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_FREE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let query = |at: usize| {
        // SAFETY: plain data, filled by the call.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query about an address, with a buffer of the size given.
        let got = unsafe {
            VirtualQuery(
                at as *const _,
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        (got != 0 && info.State != MEM_FREE).then_some(Region {
            allocation: info.AllocationBase as usize,
            start: info.BaseAddress as usize,
            len: info.RegionSize,
        })
    };
    // One region per run of pages with the same protection: an image has
    // about as many as it has sections.
    walk(base, 1 << 16, query)
}

/// A run of pages the system describes as one: the allocation it belongs
/// to, where it starts and how long it is.
#[derive(Clone, Copy)]
struct Region {
    allocation: usize,
    start: usize,
    len: usize,
}

/// The bytes from `base` to the end of its allocation, region by region as
/// `query` gives them. `None` if `query` knows nothing of `base`, or if the
/// allocation has not ended after `most` regions: a length cut short there
/// would be less than what is mapped, and would refuse a good image.
fn walk(base: usize, most: usize, query: impl Fn(usize) -> Option<Region>) -> Option<usize> {
    let first = query(base)?;
    let mut end = first.start.checked_add(first.len)?;
    for _ in 0..most {
        match query(end) {
            Some(next) if next.allocation == first.allocation => {
                end = next.start.checked_add(next.len)?
            }
            _ => return end.checked_sub(base),
        }
    }
    None
}

#[cfg(not(windows))]
pub(crate) fn mapped_len(_base: usize) -> Option<usize> {
    None
}

/// The size to check an image's values against: `size_of_image` from its
/// header, or what is mapped at `base` if that is less (said in the log:
/// the Windows loader maps all of it).
pub(crate) fn image_limit(base: usize, size_of_image: u32) -> u32 {
    limit_of(size_of_image, mapped_len(base))
}

fn limit_of(size_of_image: u32, mapped: Option<usize>) -> u32 {
    match mapped {
        Some(mapped) if (mapped as u64) < u64::from(size_of_image) => {
            tracing::warn!(
                "image check: SizeOfImage is {size_of_image:#x} but only {mapped:#x} bytes are mapped; checking against those"
            );
            mapped as u32
        }
        _ => size_of_image,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_be_on_unless_an_off_word_is_given() {
        assert!(setting(None));
        for on in ["1", "", "on", "strict", "2"] {
            assert!(setting(Some(OsStr::new(on))), "{on:?}");
        }
        for off in ["0", " 0 ", "off", "OFF", "false", "No"] {
            assert!(!setting(Some(OsStr::new(off))), "{off:?}");
        }
    }

    #[test]
    fn should_take_the_smaller_of_the_header_size_and_the_mapping() {
        assert_eq!(limit_of(0x5000, None), 0x5000);
        assert_eq!(limit_of(0x5000, Some(0x5000)), 0x5000);
        assert_eq!(limit_of(0x5000, Some(0x9000)), 0x5000);
        assert_eq!(limit_of(0x5000, Some(0x4000)), 0x4000);
        assert_eq!(limit_of(u32::MAX, Some(usize::MAX)), u32::MAX);
        assert_eq!(limit_of(0, Some(0x1000)), 0);
    }

    /// An allocation at 0x1000 of `regions` pages, each its own region.
    fn paged(regions: usize) -> impl Fn(usize) -> Option<Region> {
        move |at| {
            let page = at.checked_sub(0x1000)? / 0x1000;
            (page < regions).then_some(Region {
                allocation: 0x1000,
                start: 0x1000 + page * 0x1000,
                len: 0x1000,
            })
        }
    }

    #[test]
    fn should_walk_an_allocation_to_its_end() {
        assert_eq!(walk(0x1000, 16, paged(4)), Some(0x4000));
        assert_eq!(walk(0x2800, 16, paged(4)), Some(0x2800));
        assert_eq!(walk(0x800, 16, paged(4)), None);
        // The next allocation is not part of it.
        let two = |at: usize| {
            paged(4)(at).or_else(|| {
                (at == 0x5000).then_some(Region {
                    allocation: 0x5000,
                    start: 0x5000,
                    len: 0x1000,
                })
            })
        };
        assert_eq!(walk(0x1000, 16, two), Some(0x4000));
    }

    #[test]
    fn should_say_unknown_when_the_regions_run_out_before_the_allocation_ends() {
        // Exactly enough steps to see the end: known.
        assert_eq!(walk(0x1000, 4, paged(4)), Some(0x4000));
        // One step short: unknown, never a length cut short.
        assert_eq!(walk(0x1000, 3, paged(4)), None);
        assert_eq!(walk(0x1000, 0, paged(1)), None);
        assert_eq!(walk(0x1000, 1 << 16, paged(usize::MAX / 0x1000)), None);
        // And unknown means the header's size is the limit.
        assert_eq!(limit_of(0x5000, walk(0x1000, 3, paged(4))), 0x5000);
    }

    #[cfg(windows)]
    #[test]
    fn should_measure_a_mapping_of_ours_to_its_end() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            VirtualAlloc, VirtualFree, VirtualProtect,
        };
        const LEN: usize = 0x4_0000;
        // SAFETY: an allocation of ours, freed below.
        let base = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                LEN,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        } as usize;
        assert_ne!(base, 0);
        // Regions with other protections, like an image's sections.
        let mut old = 0;
        // SAFETY: pages of the allocation.
        unsafe {
            assert_ne!(
                VirtualProtect((base + 0x1000) as *const _, 0x2000, PAGE_READONLY, &mut old),
                0
            );
            assert_ne!(
                VirtualProtect(
                    (base + 0x1_0000) as *const _,
                    0x1000,
                    PAGE_NOACCESS,
                    &mut old
                ),
                0
            );
        }
        assert_eq!(mapped_len(base), Some(LEN));
        assert_eq!(mapped_len(base + 0x1800), Some(LEN - 0x1800));
        assert_eq!(mapped_len(base + LEN - 1), Some(1));
        // SAFETY: the allocation made above.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }
}
