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
//! `crate::poolheap` (`SUSPECT_RESIDENCY_ALIAS_POOL`) and are not repeated here.
//!
//! A priority is set once, where the object is counted (`crate::hostmem`
//! `committed` and `heap`), and only for objects in the card's memory that
//! own it (committed resources and heaps): the system refuses it on placed
//! resources. Only the order of demotion changes: nothing is made, dropped
//! or lowered in quality, and within the budget it changes nothing.
//!
//! `SUSPECT_RESIDENCY_PRIORITY=1` sets them; off by default.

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
    crate::perf_flags::env_opt_in(&ON, "SUSPECT_RESIDENCY_PRIORITY", "residency priorities of the card memory the frame uses")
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
    if !on() {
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
        assert!(!wants(Pool::Textures) || std::env::var_os("SUSPECT_RESIDENCY_PRIORITY").is_some());
    }
}
