//! The card's own sensors, from NVIDIA's management library (`nvml.dll`, part
//! of the driver): temperature, power and its limit, clocks, what the driver
//! says holds the clocks back, how busy the card is by its own count, and the
//! size of the window the processor sees of its memory (Resizable BAR).
//! Read-only: nothing here sets anything.
//!
//! A thread of its own asks once a second, and only while the monitor or the
//! benchmark wants it ([`want`]); a driver that takes its time to answer never
//! holds a frame up. What the driver does not give is `None`.

use std::ffi::{c_char, c_void};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// One reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub at: Instant,
    pub temperature_c: Option<u32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub core_mhz: Option<u32>,
    pub memory_mhz: Option<u32>,
    /// The share of the last moments in which the card ran anything, of any
    /// program: the driver's count.
    pub busy_pct: Option<u32>,
    pub held: Held,
}

/// What the driver says holds the clocks under what they could be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub heat: bool,
    pub power: bool,
}

/// What does not change while the program runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fixed {
    pub driver: Option<String>,
    /// The memory on the card, bytes.
    pub memory: Option<u64>,
    /// The window of it the processor sees, bytes.
    pub bar: Option<u64>,
}

impl Fixed {
    /// Resizable BAR is in use: the processor sees (nearly) all of the memory,
    /// not the 256 MB window of old.
    pub fn resizable_bar(&self) -> Option<bool> {
        Some(self.bar? > 256 << 20)
    }
}

type Device = *mut c_void;

#[repr(C)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

/// `nvmlPciInfo_t` (version 3).
#[repr(C)]
struct Pci {
    bus_id_legacy: [c_char; 16],
    domain: u32,
    bus: u32,
    device: u32,
    /// The device's id in the high half, the maker's in the low one.
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [c_char; 32],
}

type U32Of = unsafe extern "C" fn(Device, *mut u32) -> i32;
type U32At = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type U64Of = unsafe extern "C" fn(Device, *mut u64) -> i32;
type MemoryOf = unsafe extern "C" fn(Device, *mut Memory) -> i32;

struct Nvml {
    device: usize,
    temperature: Option<U32At>,
    power: Option<U32Of>,
    power_limit: Option<U32Of>,
    clock: Option<U32At>,
    utilization: Option<unsafe extern "C" fn(Device, *mut Utilization) -> i32>,
    held: Option<U64Of>,
    fixed: Fixed,
}

/// `nvmlClocksThrottleReason*`: the bits for power (the software cap and the
/// hardware's brake) and for heat (software and hardware).
const HELD_POWER: u64 = 0x4 | 0x80;
const HELD_HEAT: u64 = 0x20 | 0x40;

fn held(bits: u64) -> Held {
    Held { heat: bits & HELD_HEAT != 0, power: bits & HELD_POWER != 0 }
}

/// The library and the card the engine renders on, found by its PCI ids (the
/// library lists the cards in an order of its own). With two cards of the
/// same model the first is taken.
fn nvml() -> Option<&'static Nvml> {
    static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
    NVML.get_or_init(|| {
        let card = crate::vendor::card()?;
        if card.vendor != crate::vendor::NVIDIA {
            return None;
        }
        let found = load(card.device);
        match &found {
            Ok(n) => tracing::info!(
                driver = n.fixed.driver.as_deref().unwrap_or("?"),
                bar_mb = n.fixed.bar.map(|b| b >> 20),
                "sensors: NVIDIA's management library answers for the card"
            ),
            Err(why) => tracing::info!("sensors: none ({why}); the monitor shows no temperature, power or clocks"),
        }
        found.ok()
    })
    .as_ref()
}

fn load(device_id: u32) -> Result<Nvml, String> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{PCSTR, w};
    // SAFETY: the system folder alone is searched; the driver puts it there.
    let dll = unsafe { LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|e| e.to_string())?;
    let address = |name: &'static [u8]| -> Option<unsafe extern "system" fn() -> isize> {
        // SAFETY: a live module and a name that ends in NUL.
        unsafe { GetProcAddress(dll, PCSTR(name.as_ptr())) }
    };
    macro_rules! function {
        ($name:literal as $t:ty) => {
            // SAFETY: the type is the one `nvml.h` gives the function.
            address(concat!($name, "\0").as_bytes()).map(|f| unsafe { std::mem::transmute::<_, $t>(f) })
        };
    }
    let need = |name: &str| format!("nvml.dll has no {name}");
    let init = function!("nvmlInit_v2" as unsafe extern "C" fn() -> i32).ok_or_else(|| need("nvmlInit_v2"))?;
    let count = function!("nvmlDeviceGetCount_v2" as unsafe extern "C" fn(*mut u32) -> i32).ok_or_else(|| need("the count"))?;
    let by_index = function!("nvmlDeviceGetHandleByIndex_v2" as unsafe extern "C" fn(u32, *mut Device) -> i32)
        .ok_or_else(|| need("the devices"))?;
    let pci = function!("nvmlDeviceGetPciInfo_v3" as unsafe extern "C" fn(Device, *mut Pci) -> i32).ok_or_else(|| need("the ids"))?;
    // SAFETY: the library's own order of calls; every pointer is to a live
    // local of the type the function fills.
    let device = unsafe {
        let r = init();
        if r != 0 {
            return Err(format!("nvmlInit: {r}"));
        }
        let mut n = 0;
        if count(&mut n) != 0 {
            return Err("no count of cards".into());
        }
        (0..n)
            .filter_map(|i| {
                let mut device = std::ptr::null_mut();
                let mut ids: Pci = std::mem::zeroed();
                (by_index(i, &mut device) == 0 && pci(device, &mut ids) == 0).then_some((device, ids.pci_device_id))
            })
            .find(|&(_, id)| id == device_id << 16 | crate::vendor::NVIDIA)
            .ok_or("the card is not in its list")?
            .0
    };
    let memory_of = |f: Option<MemoryOf>| {
        let mut m = Memory { total: 0, free: 0, used: 0 };
        // SAFETY: a live device and a structure of the size it fills.
        f.filter(|f| unsafe { f(device, &mut m) } == 0).map(|_| m.total)
    };
    let driver = function!("nvmlSystemGetDriverVersion" as unsafe extern "C" fn(*mut c_char, u32) -> i32).and_then(|f| {
        let mut text = [0u8; 80];
        // SAFETY: the buffer and its length.
        (unsafe { f(text.as_mut_ptr().cast(), text.len() as u32) } == 0)
            .then(|| text.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect())
    });
    Ok(Nvml {
        device: device as usize,
        temperature: function!("nvmlDeviceGetTemperature" as U32At),
        power: function!("nvmlDeviceGetPowerUsage" as U32Of),
        power_limit: function!("nvmlDeviceGetEnforcedPowerLimit" as U32Of),
        clock: function!("nvmlDeviceGetClockInfo" as U32At),
        utilization: function!("nvmlDeviceGetUtilizationRates" as unsafe extern "C" fn(Device, *mut Utilization) -> i32),
        held: function!("nvmlDeviceGetCurrentClocksThrottleReasons" as U64Of),
        fixed: Fixed {
            driver,
            memory: memory_of(function!("nvmlDeviceGetMemoryInfo" as MemoryOf)),
            bar: memory_of(function!("nvmlDeviceGetBAR1MemoryInfo" as MemoryOf)),
        },
    })
}

impl Nvml {
    fn read(&self) -> Reading {
        let d = self.device as Device;
        let one = |f: Option<U32Of>| {
            let mut v = 0;
            // SAFETY: the library's device and a live u32.
            f.filter(|f| unsafe { f(d, &mut v) } == 0).map(|_| v)
        };
        let at = |f: Option<U32At>, which: u32| {
            let mut v = 0;
            // SAFETY: as above.
            f.filter(|f| unsafe { f(d, which, &mut v) } == 0).map(|_| v)
        };
        let mut used = Utilization { gpu: 0, memory: 0 };
        let mut bits = 0u64;
        Reading {
            at: Instant::now(),
            temperature_c: at(self.temperature, 0),
            // Milliwatts. A laptop card may give none.
            power_w: one(self.power).map(|mw| mw as f32 / 1000.0),
            power_limit_w: one(self.power_limit).map(|mw| mw as f32 / 1000.0),
            core_mhz: at(self.clock, 0),
            memory_mhz: at(self.clock, 2),
            // SAFETY: as above, of the structure it fills.
            busy_pct: self.utilization.filter(|f| unsafe { f(d, &mut used) } == 0).map(|_| used.gpu),
            // SAFETY: as above.
            held: self.held.filter(|f| unsafe { f(d, &mut bits) } == 0).map_or(Held::default(), |_| held(bits)),
        }
    }
}

/// What does not change: asked once, by a thread that may wait for it.
pub fn fixed() -> Fixed {
    nvml().map(|n| n.fixed.clone()).unwrap_or_default()
}

struct State {
    wanted: u32,
    started: bool,
    last: Option<Reading>,
}

static STATE: Mutex<State> = Mutex::new(State { wanted: 0, started: false, last: None });
static WAKE: Condvar = Condvar::new();

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

const EVERY: Duration = Duration::from_secs(1);

/// `who` (`crate::metrics`' bits) starts or stops asking for readings. The
/// thread that reads starts with the first, and sleeps while nobody asks.
pub fn want(who: u32, on: bool) {
    let mut s = state();
    if on {
        s.wanted |= who;
    } else {
        s.wanted &= !who;
        if s.wanted == 0 {
            s.last = None;
        }
    }
    if s.wanted != 0 && !s.started {
        s.started = std::thread::Builder::new().name("suspect-sensors".into()).spawn(watch).is_ok();
    }
    WAKE.notify_one();
}

fn watch() {
    loop {
        {
            let s = state();
            drop(WAKE.wait_while(s, |s| s.wanted == 0).unwrap_or_else(|e| e.into_inner()));
        }
        // A card without the library: nothing to ask, ever.
        let Some(nvml) = nvml() else { return };
        let reading = nvml.read();
        let mut s = state();
        if s.wanted != 0 {
            s.last = Some(reading);
        }
        drop(WAKE.wait_timeout_while(s, EVERY, |s| s.wanted != 0).unwrap_or_else(|e| e.into_inner()));
    }
}

/// The last reading, if it is of the last three seconds.
pub fn latest() -> Option<Reading> {
    state().last.filter(|r| r.at.elapsed() < Duration::from_secs(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_tell_heat_from_power() {
        assert_eq!(held(0), Held::default());
        assert_eq!(held(0x4), Held { heat: false, power: true });
        assert_eq!(held(0x20 | 0x80), Held { heat: true, power: true });
        assert_eq!(held(0x1 | 0x2), Held::default(), "idle and the program's own clocks hold nothing back");
    }

    #[test]
    fn should_call_only_a_window_past_256_mb_a_resizable_bar() {
        let of = |bar| Fixed { bar, ..Fixed::default() }.resizable_bar();
        assert_eq!(of(None), None);
        assert_eq!(of(Some(256 << 20)), Some(false));
        assert_eq!(of(Some(8 << 30)), Some(true));
    }

    /// The structures as `nvml.h` lays them out.
    #[test]
    fn should_lay_the_structures_out_as_the_library_does() {
        assert_eq!(size_of::<Pci>(), 68);
        assert_eq!(std::mem::offset_of!(Pci, pci_device_id), 28);
        assert_eq!((size_of::<Memory>(), size_of::<Utilization>()), (24, 8));
    }

    /// On a PC with an NVIDIA card: the readings are possible ones. Run with
    /// `--ignored` and `--nocapture` to see them (device id in
    /// `SUSPECT_TEST_DEVICE`, hexadecimal).
    #[test]
    #[ignore = "asks this PC's card"]
    fn reads_this_pcs_card() {
        let id = u32::from_str_radix(&std::env::var("SUSPECT_TEST_DEVICE").unwrap(), 16).unwrap();
        let start = Instant::now();
        let n = load(id).unwrap();
        let loaded = start.elapsed();
        let start = Instant::now();
        let r = n.read();
        println!("{:?}\n{r:?}\nloaded in {loaded:?}, read in {:?}", n.fixed, start.elapsed());
        assert!(r.temperature_c.is_some_and(|t| (10..110).contains(&t)));
        assert!(n.fixed.memory.is_some_and(|m| m > 1 << 30));
    }
}
