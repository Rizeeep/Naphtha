// The interface id, structures, bit field and call sequence below follow
// AMD's `ffx_antilag2_dx12.h` (Anti-Lag 2.0 SDK), which carries this notice:
//
// Copyright (c) 2024 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

//! AMD Radeon Anti-Lag 2 (AMD's driver low latency mode): the
//! driver holds the title's update thread just before a game tick reads its
//! input until the card can take the frame that tick makes, so the input is
//! read as late as it can be and fewer frames wait in the queue. Latency
//! only: it gives no frames a second.
//!
//! Off unless `VICTORY_ANTILAG2=1` (or the settings' `antilag2 = on`, the
//! menu's "AMD Radeon Anti-Lag 2"), and then only on an AMD card whose
//! driver offers it (RX 5000 or newer, Adrenalin 24.7.1 or newer for
//! D3D12). Anywhere else it stays off with one line in the log.
//! `VICTORY_ANTILAG2_MAX_FPS` (default 0, none) is the driver's own frame
//! limit, given with the mode.
//!
//! The calls are those of AMD's header-only SDK (`ffx_antilag2_dx12.h`,
//! AntiLag2-SDK, MIT licence, Copyright (c) 2024 Advanced Micro Devices,
//! Inc.), written here in Rust from that header: `AmdExtD3DCreateInterface`
//! of the driver's already loaded `amdxc64.dll` gives `IAmdExtAntiLagApi`,
//! whose one method `UpdateAntiLagState` takes a version 1 structure (the
//! mode and the frame limit), null (the wait), or a version 2 structure
//! (the frame generation signals). Nothing is loaded that the driver has
//! not loaded already. BaysideVI's `antilag2.rs` (7858ddd5) was read for the
//! idea only; no code is taken from it.
//!
//! Where the layer calls it, by the SDK's rules:
//!
//! - `Update` "just before the input to the game is polled": at the start of
//!   the title's in-game tick on its update thread (`apps/bogdy`
//!   `hooks::ingame_ticking`), whose job
//!   graph reads the pads. The mode is given to the driver there too, only
//!   when it changes, as the SDK's `Update` does. A build with no tick hook
//!   has no place for the wait: the mode stays off, the log says so where
//!   the hooks are placed and the menu's row says so too.
//! - `MarkEndOfFrameRendering` once the frame's work is submitted and
//!   before the present: at the title's present, after the queues ran
//!   ([`frame_rendered`]), only while frame generation runs, the case the
//!   SDK asks for it.
//! - `SetFrameGenFrameType` just before each swap chain present of frame
//!   generation ([`frame_type`]): the layer drives FSR's generation by hand
//!   and presents both pictures itself ([`crate::dlssfg`]), so AMD's
//!   replacement swap chain, which would make this call from the swap
//!   chain's private data, is not there to make it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use windows::core::{GUID, Interface};

/// The switch that asks for the mode, and the one of its frame limit.
pub const SWITCH: &str = "VICTORY_ANTILAG2";
pub const MAX_FPS_SWITCH: &str = "VICTORY_ANTILAG2_MAX_FPS";

/// `IAmdExtAntiLagApi`'s interface id.
const IID_ANTILAG_API: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// `IAmdExtAntiLagApi`'s table: `IUnknown`'s three, then
/// `UpdateAntiLagState(void*)`.
#[repr(C)]
struct Vtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    update_anti_lag_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

/// `APIData_v1`: the mode and the frame limit.
#[repr(C)]
struct StateV1 {
    size: u32,
    version: u32,
    /// 1 on, 2 off.
    mode: u32,
    control: *const u8,
    control_length: u32,
    max_fps: u32,
}

/// `APIData_v2`: the frame generation signals.
#[repr(C)]
struct SignalsV2 {
    size: u32,
    version: u32,
    /// `APIData_v2::Flags`, a bit field from the lowest bit.
    flags: u32,
    frame_index: u64,
    reserved: [u64; 19],
}

const _: () = assert!(size_of::<StateV1>() == 32 && size_of::<SignalsV2>() == 176);
const _: () = assert!(
    std::mem::offset_of!(StateV1, control) == 16
        && std::mem::offset_of!(SignalsV2, frame_index) == 16
);

const MODE_ON: u32 = 1;
const MODE_OFF: u32 = 2;

/// `APIData_v2::Flags`' bits: `unused0`, `unused1`, then these.
#[allow(dead_code)] // VIctory Bogdy: ported from V2.1, not wired on the upstream base yet
const SIGNAL_FRAME_TYPE: u32 = 1 << 2;
#[allow(dead_code)] // VIctory Bogdy: ported from V2.1, not wired on the upstream base yet
const INTERPOLATED: u32 = 1 << 3;
const SIGNAL_END_OF_FRAME: u32 = 1 << 5;

/// The driver's interface: it lives as long as the process, as the host
/// device does, and is never released.
struct Api {
    iface: usize,
}

impl Api {
    /// `UpdateAntiLagState(data)`.
    fn update(&self, data: *mut c_void) -> i32 {
        let this = self.iface as *mut c_void;
        // SAFETY: a live `IAmdExtAntiLagApi` (a COM object whose first word
        // is its table) and null or a structure of a version it takes.
        unsafe {
            let vtbl = *this.cast::<*const Vtbl>();
            ((*vtbl).update_anti_lag_state)(this, data)
        }
    }

    fn signal(&self, flags: u32) -> i32 {
        let mut data = SignalsV2 {
            size: size_of::<SignalsV2>() as u32,
            version: 2,
            flags,
            frame_index: 0,
            reserved: [0; 19],
        };
        self.update((&raw mut data).cast())
    }
}

/// Whether a switch's text asks for the mode: `1`, `on`, `true`, `yes`.
pub fn asked(text: Option<&str>) -> bool {
    text.is_some_and(|t| {
        matches!(
            t.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

/// The driver's frame limit a switch's text gives: 0 (none) for no text,
/// text that is not a number, or 0; at most 1000.
pub fn max_fps(text: Option<&str>) -> u32 {
    text.and_then(|t| t.trim().parse::<u32>().ok())
        .unwrap_or(0)
        .min(1000)
}

/// The mode and the frame limit as one word, for one atomic: on above the
/// limit.
const fn word(on: bool, fps: u32) -> u64 {
    (on as u64) << 32 | fps as u64
}

const fn unword(w: u64) -> (bool, u32) {
    (w >> 32 & 1 != 0, w as u32)
}

/// What is asked for (`UNREAD` before the switches are first read), what
/// was last given to the driver (`NONE` before the first), and whether the
/// driver has the mode on.
static WANTED: AtomicU64 = AtomicU64::new(UNREAD);
static GIVEN: AtomicU64 = AtomicU64::new(NONE);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// V2.8: whether the driver's Anti-Lag 2 is on now (the frame latency wait
/// of `BOGDY_FRAME_LATENCY` steps aside for it).
pub(crate) fn is_on() -> bool {
    ACTIVE.load(Relaxed)
}
const UNREAD: u64 = u64::MAX;
const NONE: u64 = u64::MAX - 1;

/// The driver's interface, or why there is none; looked for when the mode
/// is first asked to be on.
static API: OnceLock<Result<Api, String>> = OnceLock::new();

/// Reads the switches again (the settings changed them): from any thread,
/// taken at the next game tick.
pub fn changed() {
    // Off unless asked (V1.4 measured a frame-rate cost with it on): the
    // switch, else the settings file's `antilag2` (F10 row, AMD only).
    WANTED.store(
        word(
            asked(bogdy_core::switches::var(SWITCH).as_deref()),
            max_fps(bogdy_core::switches::var(MAX_FPS_SWITCH).as_deref()),
        ),
        Relaxed,
    );
}

fn wanted() -> u64 {
    if WANTED.load(Relaxed) == UNREAD {
        changed();
    }
    WANTED.load(Relaxed)
}

/// The title's in-game tick is hooked: the wait has its place.
static TICK_HOOKED: AtomicBool = AtomicBool::new(false);

/// The hook of the title's in-game tick is placed (`apps/bogdy`
/// `hooks::frame_ticks`); without it the mode can never be given.
pub fn tick_hooked() {
    TICK_HOOKED.store(true, Relaxed);
}

/// For the settings menu: how the mode stands now.
pub fn status() -> String {
    let wanted = wanted();
    let (on, _) = unword(wanted);
    if !on {
        return String::new();
    }
    if !TICK_HOOKED.load(Relaxed) {
        return bogdy_core::i18n::text("status.antilag2_no_tick").to_owned();
    }
    if GIVEN.load(Relaxed) != wanted {
        return bogdy_core::i18n::text("status.antilag2_next_frame").to_owned();
    }
    match API.get() {
        Some(Err(why)) => bogdy_core::i18n::format("status.not_there", &[why]),
        _ if !ACTIVE.load(Relaxed) => bogdy_core::i18n::text("status.antilag2_refused").to_owned(),
        _ => String::new(),
    }
}

/// Gives the mode asked for to the driver, one thread at a time (the SDK's
/// `Update`: only when it changed).
#[cold]
fn give(wanted: u64) {
    static GIVING: Mutex<()> = Mutex::new(());
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let (on, fps) = unword(wanted);
    // No host device yet: asked again at the next tick, so the lookup does
    // not keep "no host device" for the whole run.
    if on && API.get().is_none() && crate::host::host().is_none() {
        return;
    }
    // Off with the driver never asked: nothing to tell it.
    let api = if on {
        Some(API.get_or_init(load))
    } else {
        API.get()
    };
    let active = match api {
        None => false,
        Some(Err(why)) => {
            if on {
                tracing::info!("Anti-Lag 2: not available, left off: {why}");
            }
            false
        }
        Some(Ok(api)) => {
            let mut state = StateV1 {
                size: size_of::<StateV1>() as u32,
                version: 1,
                mode: if on { MODE_ON } else { MODE_OFF },
                control: std::ptr::null(),
                control_length: 0,
                max_fps: fps,
            };
            let hr = api.update((&raw mut state).cast());
            if hr < 0 {
                tracing::warn!(
                    hr = format_args!("{hr:#x}"),
                    on,
                    "Anti-Lag 2: the driver refused the mode"
                );
                false
            } else if on {
                tracing::info!(
                    max_fps = fps,
                    "Anti-Lag 2: on; the update thread waits before each game tick for as long as the driver says"
                );
                true
            } else {
                tracing::info!("Anti-Lag 2: off");
                false
            }
        }
    };
    ACTIVE.store(active, Relaxed);
    GIVEN.store(wanted, Relaxed);
}

/// The SDK's `Initialize`: the driver's interface for the host device, in
/// the off state.
fn load() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let host = crate::host::host().ok_or("no host device")?;
    if !host.is_amd() {
        return Err("the card is not an AMD Radeon".into());
    }
    let name: Vec<u16> = "amdxc64.dll\0".encode_utf16().collect();
    // SAFETY: a terminated name; the module is only looked up, not loaded.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return Err("the driver's amdxc64.dll is not loaded".into());
    }
    // SAFETY: a loaded module and a terminated name.
    let create = unsafe { GetProcAddress(module, c"AmdExtD3DCreateInterface".as_ptr().cast()) }
        .ok_or("amdxc64.dll has no AmdExtD3DCreateInterface (driver too old)")?;
    // SAFETY: the export's signature in the SDK's header
    // (`PFNAmdExtD3DCreateInterface`, `__cdecl`).
    let create: unsafe extern "C" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(create) };
    let mut iface: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device (an `IUnknown`), the interface's id and a
    // writable out-pointer.
    let hr = unsafe { create(host.device.as_raw(), &IID_ANTILAG_API, &mut iface) };
    if hr != 0 || iface.is_null() {
        return Err(format!(
            "the driver does not offer it (hr {hr:#x}; needs an RX 5000 or newer and Adrenalin 24.7.1 or newer)"
        ));
    }
    let api = Api {
        iface: iface as usize,
    };
    let mut state = StateV1 {
        size: size_of::<StateV1>() as u32,
        version: 1,
        mode: MODE_OFF,
        control: std::ptr::null(),
        control_length: 0,
        max_fps: 0,
    };
    let hr = api.update((&raw mut state).cast());
    if hr != 0 {
        // SAFETY: the interface just made, released once (the SDK's
        // `DeInitialize`).
        unsafe {
            let vtbl = *iface.cast::<*const Vtbl>();
            ((*vtbl).release)(iface);
        }
        return Err(format!("the driver refused its first state (hr {hr:#x})"));
    }
    tracing::debug!("Anti-Lag 2: the driver's interface is there (amdxc64.dll)");
    Ok(api)
}

/// The interface while the driver has the mode on.
fn active() -> Option<&'static Api> {
    if ACTIVE.load(Relaxed) {
        API.get()?.as_ref().ok()
    } else {
        None
    }
}

/// Since the last line: waits, their microseconds and the longest; ends of
/// frames and frame types signalled; calls the driver refused.
static WAITS: AtomicU64 = AtomicU64::new(0);
static WAITED_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);
static ENDS: AtomicU64 = AtomicU64::new(0);
static TYPES: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// V2.1 `BOGDY_ANTILAG_WITH_FG`: whether Anti-Lag 2 stays on while frame
/// generation runs. Default `0` (paused: the mode is given as off while
/// generation runs, and on again once it stops); `1` the V2.0 way. Ported code: see
/// NOTICE.md. In reported
/// lock-ups Anti-Lag 2 with FSR frame generation held 20-180 ms of every
/// frame. (Since V1.4 our mode is never asked to be on, see [`changed`]: this
/// keeps the pair from coming back with it.)
fn with_fg() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = asked(bogdy_core::switches::var("BOGDY_ANTILAG_WITH_FG").as_deref());
        tracing::info!(
            on,
            "Anti-Lag 2 with frame generation (BOGDY_ANTILAG_WITH_FG; default 0 = paused while frame generation runs)"
        );
        
        on
    })
}

/// Whether frame generation runs (FSR's by hand, or XeSS's).
fn fg_running() -> bool {
    crate::dlssfg::generated_each() != 0 || crate::xefg::status().is_some()
}

/// The mode to give: `wanted`, or off (its frame limit kept) while frame
/// generation runs and `with_fg` is not set.
const fn paused_for_fg(wanted: u64, fg: bool, with_fg: bool) -> u64 {
    if wanted >= NONE {
        return wanted;
    }
    let (on, fps) = unword(wanted);
    if on && fg && !with_fg { word(false, fps) } else { wanted }
}

/// The title's update thread is about to run a game tick, which reads the
/// pads: the SDK's `Update` (a change of mode given first, then the wait).
pub fn tick_begin() {
    let wanted = wanted();
    // (only looked at with the mode asked on: off, the tick is as before)
    let wanted = if wanted < NONE && unword(wanted).0 { paused_for_fg(wanted, fg_running(), with_fg()) } else { wanted };
    if GIVEN.load(Relaxed) != wanted {
        give(wanted);
    }
    let Some(api) = active() else { return };
    let _zone = bogdy_tracy::zone!("Anti-Lag 2: the driver's wait before the game tick");
    let before = Instant::now();
    // Null: the latency-reducing wait (S_OK or S_FALSE).
    if api.update(std::ptr::null_mut()) < 0 {
        REFUSED.fetch_add(1, Relaxed);
    }
    let waited = before.elapsed().as_micros() as u64;
    WAITS.fetch_add(1, Relaxed);
    WAITED_US.fetch_add(waited, Relaxed);
    LONGEST_US.fetch_max(waited, Relaxed);
}

/// The title presents a frame whose work the queues have run: the SDK's
/// `MarkEndOfFrameRendering`, only while frame generation runs (the SDK
/// asks for it with frame generation; without it the driver is given the
/// plain `Update` sequence alone, as in AMD's non-frame-generation case).
pub(crate) fn frame_rendered() {
    let Some(api) = active() else { return };
    if crate::dlssfg::generated_each() == 0 && crate::xefg::status().is_none() {
        return;
    }
    if api.signal(SIGNAL_END_OF_FRAME) < 0 {
        REFUSED.fetch_add(1, Relaxed);
    }
    ENDS.fetch_add(1, Relaxed);
}

/// Frame generation presents a picture: the SDK's `SetFrameGenFrameType`,
/// `interpolated` for a generated one.
#[allow(dead_code)] // VIctory Bogdy: ported from V2.1, not wired on the upstream base yet
pub(crate) fn frame_type(interpolated: bool) {
    let Some(api) = active() else { return };
    let flags = SIGNAL_FRAME_TYPE | if interpolated { INTERPOLATED } else { 0 };
    if api.signal(flags) < 0 {
        REFUSED.fetch_add(1, Relaxed);
    }
    TYPES.fetch_add(1, Relaxed);
}

/// The log's line of what was counted since the last, while the mode is on.
pub(crate) fn line() {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let waits = WAITS.swap(0, Relaxed);
    let waited = WAITED_US.swap(0, Relaxed);
    tracing::debug!(
        "Anti-Lag 2 since the last line: {} waits before a game tick, {:.2} ms on average, the longest {:.1} ms; frame ends {} and frame generation types {} signalled; calls refused {}",
        waits,
        waited as f64 / 1e3 / waits.max(1) as f64,
        LONGEST_US.swap(0, Relaxed) as f64 / 1e3,
        ENDS.swap(0, Relaxed),
        TYPES.swap(0, Relaxed),
        REFUSED.swap(0, Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_ask_for_the_mode_only_when_the_switch_says_on() {
        for on in ["1", "on", " ON ", "true", "yes"] {
            assert!(asked(Some(on)), "{on:?}");
        }
        for off in ["0", "off", "", "2", "enabled"] {
            assert!(!asked(Some(off)), "{off:?}");
        }
        assert!(!asked(None));
    }

    #[test]
    fn should_read_the_frame_limit_as_zero_unless_a_number() {
        assert_eq!(max_fps(None), 0);
        assert_eq!(max_fps(Some("abc")), 0);
        assert_eq!(max_fps(Some(" 60 ")), 60);
        assert_eq!(max_fps(Some("-5")), 0);
        assert_eq!(max_fps(Some("99999")), 1000);
    }

    #[test]
    fn should_pause_the_mode_while_frame_generation_runs_unless_asked() {
        let on = word(true, 90);
        assert_eq!(paused_for_fg(on, true, false), word(false, 90));
        assert_eq!(paused_for_fg(on, true, true), on);
        assert_eq!(paused_for_fg(on, false, false), on);
        assert_eq!(paused_for_fg(word(false, 0), true, false), word(false, 0));
        assert_eq!(paused_for_fg(UNREAD, true, false), UNREAD);
    }

    #[test]
    fn should_keep_mode_and_limit_apart_in_one_word() {
        for (on, fps) in [(false, 0), (true, 0), (true, 60), (false, 1000)] {
            assert_eq!(unword(word(on, fps)), (on, fps));
        }
        assert_ne!(word(true, 0), word(false, 0));
        // Neither sentinel is a word the switches can make.
        assert!(word(true, 1000) < NONE && NONE < UNREAD);
    }

    #[test]
    fn should_match_the_sdk_header_layout_and_bit_field() {
        // `APIData_v1`: four u32, a pointer at 16, two u32.
        assert_eq!(std::mem::offset_of!(StateV1, max_fps), 28);
        // `APIData_v2`: flags at 8, the frame index aligned to 16, 19 more.
        assert_eq!(std::mem::offset_of!(SignalsV2, flags), 8);
        assert_eq!(std::mem::offset_of!(SignalsV2, reserved), 24);
        // unused0, unused1, signalFgFrameType, isInterpolatedFrame,
        // signalGetUserInputIdx, signalEndOfFrameIdx.
        assert_eq!(
            (SIGNAL_FRAME_TYPE, INTERPOLATED, SIGNAL_END_OF_FRAME),
            (4, 8, 32)
        );
        assert_eq!(
            format!("{IID_ANTILAG_API:?}").to_ascii_lowercase(),
            "44085fbe-e839-40c5-bf38-0ebc5ab4d0a6"
        );
    }

    #[test]
    fn should_do_nothing_while_off() {
        // No host device and nothing asked: no driver call, nothing active.
        frame_type(true);
        assert!(active().is_none());
        assert_eq!(TYPES.load(Relaxed), 0);
    }
}
