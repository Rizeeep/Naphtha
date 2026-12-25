//! VIctory Bogdy V2.0: the real maker of a graphics card.
//!
//! DXGI's `VendorId` can lie: a layer that spoofs DXGI (OptiScaler's
//! `Dxgi = auto` when an `nvngx_dlss.dll` is beside the program) shows an AMD
//! card as NVIDIA's `0x10de`, and DXVK's DXGI under Wine shows an NVIDIA card
//! as AMD's `0x1002` unless NVAPI is on. The kernel's WDDM adapter query
//! (`D3DKMTQueryAdapterInfo`, `KMTQAITYPE_PHYSICALADAPTERDEVICEIDS`) gives the
//! PCI id the driver registered, past any user-mode spoofing; without it (Wine,
//! a synthetic adapter), a card whose name says NVIDIA is NVIDIA's whatever id
//! DXGI gives, and (V2.8) a card whose name says AMD, Radeon or RADV under
//! another maker's id is AMD's. Ideas: upstream #4637 (WDDM vendor) and #3541
//! (DXVK's spoofed id).
//!
//! On an AMD card that nothing spoofs, DXGI, the kernel and the name all
//! agree on `0x1002`: every answer here is the one `desc.VendorId` gave
//! before, so every AMD path stays exactly as it was.
//!
//! [`card_vendor`] answers before the host device is made (the F10 menu's
//! rows are chosen at the settings' load), quietly: the same pick
//! [`crate::adapter`] makes, without its log lines.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1;

/// PCI vendor ids.
pub const AMD: u32 = 0x1002;
pub const NVIDIA: u32 = 0x10de;
pub const INTEL: u32 = 0x8086;

/// The vendor of a card DXGI lists with `dxgi` and `description`, given the
/// kernel's answer: the kernel's where it gave one, else NVIDIA's for a card
/// whose name says NVIDIA under AMD's id (DXVK), else DXGI's.
pub(crate) fn resolve(dxgi: u32, description: &str, kernel: Option<u32>) -> u32 {
    // Only a GPU maker's id is taken from the kernel: anything else (a
    // driver that fills the structure otherwise) leaves DXGI's.
    if let Some(kernel) = kernel.filter(|v| matches!(*v, AMD | NVIDIA | INTEL)) {
        return kernel;
    }
    if dxgi == AMD && description.to_ascii_uppercase().contains("NVIDIA") {
        return NVIDIA;
    }
    // V2.8: the reverse. A Radeon shown under another maker's id (Proton's
    // custom vendor id or hidden-AMD option, a DXGI spoof such as `Dxgi = auto`)
    // whose name still says AMD, Radeon or RADV is AMD's; the name of another
    // maker's card is never taken as AMD.
    if dxgi != AMD && names_radeon(description) {
        return AMD;
    }
    dxgi
}

/// V2.8: whether a card's name is an AMD card's (the word AMD or RADV, or
/// Radeon) and names no card of another maker.
fn names_radeon(description: &str) -> bool {
    let upper = description.to_ascii_uppercase();
    let amd = upper.contains("RADEON")
        || upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "AMD" || w == "RADV");
    let other_maker = ["NVIDIA", "GEFORCE", "QUADRO", "TITAN", "TESLA", "INTEL"];
    amd && !other_maker.iter().any(|m| upper.contains(m))
}

/// The real vendor of the card `desc` describes ([`resolve`] with the
/// kernel's answer, asked once per card). An AMD card that DXGI shows under
/// another maker's id is said once in the log.
pub(crate) fn of_desc(desc: &DXGI_ADAPTER_DESC1) -> u32 {
    let name = crate::adapter::name_of(desc);
    let real = resolve(desc.VendorId, &name, kernel_vendor(desc.AdapterLuid));
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if real == AMD && desc.VendorId != AMD && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::info!(
            dxgi = format_args!("{:#06x}", desc.VendorId),
            name = %name,
            "host adapter: an AMD card shown under another maker's id (a translation layer's setting or a DXGI \
             spoof); taken as AMD"
        );
    }
    real
}

/// PCI vendor ids of adapters that are no graphics card: Microsoft's (the
/// Basic Render Driver, a remote or virtual display) and Mesa's (a software
/// Vulkan device under Proton/Wine).
const MICROSOFT: u32 = 0x1414;
const MESA: u32 = 0x10005;

/// V2.8: whether an adapter is a software renderer or no graphics card at all
/// (by its id or its name: llvmpipe, lavapipe, softpipe, SwiftShader, WARP),
/// whatever DXGI's software flag says.
pub(crate) fn software_card(vendor: u32, name: &str) -> bool {
    if matches!(vendor, 0 | MICROSOFT | MESA) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    ["llvmpipe", "lavapipe", "softpipe", "swiftshader", "basic render driver"]
        .iter()
        .any(|s| lower.contains(s))
}

/// The kernel's PCI vendor id of the card at `luid`, cached per card; `None`
/// under Wine, for a zero LUID, or where the query is not there.
pub(crate) fn kernel_vendor(luid: LUID) -> Option<u32> {
    if luid.LowPart == 0 && luid.HighPart == 0 {
        return None;
    }
    static ASKED: Mutex<Vec<(u32, i32, Option<u32>)>> = Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&(_, _, v)) = asked.iter().find(|(lo, hi, _)| *lo == luid.LowPart && *hi == luid.HighPart) {
        return v;
    }
    let v = if crate::host::on_wine() { None } else { query_kernel_vendor(luid) };
    asked.push((luid.LowPart, luid.HighPart, v));
    v
}

fn query_kernel_vendor(luid: LUID) -> Option<u32> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};

    #[repr(C)]
    struct OpenFromLuid {
        luid: LUID,
        adapter: u32,
    }
    #[repr(C)]
    struct Close {
        adapter: u32,
    }
    #[repr(C)]
    struct QueryInfo {
        adapter: u32,
        kind: u32,
        data: *mut std::ffi::c_void,
        size: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct DeviceIds {
        vendor: u32,
        device: u32,
        sub_vendor: u32,
        sub_system: u32,
        revision: u32,
        bus_type: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct QueryDeviceIds {
        physical_adapter_index: u32,
        ids: DeviceIds,
    }
    /// `KMTQAITYPE_PHYSICALADAPTERDEVICEIDS` (WDDM 2.0, Windows 10).
    const PHYSICAL_ADAPTER_DEVICE_IDS: u32 = 31;
    type OpenFn = unsafe extern "system" fn(*mut OpenFromLuid) -> i32;
    type QueryFn = unsafe extern "system" fn(*const QueryInfo) -> i32;
    type CloseFn = unsafe extern "system" fn(*const Close) -> i32;
    static FNS: OnceLock<Option<(OpenFn, QueryFn, CloseFn)>> = OnceLock::new();
    let &(open_fn, query_fn, close_fn) = FNS
        .get_or_init(|| {
            // SAFETY: gdi32's documented WDDM thunks, of these signatures.
            unsafe {
                let gdi = GetModuleHandleW(w!("gdi32.dll")).or_else(|_| LoadLibraryW(w!("gdi32.dll"))).ok()?;
                let open: OpenFn = std::mem::transmute(GetProcAddress(gdi, s!("D3DKMTOpenAdapterFromLuid"))?);
                let query: QueryFn = std::mem::transmute(GetProcAddress(gdi, s!("D3DKMTQueryAdapterInfo"))?);
                let close: CloseFn = std::mem::transmute(GetProcAddress(gdi, s!("D3DKMTCloseAdapter"))?);
                Some((open, query, close))
            }
        })
        .as_ref()?;
    let mut open = OpenFromLuid { luid, adapter: 0 };
    // SAFETY: a structure of the thunk's layout.
    if unsafe { open_fn(&mut open) } != 0 || open.adapter == 0 {
        return None;
    }
    let mut ids = QueryDeviceIds::default();
    let query = QueryInfo {
        adapter: open.adapter,
        kind: PHYSICAL_ADAPTER_DEVICE_IDS,
        data: (&raw mut ids).cast(),
        size: size_of::<QueryDeviceIds>() as u32,
    };
    // SAFETY: a live adapter handle and a buffer of the size given.
    let status = unsafe { query_fn(&query) };
    // SAFETY: the handle opened above.
    let _ = unsafe { close_fn(&Close { adapter: open.adapter }) };
    (status == 0 && ids.ids.vendor != 0).then_some(ids.ids.vendor)
}

/// A card: its real vendor, PCI device id and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub vendor: u32,
    pub device: u32,
    pub name: String,
    /// Memory of its own, in bytes (0: unknown).
    pub memory: u64,
}

impl Card {
    pub(crate) fn of_desc(desc: &DXGI_ADAPTER_DESC1) -> Card {
        Card { vendor: of_desc(desc), device: desc.DeviceId, name: crate::adapter::name_of(desc), memory: desc.DedicatedVideoMemory as u64 }
    }
}

/// The card the host device was made on, once it is.
static DEVICE: OnceLock<Card> = OnceLock::new();

/// The host device was made on `card`.
pub(crate) fn device_made(card: Card) {
    let _ = DEVICE.set(card);
}

/// V2.8: the dedicated card memory (bytes) of the card the host device was
/// made on, once it is (the PS5 preset's card memory guard).
static DEVICE_VRAM: OnceLock<u64> = OnceLock::new();

/// The host device's card has `bytes` of dedicated memory.
pub(crate) fn device_vram_found(bytes: u64) {
    let _ = DEVICE_VRAM.set(bytes);
}

/// [`DEVICE_VRAM`]: `None` until the host device is made.
pub fn device_vram() -> Option<u64> {
    DEVICE_VRAM.get().copied()
}

/// The real vendor of the card the game runs on: the device's card once it
/// is made, else the card [`crate::adapter`] picks (asked quietly, once).
/// `None` when no card is listed.
pub fn card_vendor() -> Option<u32> {
    card().map(|c| c.vendor)
}

/// The card the game runs on ([`card_vendor`]'s).
pub fn card() -> Option<Card> {
    if let Some(card) = DEVICE.get() {
        return Some(card.clone());
    }
    static PICKED: OnceLock<Option<Card>> = OnceLock::new();
    PICKED.get_or_init(crate::adapter::quiet_card).clone()
}

/// The game runs on an AMD card ([`card_vendor`]): the F10 menu shows the
/// AMD-only rows (FSR version, FSR HUD-less, Anti-Lag 2) only then.
pub fn is_amd() -> bool {
    card_vendor() == Some(AMD)
}

/// V2.8: VIctory Bogdy runs on AMD cards only. Shown (log, dialog, start
/// scripts) when the PC has no usable AMD card; Spanish first, then English.
pub const AMD_ONLY_TEXT: &str = "VICTORY BOGDY ES SOLO AMD. Si quieres jugar con NVIDIA, prueba nuestro port \
     VIctory Suspect en nuestra web: https://git.victorybogdy.com/victory-bogdy/victory-suspect\n\
     VICTORY BOGDY IS AMD ONLY. If you want to play on NVIDIA, try our VIctory Suspect port on our website: \
     https://git.victorybogdy.com/victory-bogdy/victory-suspect";

/// V2.8: why an NVIDIA feature (DLSS upscaling or frame generation) is not
/// offered, in the menu and the log: never, on any card.
pub const AMD_ONLY_REASON: &str = "VIctory Bogdy is AMD only";

/// V2.8: [`AMD_ONLY_TEXT`] in a dialog the player sees, before any window of
/// the game exists (`apps/bogdy`, when the start ends with
/// `caps::EXIT_NOT_AMD`). `BOGDY_NO_DIALOG` (any value) leaves only the log
/// and the exit code, for unattended runs.
pub fn show_amd_only_dialog() {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
    use windows::core::{HSTRING, w};
    if std::env::var_os("BOGDY_NO_DIALOG").is_some() {
        return;
    }
    let text = HSTRING::from(AMD_ONLY_TEXT.replace('\n', "\n\n"));
    // SAFETY: a plain modal message box with no owner window.
    unsafe { MessageBoxW(None, &text, w!("VIctory Bogdy"), MB_OK | MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND) };
}

/// V2.8: whether the layer may make its device on a card of `vendor` (the
/// real vendor, [`of_desc`]): AMD only.
pub(crate) fn allowed(vendor: u32) -> bool {
    vendor == AMD
}

/// V2.8: what a list of cards (`(real vendor, software)`) says of the AMD-only
/// rule. `Some(true)`: it holds an AMD hardware card (the same rule as the
/// launcher's `gpu.rs` `amd_adapter`: one anywhere is enough, a hybrid PC with
/// an Intel or another maker's card beside it runs on the AMD one).
/// `Some(false)`: it holds a hardware card of another maker and no AMD one.
/// `None`: no hardware card at all (only the Basic Render Driver or another
/// software renderer, a remote session without a card, a card whose driver
/// failed): not a refusal, the device's own checks then end the start as
/// "no hardware card, install the driver" (`caps::EXIT_NO_HARDWARE_CARD`).
pub(crate) fn amd_verdict(cards: impl IntoIterator<Item = (u32, bool)>) -> Option<bool> {
    let mut other = false;
    for (vendor, software) in cards {
        if software || software_card(vendor, "") {
            continue;
        }
        if allowed(vendor) {
            return Some(true);
        }
        other = true;
    }
    other.then_some(false)
}

/// V2.8: the text of the start that ends because the PC's AMD card has no
/// working driver (Windows lists it as a display device, DXGI shows no AMD
/// card): `caps::EXIT_NO_HARDWARE_CARD`, not the AMD-only refusal.
pub const AMD_NO_DRIVER_TEXT: &str = "TARJETA AMD SIN CONTROLADOR: este PC tiene una tarjeta grafica AMD, pero \
     Windows no le da un controlador que funcione. Instala el controlador mas reciente de AMD Software (Adrenalin) \
     desde la web de AMD, reinicia el PC y vuelve a empezar.\n\
     AMD CARD WITHOUT A WORKING DRIVER: this PC has an AMD graphics card, but Windows gives it no working driver. \
     Install the newest AMD Software (Adrenalin) driver from AMD's website, restart the PC and start again.";

/// V2.8: whether the hardware ids of one display device (`PCI\VEN_xxxx&...`,
/// hardware and compatible ids together) are an AMD graphics card's: PCI
/// vendor 1002 and display class 03.
pub(crate) fn amd_display_ids(ids: &str) -> bool {
    let upper = ids.to_ascii_uppercase();
    upper.contains("VEN_1002") && upper.contains("CC_03")
}

/// V2.8: whether Windows has an AMD graphics card present (a PCI device of
/// vendor 1002 and display class, whatever its driver's state: Code 43, no
/// driver, the Basic Display driver), from the device tree (cfgmgr32, the
/// same signal as the start scripts' display adapters). `false` where it
/// cannot be read and under Wine. Asked once.
pub(crate) fn amd_display_device_present() -> bool {
    static PRESENT: OnceLock<bool> = OnceLock::new();
    *PRESENT.get_or_init(|| !crate::host::on_wine() && pci_display_ids().iter().any(|ids| amd_display_ids(ids)))
}

/// The hardware and compatible ids of every present PCI device, one string
/// per device (empty where cfgmgr32 cannot be asked).
fn pci_display_ids() -> Vec<String> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};

    type SizeFn = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
    type ListFn = unsafe extern "system" fn(*const u16, *mut u16, u32, u32) -> u32;
    type LocateFn = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
    type PropertyFn = unsafe extern "system" fn(u32, u32, *mut u32, *mut std::ffi::c_void, *mut u32, u32) -> u32;
    /// `CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT`.
    const PRESENT_OF_ENUMERATOR: u32 = 0x1 | 0x100;
    /// `CM_DRP_HARDWAREID`, `CM_DRP_COMPATIBLEIDS`.
    const IDS: [u32; 2] = [0x2, 0x3];
    const SUCCESS: u32 = 0;
    type Farproc = unsafe extern "system" fn() -> isize;
    // SAFETY: cfgmgr32's documented exports, of these signatures.
    let Some((size_fn, list_fn, locate_fn, property_fn)) = (unsafe {
        LoadLibraryW(w!("cfgmgr32.dll")).ok().and_then(|lib| {
            Some((
                std::mem::transmute::<Farproc, SizeFn>(GetProcAddress(lib, s!("CM_Get_Device_ID_List_SizeW"))?),
                std::mem::transmute::<Farproc, ListFn>(GetProcAddress(lib, s!("CM_Get_Device_ID_ListW"))?),
                std::mem::transmute::<Farproc, LocateFn>(GetProcAddress(lib, s!("CM_Locate_DevNodeW"))?),
                std::mem::transmute::<Farproc, PropertyFn>(GetProcAddress(lib, s!("CM_Get_DevNode_Registry_PropertyW"))?),
            ))
        })
    }) else {
        return Vec::new();
    };
    let filter: Vec<u16> = "PCI\0".encode_utf16().collect();
    let mut len = 0u32;
    // SAFETY: a length out-parameter and a terminated filter.
    if unsafe { size_fn(&mut len, filter.as_ptr(), PRESENT_OF_ENUMERATOR) } != SUCCESS || len == 0 {
        return Vec::new();
    }
    let mut list = vec![0u16; len as usize];
    // SAFETY: a buffer of the length asked for.
    if unsafe { list_fn(filter.as_ptr(), list.as_mut_ptr(), len, PRESENT_OF_ENUMERATOR) } != SUCCESS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for id in list.split(|&c| c == 0).filter(|id| !id.is_empty()) {
        let id: Vec<u16> = id.iter().copied().chain([0]).collect();
        let mut node = 0u32;
        // SAFETY: a terminated device instance id from the list above.
        if unsafe { locate_fn(&mut node, id.as_ptr(), 0) } != SUCCESS {
            continue;
        }
        let mut text = String::new();
        for property in IDS {
            let mut buffer = [0u16; 2048];
            let mut bytes = size_of_val(&buffer) as u32;
            // SAFETY: a located device node and a buffer of `bytes` bytes.
            let status = unsafe {
                property_fn(node, property, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes, 0)
            };
            if status == SUCCESS {
                let used = (bytes as usize / 2).min(buffer.len());
                text.push_str(&String::from_utf16_lossy(&buffer[..used]).replace('\0', " "));
                text.push(' ');
            }
        }
        out.push(text);
    }
    out
}

/// `BOGDY_GPU_VENDOR=AMD|NVIDIA|INTEL`: the vendor whose card the adapter
/// picker prefers (hybrid laptops); `None` unset or unknown (the pick as
/// before).
pub(crate) fn preferred(asked: Option<&str>) -> Option<u32> {
    match asked?.trim().to_ascii_uppercase().as_str() {
        "AMD" | "RADEON" => Some(AMD),
        "NVIDIA" | "GEFORCE" => Some(NVIDIA),
        "INTEL" => Some(INTEL),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_keep_amd_when_every_source_says_amd() {
        assert_eq!(resolve(AMD, "AMD Radeon RX 9060 XT", Some(AMD)), AMD);
        assert_eq!(resolve(AMD, "AMD Radeon RX 9060 XT", None), AMD);
    }

    #[test]
    fn should_take_the_kernel_over_a_spoofed_dxgi_id() {
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4090", Some(AMD)), AMD);
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4090", Some(INTEL)), INTEL);
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4070", Some(NVIDIA)), NVIDIA);
        assert_eq!(resolve(NVIDIA, "x", Some(0)), NVIDIA);
    }

    #[test]
    fn should_take_nvidia_for_an_nvidia_name_under_amds_id_without_kernel() {
        assert_eq!(resolve(AMD, "NVIDIA GeForce GTX 1080 Ti", None), NVIDIA);
        assert_eq!(resolve(AMD, "nvidia geforce rtx 4070", None), NVIDIA);
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4070", None), NVIDIA);
        assert_eq!(resolve(INTEL, "Intel(R) Arc(TM) A770 Graphics", None), INTEL);
    }

    /// Proton/DXVK's custom vendor id or hidden-AMD option, or a DXGI spoof
    /// without the kernel's answer: a Radeon under another maker's id is AMD's.
    #[test]
    fn should_take_amd_for_a_radeon_name_under_another_makers_id_without_kernel() {
        assert_eq!(resolve(NVIDIA, "AMD Radeon RX 9060 XT", None), AMD);
        assert_eq!(resolve(NVIDIA, "AMD Radeon RX 7900 XTX (RADV NAVI31)", None), AMD);
        assert_eq!(resolve(NVIDIA, "radv navi23", None), AMD);
        assert_eq!(resolve(NVIDIA, "AMD Custom GPU 0405", None), AMD);
        assert_eq!(resolve(INTEL, "Radeon (TM) RX 480 Graphics", None), AMD);
        // The kernel's answer still wins where there is one.
        assert_eq!(resolve(NVIDIA, "AMD Radeon RX 9060 XT", Some(AMD)), AMD);
        assert_eq!(resolve(NVIDIA, "AMD Radeon RX 9060 XT", Some(NVIDIA)), NVIDIA);
    }

    #[test]
    fn should_never_take_a_real_geforce_or_intel_name_as_amd() {
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4070", None), NVIDIA);
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 3060 (AMD Ryzen 7 5800X system)", None), NVIDIA);
        assert_eq!(resolve(NVIDIA, "Quadro RTX 4000", None), NVIDIA);
        assert_eq!(resolve(NVIDIA, "NVIDIA TITAN RTX", None), NVIDIA);
        assert_eq!(resolve(INTEL, "Intel(R) Arc(TM) A770 Graphics", None), INTEL);
        assert_eq!(resolve(NVIDIA, "Camdenton GPU", None), NVIDIA);
        assert_eq!(resolve(0x1414, "Microsoft Basic Render Driver", None), 0x1414);
    }

    #[test]
    fn should_read_the_preferred_vendor_in_any_case() {
        assert_eq!(preferred(None), None);
        assert_eq!(preferred(Some("")), None);
        assert_eq!(preferred(Some("amd")), Some(AMD));
        assert_eq!(preferred(Some(" NVIDIA ")), Some(NVIDIA));
        assert_eq!(preferred(Some("Intel")), Some(INTEL));
        assert_eq!(preferred(Some("matrox")), None);
    }

    #[test]
    fn should_ignore_a_kernel_answer_that_is_no_gpu_maker() {
        assert_eq!(resolve(AMD, "AMD Radeon RX 9060 XT", Some(0x7590)), AMD);
        assert_eq!(resolve(NVIDIA, "NVIDIA GeForce RTX 4070", Some(0x1414)), NVIDIA);
    }

    /// On this machine's cards: the kernel's vendor agrees with DXGI's on
    /// every card nothing spoofs (`cargo test -p bogdy-gpu -- --ignored vendor`).
    #[test]
    #[ignore = "reads this machine's graphics cards"]
    fn should_agree_with_dxgi_on_this_machines_cards() {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
        // SAFETY: plain factory and adapter queries.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
        let mut at = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(at) } {
            let desc = unsafe { adapter.GetDesc1() }.unwrap();
            let kernel = kernel_vendor(desc.AdapterLuid);
            println!("{}: dxgi {:#06x} kernel {kernel:x?} real {:#06x}", crate::adapter::name_of(&desc), desc.VendorId, of_desc(&desc));
            if desc.VendorId != 0x1414 {
                assert_eq!(of_desc(&desc), desc.VendorId);
            }
            at += 1;
        }
        println!("card {:x?}", card());
    }

    #[test]
    fn should_accept_a_pc_only_when_it_has_an_amd_hardware_card() {
        // Hybrid PCs: the AMD card is enough, whatever else is listed.
        assert_eq!(amd_verdict([(AMD, true), (AMD, false), (NVIDIA, false)]), Some(true));
        assert_eq!(amd_verdict([(NVIDIA, false), (AMD, false)]), Some(true));
        assert_eq!(amd_verdict([(INTEL, false), (AMD, false)]), Some(true));
        assert_eq!(amd_verdict([(AMD, false)]), Some(true));
        // Another maker's hardware card and no AMD one: refused.
        assert_eq!(amd_verdict([(NVIDIA, false)]), Some(false));
        assert_eq!(amd_verdict([(INTEL, false)]), Some(false));
        assert_eq!(amd_verdict([(NVIDIA, false), (INTEL, false), (0x1414, true)]), Some(false));
        assert!(allowed(AMD) && !allowed(NVIDIA) && !allowed(INTEL) && !allowed(0));
        assert!(AMD_ONLY_TEXT.starts_with("VICTORY BOGDY ES SOLO AMD"));
        assert!(AMD_ONLY_TEXT.contains("VICTORY BOGDY IS AMD ONLY"));
    }

    /// An AMD PC whose Radeon has no working driver (Code 43, a remote session
    /// without the card, the Basic Render Driver only, Mesa's software device
    /// under Proton): no hardware card listed is no refusal (exit 22, not 25).
    #[test]
    fn should_not_refuse_a_pc_that_lists_no_hardware_card() {
        assert_eq!(amd_verdict(std::iter::empty()), None);
        // The Basic Render Driver, flagged or not.
        assert_eq!(amd_verdict([(0x1414, true)]), None);
        assert_eq!(amd_verdict([(0x1414, false)]), None);
        // A software AMD entry is no AMD card either.
        assert_eq!(amd_verdict([(AMD, true)]), None);
        // Mesa's software Vulkan device (lavapipe) and an id of nobody.
        assert_eq!(amd_verdict([(0x10005, false)]), None);
        assert_eq!(amd_verdict([(0, false), (0x1414, true)]), None);
        // Beside a real card of another maker the refusal stays.
        assert_eq!(amd_verdict([(0x1414, true), (NVIDIA, false)]), Some(false));
    }

    #[test]
    fn should_tell_software_renderers_by_id_or_name() {
        assert!(software_card(0x1414, "Microsoft Basic Render Driver"));
        assert!(software_card(0x10005, "llvmpipe (LLVM 15.0.7, 256 bits)"));
        assert!(software_card(AMD, "lavapipe"));
        assert!(software_card(NVIDIA, "SwiftShader Device (Subzero)"));
        assert!(software_card(0, ""));
        assert!(!software_card(AMD, "AMD Radeon RX 9060 XT"));
        assert!(!software_card(AMD, "AMD Radeon RX 7900 XTX (RADV NAVI31)"));
        assert!(!software_card(INTEL, "Intel(R) Arc(TM) B580 Graphics"));
    }

    #[test]
    fn should_tell_an_amd_display_device_by_its_pci_ids() {
        // An RX 9060 XT on the Basic Display driver (no AMD driver yet).
        assert!(amd_display_ids(
            "PCI\\VEN_1002&DEV_7590&SUBSYS_24311849&REV_C0 PCI\\VEN_1002&DEV_7590&CC_030000 PCI\\VEN_1002&CC_0300 PCI\\CC_0300"
        ));
        assert!(amd_display_ids("pci\\ven_1002&dev_15bf&cc_038000"));
        // The card's HD audio, an AMD chipset part, another maker's card: no.
        assert!(!amd_display_ids("PCI\\VEN_1002&DEV_AB40&CC_040300 PCI\\VEN_1002&CC_0403"));
        assert!(!amd_display_ids("PCI\\VEN_1022&DEV_1483&CC_060400"));
        assert!(!amd_display_ids("PCI\\VEN_10DE&DEV_2786&SUBSYS_40D41002&CC_030000"));
        assert!(!amd_display_ids(""));
        assert!(AMD_NO_DRIVER_TEXT.starts_with("TARJETA AMD SIN CONTROLADOR"));
        assert!(!AMD_NO_DRIVER_TEXT.starts_with(AMD_ONLY_TEXT));
    }

    /// This machine's device tree (`cargo test -p bogdy-gpu -- --ignored amd_display`).
    #[test]
    #[ignore = "reads this machine's device tree"]
    fn should_find_this_machines_amd_display_device() {
        for ids in pci_display_ids().iter().filter(|ids| ids.contains("CC_03")) {
            println!("{ids}");
        }
        println!("amd display device present: {}", amd_display_device_present());
    }

    #[test]
    fn should_not_ask_the_kernel_for_a_zero_luid() {
        assert_eq!(kernel_vendor(LUID::default()), None);
    }
}
