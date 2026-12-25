//! V3.0 (T8): what the core tells the system and hears from it
//! (module comment of `crate::core3`):
//! - the memory reservation (`IDXGIAdapter3::SetVideoMemoryReservation`):
//!   what the frame cannot do without, at most what the system has available
//!   for one, so that the system demotes other memory before ours;
//! - the trim notifications (`ID3D12Device15::RegisterTrimNotificationCallback`,
//!   Agility SDK 1.619 and later; not in the `windows` crate, so its table is
//!   laid out here from the SDK's `d3d12.h`): the bytes asked go to the
//!   texture cache (`crate::core3::budget::ask_trim`); a periodic trim drops
//!   the cache's cold textures;
//! - eviction and residency of the quarantine's heaps (`crate::core3::lifetime`).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, HRESULT, Interface};

/// Whether `heap` lies in the card's memory with no CPU view (what eviction
/// gives back to the card): a default heap, or a custom one in the card's
/// pool with no CPU access.
pub(crate) fn on_card(heap: &ID3D12Heap) -> bool {
    // SAFETY: a plain query of a live heap.
    let p = unsafe { heap.GetDesc() }.Properties;
    p.Type == D3D12_HEAP_TYPE_DEFAULT
        || (p.Type == D3D12_HEAP_TYPE_CUSTOM
            && p.MemoryPoolPreference == D3D12_MEMORY_POOL_L1
            && p.CPUPageProperty == D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE)
}

/// Evicts `objects` (heaps of the card no submission running or to run
/// reads: the caller's proof, `crate::core3::lifetime`).
pub(crate) fn evict(objects: &[ID3D12Pageable]) -> windows::core::Result<()> {
    let Some(host) = crate::host::host() else { return Ok(()) };
    if objects.is_empty() {
        return Ok(());
    }
    let objects: Vec<Option<ID3D12Pageable>> = objects.iter().cloned().map(Some).collect();
    // SAFETY: live objects of this device; none is read by the card meanwhile.
    unsafe { host.device.Evict(&objects) }
}

/// Makes `objects` resident again; returns once they are.
pub(crate) fn make_resident(objects: &[ID3D12Pageable]) -> windows::core::Result<()> {
    let Some(host) = crate::host::host() else { return Ok(()) };
    if objects.is_empty() {
        return Ok(());
    }
    let objects: Vec<Option<ID3D12Pageable>> = objects.iter().cloned().map(Some).collect();
    // SAFETY: live objects of this device.
    unsafe { host.device.MakeResident(&objects) }
}

/// The reservation asked last, in bytes (0: none yet).
static RESERVED: AtomicU64 = AtomicU64::new(0);
/// Reservations asked since the start, and refusals.
static RESERVATIONS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The reservation moves only by this much or more.
const RESERVE_STEP: u64 = 256 << 20;

/// Asks the system to reserve `required` bytes of the card for the process
/// (at most what it has available for a reservation), if that moved by
/// [`RESERVE_STEP`] since the last ask. Called by the core's tick.
pub(crate) fn reserve(required: u64) {
    let Some(host) = crate::host::host() else { return };
    let Some(available) = host.memory_reservation_room() else { return };
    let want = super::budget::reservation(required, available);
    let last = RESERVED.load(Relaxed);
    if want.abs_diff(last) < RESERVE_STEP {
        return;
    }
    RESERVATIONS[0].fetch_add(1, Relaxed);
    match host.set_memory_reservation(want) {
        Ok(()) => {
            RESERVED.store(want, Relaxed);
            if last == 0 {
                tracing::info!(
                    reserved_mb = want >> 20,
                    available_mb = available >> 20,
                    "memory core V3: {} MB of the card reserved for what the frame cannot do without \
                     (SetVideoMemoryReservation; {} MB available for one)",
                    want >> 20,
                    available >> 20
                );
            }
        }
        Err(e) => {
            if RESERVATIONS[1].fetch_add(1, Relaxed) == 0 {
                tracing::warn!(error = %e, want_mb = want >> 20, "memory core V3: the reservation was refused (said once)");
            }
        }
    }
}

/// The reservation now, and reservations asked and refused.
pub(crate) fn reservation_counts() -> [u64; 3] {
    [RESERVED.load(Relaxed), RESERVATIONS[0].load(Relaxed), RESERVATIONS[1].load(Relaxed)]
}

/// `ID3D12Device15`'s id (Agility SDK `d3d12.h`).
const IID_DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);

/// `D3D12_TRIM_NOTIFICATION_FLAGS`.
const TRIM_PERIODIC: u32 = 0x1;
const TRIM_TO_BUDGET: u32 = 0x4;

/// `D3D12_TRIM_NOTIFICATION`.
#[repr(C)]
struct TrimNotification {
    context: *mut c_void,
    flags: u32,
    bytes: u64,
}

/// `D3D12_REGISTER_TRIM_NOTIFICATION`.
#[repr(C)]
struct RegisterTrim {
    callback: Option<unsafe extern "system" fn(*const TrimNotification)>,
    context: *mut c_void,
    cookie: u32,
}

/// `ID3D12Device15`'s table: `ID3D12Device14`'s, then its own first two
/// methods (the rest are not called).
#[repr(C)]
struct Device15Vtbl {
    base: ID3D12Device14_Vtbl,
    register: unsafe extern "system" fn(*mut c_void, *mut RegisterTrim) -> HRESULT,
    unregister: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
}

/// Trim notifications since the start: to the budget, periodic.
static TRIM_NOTES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// A periodic trim asked: the cache drops its cold textures at its next look.
static COLD_SWEEP: AtomicBool = AtomicBool::new(false);

/// The system's trim notification: atomics only (any thread of the system's).
unsafe extern "system" fn on_trim(note: *const TrimNotification) {
    if note.is_null() {
        return;
    }
    // SAFETY: the runtime passes a notification valid for the call.
    let (flags, bytes) = unsafe { ((*note).flags, (*note).bytes) };
    if flags & TRIM_TO_BUDGET != 0 {
        TRIM_NOTES[0].fetch_add(1, Relaxed);
        super::budget::ask_trim(bytes);
    }
    if flags & TRIM_PERIODIC != 0 {
        TRIM_NOTES[1].fetch_add(1, Relaxed);
        COLD_SWEEP.store(true, Relaxed);
    }
}

/// Whether a periodic trim asked for the cold textures to go, taken.
pub(crate) fn take_cold_sweep() -> bool {
    COLD_SWEEP.load(Relaxed) && COLD_SWEEP.swap(false, Relaxed)
}

/// Trim notifications to the budget and periodic since the start.
pub(crate) fn trim_notes() -> [u64; 2] {
    std::array::from_fn(|i| TRIM_NOTES[i].load(Relaxed))
}

/// Registers [`on_trim`] with the device once (said either way).
pub(crate) fn register_trim() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(host) = crate::host::host() else { return };
        let mut raw = std::ptr::null_mut();
        // SAFETY: a plain QueryInterface of the live device into our pointer.
        let found = unsafe { host.device.query(&IID_DEVICE15, &mut raw) };
        if found.is_err() || raw.is_null() {
            tracing::info!("memory core V3: the device has no trim notifications (ID3D12Device15); the budget's falls are watched instead");
            return;
        }
        // SAFETY: `raw` is a reference to an `ID3D12Device15` the query gave
        // us; its table begins with `ID3D12Device14`'s, as `d3d12.h` lays it out.
        let registered = unsafe {
            let device = windows::core::IUnknown::from_raw(raw);
            let vtbl = *(raw as *const *const Device15Vtbl);
            let mut reg = RegisterTrim { callback: Some(on_trim), context: std::ptr::null_mut(), cookie: 0 };
            let hr = ((*vtbl).register)(raw, &mut reg);
            drop(device);
            hr.ok().map(|()| reg.cookie)
        };
        match registered {
            Ok(cookie) => {
                TRIM_COOKIE.store(cookie_slot(cookie), Relaxed);
                tracing::info!(cookie, "memory core V3: trim notifications registered (ID3D12Device15)");
            }
            Err(e) => tracing::info!(error = %e, "memory core V3: trim notifications not registered; the budget's falls are watched instead"),
        }
    });
}

/// Audit B/C 7: the cookie of the registered trim callback, kept one past
/// its value so that 0 means none ([`cookie_slot`]).
static TRIM_COOKIE: AtomicU64 = AtomicU64::new(0);

/// A cookie as kept in [`TRIM_COOKIE`] (any `u32`, 0 included).
fn cookie_slot(cookie: u32) -> u64 {
    u64::from(cookie) + 1
}

/// The cookie kept in `slot`, taken once: `None` with none registered.
fn take_cookie(slot: &AtomicU64) -> Option<u32> {
    match slot.swap(0, Relaxed) {
        0 => None,
        kept => u32::try_from(kept - 1).ok(),
    }
}

/// Audit B/C 7: unregisters [`on_trim`] at the run's end
/// (`ID3D12Device15::UnregisterTrimNotificationCallback`), once; nothing if
/// it was never registered.
pub(crate) fn unregister_trim() {
    let Some(cookie) = take_cookie(&TRIM_COOKIE) else { return };
    let Some(host) = crate::host::host() else { return };
    let mut raw = std::ptr::null_mut();
    // SAFETY: a plain QueryInterface of the live device into our pointer.
    let found = unsafe { host.device.query(&IID_DEVICE15, &mut raw) };
    if found.is_err() || raw.is_null() {
        return;
    }
    // SAFETY: `raw` is a reference to an `ID3D12Device15` the query gave us
    // (released when `device` drops); its table as `register_trim` reads it.
    let hr = unsafe {
        let device = windows::core::IUnknown::from_raw(raw);
        let vtbl = *(raw as *const *const Device15Vtbl);
        let hr = ((*vtbl).unregister)(raw, cookie);
        drop(device);
        hr
    };
    match hr.ok() {
        Ok(()) => tracing::info!(cookie, "memory core V3: trim notifications unregistered at the run's end"),
        Err(e) => tracing::info!(error = %e, cookie, "memory core V3: trim notifications could not be unregistered at the run's end"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_lay_out_the_trim_structures_as_the_sdk_does() {
        // x64: pointer, flags (padded), bytes; callback, context, cookie (padded).
        assert_eq!(std::mem::size_of::<TrimNotification>(), 24);
        assert_eq!(std::mem::offset_of!(TrimNotification, bytes), 16);
        assert_eq!(std::mem::size_of::<RegisterTrim>(), 24);
        assert_eq!(std::mem::offset_of!(Device15Vtbl, register), std::mem::size_of::<ID3D12Device14_Vtbl>());
    }

    /// Audit B/C 7: the registered cookie (0 included) is kept and taken once for the
    /// unregistering; with none registered nothing is unregistered.
    #[test]
    fn should_keep_the_trim_cookie_and_hand_it_once() {
        let slot = AtomicU64::new(0);
        assert_eq!(take_cookie(&slot), None);
        slot.store(cookie_slot(0), Relaxed);
        assert_eq!(take_cookie(&slot), Some(0));
        assert_eq!(take_cookie(&slot), None, "once");
        slot.store(cookie_slot(u32::MAX), Relaxed);
        assert_eq!(take_cookie(&slot), Some(u32::MAX));
        // No host in a unit test: nothing to unregister, and no panic.
        unregister_trim();
    }

    #[test]
    fn should_send_a_budget_trim_to_the_cache_and_a_periodic_one_to_the_cold_sweep() {
        let _ = take_cold_sweep();
        let note = TrimNotification { context: std::ptr::null_mut(), flags: TRIM_TO_BUDGET | TRIM_PERIODIC, bytes: 0 };
        // SAFETY: a notification of ours, valid for the call.
        unsafe { on_trim(&note) };
        assert!(take_cold_sweep());
        assert!(!take_cold_sweep());
        // SAFETY: a null notification is ignored.
        unsafe { on_trim(std::ptr::null()) };
    }
}
