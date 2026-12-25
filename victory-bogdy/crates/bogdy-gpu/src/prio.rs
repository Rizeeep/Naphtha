//! Residency priorities of the card memory every frame uses.
//!
//! Past its budget, the system moves allocations of the process out of the
//! card's memory into the PC's, and the card then reads them over the bus.
//! Without a priority it cannot tell a render target the next pass writes
//! from a texture nothing has read for a minute. `ID3D12Device1::
//! SetResidencyPriority` says which to keep: lower priorities move first.
//!
//! What every frame reads or writes is given HIGH: the title's texture
//! objects, the fed graphics heap, binding's scratch and tables, and what
//! frame generation and sharpening make. Diagnostics' memory is given LOW.
//! The rest keeps the default. The alias pool's heaps are set by
//! `crate::poolheap` (`BOGDY_RESIDENCY_ALIAS_POOL`) and are not repeated here.
//!
//! A priority is set once, where the object is counted (`crate::hostmem`
//! `committed` and `heap`), and only for objects in the card's memory that
//! own it (committed resources and heaps): the system refuses it on placed
//! resources. Only the order of demotion changes: nothing is made, dropped
//! or lowered in quality, and within the budget it changes nothing.
//!
//! `BOGDY_RESIDENCY_PRIORITY`: on by itself on an AMD card of 8 GiB or less
//! (`crate::perf_flags::small_amd`), `1` on any AMD card, `0`/`off` never.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::hostmem::{Place, Pool};

/// What every frame uses. Above it the system's documentation advises against.
const HIGH: D3D12_RESIDENCY_PRIORITY = D3D12_RESIDENCY_PRIORITY_HIGH;
/// What the game can do without.
const LOW: D3D12_RESIDENCY_PRIORITY = D3D12_RESIDENCY_PRIORITY_LOW;

/// The priority of `pool`'s own card memory, or `None` for the default
/// (normal, no call).
pub(crate) fn of(pool: Pool) -> Option<D3D12_RESIDENCY_PRIORITY> {
    match pool {
        Pool::Textures | Pool::FedHeap | Pool::Bind | Pool::FrameGen | Pool::Sharpen => Some(HIGH),
        Pool::Diagnostics => Some(LOW),
        // The alias pool sets its own; the rest keeps the default.
        Pool::AliasPool
        | Pool::Streamed
        | Pool::RayReconstruction
        | Pool::Copies
        | Pool::Geometry
        | Pool::RayTracing
        | Pool::Upload
        | Pool::ReadBack => None,
    }
}

/// Whether priorities are set (see the module comment).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_small_card(&ON, "BOGDY_RESIDENCY_PRIORITY", "residency priorities of the card memory the frame uses")
}

/// V3.0 (T8): whether priorities are given to what is made committed or as
/// a heap anyway: [`on`], or with the memory core on (`crate::core3`) any
/// AMD card where `BOGDY_RESIDENCY_PRIORITY` says nothing. Placement is not
/// changed for it ([`wants`] keeps [`on`]): only the order of demotion.
fn set_on() -> bool {
    // Audit B/C 8: read through the switches, so that a value set only in
    // settings.ini reaches it (`BOGDY_RESIDENCY_PRIORITY=0` there turns
    // priorities off, with the core on too).
    let raw = bogdy_core::switches::var("BOGDY_RESIDENCY_PRIORITY");
    set_on_rule(raw.as_deref(), on, || {
        crate::core3::on() && crate::vendor::card_vendor() == Some(crate::vendor::AMD)
    })
}

/// [`set_on`]'s rule: an explicit on/off value of the switch (`raw`, from the
/// environment or the settings) decides; otherwise [`on`]'s own default
/// (`auto`), or the core's on an AMD card (`core_amd`).
fn set_on_rule(raw: Option<&str>, auto: impl FnOnce() -> bool, core_amd: impl FnOnce() -> bool) -> bool {
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => auto() || core_amd(),
    }
}

/// Whether a placed buffer of `pool` would lose a priority it would have as
/// a committed one (so is made committed while priorities are on).
pub(crate) fn wants(pool: Pool) -> bool {
    of(pool).is_some() && on()
}

static SET: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);

/// Gives `object` (a heap or a committed resource, just made for `pool` at
/// `place`) its pool's priority, if it has one and lies in the card.
pub(crate) fn set(object: &ID3D12Object, pool: Pool, place: Place) {
    if place != Place::Card {
        return;
    }
    let Some(priority) = of(pool) else { return };
    if !set_on() {
        return;
    }
    let Some(host) = crate::host::host() else { return };
    let (Ok(device), Ok(pageable)) = (host.device.cast::<ID3D12Device1>(), object.cast::<ID3D12Pageable>()) else {
        failed(pool, "no ID3D12Device1 or not a pageable object");
        return;
    };
    // SAFETY: one live pageable object of this device and its priority.
    match unsafe { device.SetResidencyPriority(1, &Some(pageable), &priority) } {
        Ok(()) => {
            SET.fetch_add(1, Relaxed);
        }
        Err(e) => failed(pool, &e.to_string()),
    }
}

fn failed(pool: Pool, why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    FAILED.fetch_add(1, Relaxed);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(pool = pool.name(), why, "residency priority: not set (said once; counted)");
    }
}

/// Objects given a priority so far, and calls that failed.
#[allow(dead_code)]
pub(crate) fn counts() -> (u64, u64) {
    (SET.load(Relaxed), FAILED.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_pools_are_high_the_rest_default_diagnostics_low() {
        for pool in crate::hostmem::POOLS {
            let want = match pool {
                Pool::Textures | Pool::FedHeap | Pool::Bind | Pool::FrameGen | Pool::Sharpen => Some(HIGH),
                Pool::Diagnostics => Some(LOW),
                _ => None,
            };
            assert_eq!(of(pool), want, "{pool:?}");
        }
    }

    #[test]
    fn priorities_stay_inside_the_documented_range() {
        assert!(HIGH.0 < D3D12_RESIDENCY_PRIORITY_MAXIMUM.0);
        assert!(LOW.0 < D3D12_RESIDENCY_PRIORITY_NORMAL.0);
    }

    #[test]
    fn the_switch_is_off_with_no_host_and_no_value() {
        // No host in a unit test: not a small AMD card, so not on by itself.
        assert!(!crate::perf_flags::small_amd(false, 0));
        assert!(!wants(Pool::Textures) || std::env::var_os("BOGDY_RESIDENCY_PRIORITY").is_some());
    }

    /// Audit B/C 8: an explicit value of the switch (from the environment or settings.ini,
    /// both through `bogdy_core::switches::var`) decides, the core's default on AMD included;
    /// without one the defaults stand.
    #[test]
    fn should_obey_an_explicit_priority_switch_over_the_cores_default() {
        let never = || -> bool { panic!("not asked with an explicit value") };
        assert!(!set_on_rule(Some("0"), never, never));
        assert!(!set_on_rule(Some(" OFF "), never, never));
        assert!(set_on_rule(Some("1"), never, never));
        assert!(set_on_rule(None, || false, || true), "the core's default on AMD");
        assert!(set_on_rule(Some("auto"), || true, || false), "not a word: the defaults");
        assert!(!set_on_rule(None, || false, || false));
        let source = include_str!("prio.rs").replace("\r\n", "\n");
        let f = &source[source.find("fn set_on() -> bool {").expect("set_on")..];
        let f = &f[..f.find("\n}\n").expect("its end")];
        assert!(f.contains("bogdy_core::switches::var(\"BOGDY_RESIDENCY_PRIORITY\")") && !f.contains("env::var"), "{f}");
    }
}
