//! What this PC is, as far as the settings' recommendations, the monitor and
//! the reports go by it: the card the game really renders on (on a laptop with
//! two, the NVIDIA one: `crate::adapter`), its generation and memory, what
//! Windows lets this process use of it, the driver, the processor, the memory
//! and the screen. Read-only; nothing here names the player or the PC.
//!
//! Facts that do not change are asked once. Not for the thread that presents:
//! the first call loads the driver's management library.

use std::sync::OnceLock;

use crate::sensors;
use crate::vendor::NvArch;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hardware {
    /// The card's name as the driver gives it; empty: none found.
    pub gpu: String,
    pub nvidia: bool,
    pub arch: Option<NvArch>,
    /// `621.47`.
    pub driver: Option<String>,
    /// The memory on the card, bytes (0: not known).
    pub vram: u64,
    /// What Windows lets this process use of it now, bytes; `None`: not said.
    pub budget: Option<u64>,
    /// The PC's memory Windows lends the card's work, bytes. Not the card's.
    pub shared: Option<u64>,
    pub resizable_bar: Option<bool>,
    pub power_limit_w: Option<f32>,
    pub cpu: String,
    pub threads: u32,
    pub ram: u64,
    /// The screen the picture is on: width, height and refresh rate.
    pub screen: Option<(u32, u32, u32)>,
    pub laptop: bool,
    /// A laptop running from its battery.
    pub on_battery: bool,
}

/// What does not change while the program runs.
struct Fixed {
    cpu: String,
    threads: u32,
    ram: u64,
}

fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(|| Fixed {
        cpu: cpu_name().unwrap_or_default(),
        threads: std::thread::available_parallelism().map_or(0, |n| n.get() as u32),
        ram: installed_ram(),
    })
}

/// This PC now.
pub fn now() -> Hardware {
    let card = crate::vendor::card();
    let host = crate::host::host();
    let groups = host.and_then(|h| h.video_memory_groups());
    let nvidia = card.as_ref().is_some_and(|c| c.vendor == crate::vendor::NVIDIA);
    let sensors = if nvidia { sensors::fixed() } else { sensors::Fixed::default() };
    let gpu = card.map(|c| c.name).unwrap_or_default();
    let (battery, on_battery) = power();
    let f = fixed();
    Hardware {
        nvidia,
        arch: crate::vendor::nvidia_arch(),
        driver: sensors.driver.clone(),
        vram: sensors.memory.unwrap_or_else(|| host.map_or(0, |h| h.adapter_memory())),
        budget: groups.map(|g| g[0][0]).filter(|&b| b != 0),
        shared: groups.map(|g| g[1][0]).filter(|&b| b != 0),
        resizable_bar: sensors.resizable_bar(),
        power_limit_w: sensors::latest().and_then(|r| r.power_limit_w),
        cpu: f.cpu.clone(),
        threads: f.threads,
        ram: f.ram,
        screen: screen(),
        laptop: is_laptop(&gpu, battery),
        on_battery,
        gpu,
    }
}

/// A laptop by its card's name, or by its battery (a desktop on a UPS shows a
/// battery too: the card's name alone decides when it says either).
fn is_laptop(gpu: &str, battery: bool) -> bool {
    let name = gpu.to_ascii_lowercase();
    if ["laptop", "max-q", "mobile"].iter().any(|w| name.contains(w)) {
        return true;
    }
    // NVIDIA's RTX 30 and later say "Laptop GPU": one that does not is a desktop card.
    let says = name.contains("rtx 30") || name.contains("rtx 40") || name.contains("rtx 50");
    battery && !says
}

/// Whether there is a battery, and whether the PC runs from it.
fn power() -> (bool, bool) {
    #[repr(C)]
    #[derive(Default)]
    struct Status {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        system: u8,
        life: u32,
        full_life: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut Status) -> i32;
    }
    let mut s = Status::default();
    // SAFETY: a plain query into our structure.
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return (false, false);
    }
    // 128: no battery; 255: not known.
    let battery = s.battery_flag != 255 && s.battery_flag & 128 == 0;
    (battery, battery && s.ac_line == 0)
}

fn cpu_name() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"), wide("ProcessorNameString"));
    let mut text = [0u16; 128];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: names that end in NUL, our buffer and its size in bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let len = (bytes as usize / 2).min(text.len());
    (r == 0).then(|| String::from_utf16_lossy(&text[..len]).trim_end_matches('\0').split_whitespace().collect::<Vec<_>>().join(" "))
}

fn installed_ram() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: our structure, with its size set.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 { m.ullTotalPhys } else { 0 }
}

/// The primary screen's mode.
fn screen() -> Option<(u32, u32, u32)> {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: our structure, with its size set; no name: the primary screen.
    let ok = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool();
    (ok && mode.dmPelsWidth > 0).then_some((mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_tell_a_laptop_by_its_card_first() {
        assert!(is_laptop("NVIDIA GeForce RTX 3060 Laptop GPU", false));
        assert!(is_laptop("NVIDIA GeForce RTX 2070 with Max-Q Design", false));
        assert!(is_laptop("NVIDIA GeForce RTX 2060", true), "RTX 20 laptops do not always say it");
        assert!(!is_laptop("NVIDIA GeForce RTX 3070", true), "a desktop on a UPS");
        assert!(!is_laptop("NVIDIA GeForce RTX 2080", false));
    }

    #[test]
    fn should_read_this_pcs_processor_and_memory() {
        let f = fixed();
        assert!(f.threads > 0 && f.ram > 1 << 30, "{} threads, {} bytes", f.threads, f.ram);
        assert!(!f.cpu.is_empty() && !f.cpu.contains('\0'));
    }
}
