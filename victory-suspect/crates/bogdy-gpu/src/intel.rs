//! Intel Arc hosts (experimental: not tested on an Arc card here). Ported from
//! larp 1.4's Arc package (#6591, `daa8e617`; GPL-3.0): see NOTICE.md.
//!
//! Every answer here is false until the host device is made on an Intel
//! adapter, so AMD's and NVIDIA's paths, pipelines and cache keys stay as
//! they were.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_ARCHITECTURE1, D3D12_FEATURE_DATA_ARCHITECTURE1, ID3D12Device,
};

use crate::vendor::INTEL;

/// The host adapter is Intel's.
const VENDOR: u8 = 1;
/// And it runs Windows' own driver (not Wine).
const WINDOWS: u8 = 2;
/// Alchemist (Xe-HPG) or the Xe-LPG integrated Arc.
const XE_HPG: u8 = 4;
/// Battlemage (Xe2), Lunar Lake's included.
const BATTLEMAGE: u8 = 8;
/// An integrated GPU (shares the PC's memory).
const UMA: u8 = 16;

static HOST: AtomicU8 = AtomicU8::new(0);

/// The bits of an adapter of `vendor` and `device_id`, under Wine or not.
fn classify(vendor: u32, device_id: u32, wine: bool) -> u8 {
    if vendor != INTEL {
        return 0;
    }
    let mut bits = VENDOR;
    if !wine {
        bits |= WINDOWS;
    }
    match device_id & 0xff00 {
        // The A-series cards, and Meteor / Arrow Lake's integrated Arc: the
        // same architecture, on the same driver, without barycentrics.
        0x5600 | 0x7d00 => bits |= XE_HPG,
        // The B-series cards and Lunar Lake's Arc 130V / 140V.
        0xe200 | 0x6400 if !wine => bits |= BATTLEMAGE,
        _ => {}
    }
    bits
}

/// Stores what the host adapter is, when its device is made.
pub(crate) fn record(device: &ID3D12Device, vendor: u32, device_id: u32, wine: bool) {
    let mut bits = classify(vendor, device_id, wine);
    if bits != 0 {
        let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
        // SAFETY: the structure and its size match the feature asked.
        let asked = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_ARCHITECTURE1,
                (&raw mut arch).cast(),
                size_of::<D3D12_FEATURE_DATA_ARCHITECTURE1>() as u32,
            )
        };
        if asked.is_ok() && arch.UMA.as_bool() {
            bits |= UMA;
        }
        tracing::info!(
            device = format_args!("{device_id:#06x}"),
            windows = bits & WINDOWS != 0,
            alchemist = bits & XE_HPG != 0,
            battlemage = bits & BATTLEMAGE != 0,
            integrated = bits & UMA != 0,
            "host device: Intel adapter (Arc support is experimental)"
        );
    }
    HOST.store(bits, Ordering::Relaxed);
}

fn is(bits: u8) -> bool {
    HOST.load(Ordering::Relaxed) & bits == bits
}

/// An Intel adapter on Windows' own D3D12: what the workarounds for its driver
/// and compiler (`igc-default64.dll`) are for.
pub(crate) fn is_windows() -> bool {
    is(WINDOWS)
}

/// An Intel adapter, under Windows or Wine.
pub(crate) fn is_vendor() -> bool {
    is(VENDOR)
}

/// Alchemist: workarounds for Battlemage that slow it down are left out.
pub(crate) fn is_xe_hpg() -> bool {
    is(XE_HPG)
}

/// An integrated Intel GPU.
pub(crate) fn is_integrated() -> bool {
    is(VENDOR | UMA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_intel_adapters_are_classified() {
        for vendor in [0, 0x1002, 0x10de, 0x1414] {
            for device in [0x56a1, 0xe20b, 0x7550] {
                assert_eq!(classify(vendor, device, false), 0, "{vendor:#06x} {device:#06x}");
                assert_eq!(classify(vendor, device, true), 0);
            }
        }
    }

    #[test]
    fn alchemist_and_battlemage_by_device_id() {
        assert_eq!(classify(INTEL, 0x56a1, false), VENDOR | WINDOWS | XE_HPG);
        assert_eq!(classify(INTEL, 0x7d55, false), VENDOR | WINDOWS | XE_HPG);
        assert_eq!(classify(INTEL, 0xe20b, false), VENDOR | WINDOWS | BATTLEMAGE);
        assert_eq!(classify(INTEL, 0x64a0, false), VENDOR | WINDOWS | BATTLEMAGE);
        assert_eq!(classify(INTEL, 0xe20b, true), VENDOR);
    }
}
