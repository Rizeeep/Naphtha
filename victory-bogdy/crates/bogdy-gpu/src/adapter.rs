//! The graphics card the host device is made on.
//!
//! `D3D12CreateDevice` without an adapter takes DXGI's first one. On a
//! machine with an integrated and a dedicated GPU that is often the
//! integrated one (the one the screen is wired to), so the title ran on it
//! while the dedicated card stayed idle (#617, #426).
//!
//! The card is now picked here, once, and the device and Streamline use it:
//! - `BOGDY_ADAPTER=<index|name>` picks one card: its number in the list the
//!   log prints at start (`host adapters:`), or a part of its name
//!   (`BOGDY_ADAPTER=RTX`, any case).
//! - A per-app choice in Windows (Settings > Display > Graphics) for
//!   `upstream.exe` is followed: DXGI's first card is then the one Windows
//!   chose, as before.
//! - With one hardware card, nothing changes: DXGI's first card.
//! - With several, the first of DXGI's high-performance order, when DXGI's
//!   first card is integrated (DXCore's `IsIntegrated`; without it, less
//!   than half the dedicated memory); two dedicated cards keep DXGI's first.
//! - A picked card that cannot make the device the layer needs is left for
//!   DXGI's first card, as before ([`make_with_fallback`]); Streamline,
//!   checked on the picked card, then stays out.
//!
//! Under Wine, nothing changes: the translation layer below picks the card.

use std::sync::OnceLock;

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

/// A card as DXGI lists it (`EnumAdapters1` order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) name: String,
    pub(crate) vendor: u32,
    /// The PCI device id (VIctory Bogdy V2.0: NVIDIA's generation).
    pub(crate) device: u32,
    /// Dedicated video memory in bytes.
    pub(crate) dedicated: u64,
    /// The software rasterizer (or a remote adapter): never picked.
    pub(crate) software: bool,
    /// DXCore's `IsIntegrated` for the card; `None` where DXCore does not
    /// say (older Windows).
    pub(crate) integrated: Option<bool>,
}

/// Where the device is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    /// DXGI's first card, as `D3D12CreateDevice` without an adapter takes it.
    Default,
    /// The card at this place of the listed ones.
    Listed(usize),
}

/// Why a card was picked, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// `BOGDY_ADAPTER` named it.
    Asked,
    /// Windows has a per-app graphics preference for this program.
    WindowsPreference,
    /// Not more than one hardware card.
    OnlyOne,
    /// The first hardware card of DXGI's high-performance order.
    HighPerformance,
    /// DXGI gave no high-performance order (no `IDXGIFactory6`).
    NoOrder,
    /// DXGI's first card is not integrated (DXCore; without it: at least half
    /// the dedicated memory of the high-performance one): two dedicated cards.
    FirstLooksDedicated,
    /// VIctory Bogdy V2.0: `BOGDY_GPU_VENDOR` named its maker.
    VendorAsked,
    /// V2.8: the pick was another maker's card; the AMD card is taken (AMD only).
    AmdOnly,
}

/// V2.8: the AMD-only rule on a pick ([`decide`]'s), the same as `crate::host`
/// `create` applies to the device: a pick that is not an AMD hardware card
/// (a hybrid PC's GeForce or Intel card, whether by the high-performance
/// order, DXGI's first card, Windows' preference or `BOGDY_ADAPTER`) becomes
/// the AMD card the PC has ([`vendor_card`]). So the card said before the
/// device is made (`crate::vendor::card`) is the one it is made on. Without
/// any AMD hardware card the pick stays (the start is refused elsewhere).
pub(crate) fn amd_only(listed: &[Listed], high_performance_first: &[usize], pick: (Pick, Why)) -> (Pick, Why) {
    let at = match pick.0 {
        Pick::Default => 0,
        Pick::Listed(at) => at,
    };
    if listed.get(at).is_some_and(|card| !card.software && crate::vendor::allowed(card.vendor)) {
        return pick;
    }
    match vendor_card(listed, high_performance_first, crate::vendor::AMD) {
        Some(amd) => (Pick::Listed(amd), Why::AmdOnly),
        None => pick,
    }
}

/// VIctory Bogdy V2.0: the card of `vendor` the picker takes for
/// `BOGDY_GPU_VENDOR`: the first hardware card of that vendor in DXGI's
/// high-performance order (a dedicated card before an integrated one), else
/// in DXGI's own order. `None`: no such card (the pick as without it).
pub(crate) fn vendor_card(listed: &[Listed], high_performance_first: &[usize], vendor: u32) -> Option<usize> {
    let of_vendor = |at: &usize| listed.get(*at).is_some_and(|card| !card.software && card.vendor == vendor);
    high_performance_first
        .iter()
        .copied()
        .find(|at| of_vendor(at))
        .or_else(|| (0..listed.len()).find(|at| of_vendor(at)))
}

/// The card picked: `BOGDY_ADAPTER`'s (`asked`, already looked up), else
/// `BOGDY_GPU_VENDOR`'s (`vendor`), else [`automatic`]'s.
pub(crate) fn decide(
    listed: &[Listed],
    high_performance_first: &[usize],
    asked: Option<usize>,
    vendor: Option<u32>,
    windows_preference: impl FnOnce() -> bool,
) -> (Pick, Why) {
    if let Some(at) = asked {
        return (Pick::Listed(at), Why::Asked);
    }
    if let Some(at) = vendor.and_then(|v| vendor_card(listed, high_performance_first, v)) {
        return (if at == 0 { Pick::Default } else { Pick::Listed(at) }, Why::VendorAsked);
    }
    automatic(listed, high_performance_first, windows_preference())
}

/// The card `asked` names (`BOGDY_ADAPTER`): its place in `listed`, or the
/// first hardware card whose name holds it (any case). `None` when it names
/// none, or a software adapter.
pub(crate) fn asked_card(listed: &[Listed], asked: &str) -> Option<usize> {
    let asked = asked.trim();
    if asked.is_empty() {
        return None;
    }
    if let Ok(at) = asked.parse::<usize>() {
        return listed.get(at).filter(|card| !card.software).map(|_| at);
    }
    let asked = asked.to_lowercase();
    listed
        .iter()
        .position(|card| !card.software && card.name.to_lowercase().contains(&asked))
}

/// The card picked without `BOGDY_ADAPTER`. `high_performance_first` is
/// DXGI's high-performance order as places in `listed` (empty without one).
pub(crate) fn automatic(
    listed: &[Listed],
    high_performance_first: &[usize],
    windows_preference: bool,
) -> (Pick, Why) {
    if windows_preference {
        return (Pick::Default, Why::WindowsPreference);
    }
    if listed.iter().filter(|card| !card.software).count() <= 1 {
        return (Pick::Default, Why::OnlyOne);
    }
    let first = high_performance_first
        .iter()
        .copied()
        .find(|&at| listed.get(at).is_some_and(|card| !card.software));
    match first {
        // DXGI's first card is what no adapter gives too.
        Some(0) => (Pick::Default, Why::HighPerformance),
        // Only away from a card that looks integrated: with two dedicated
        // cards, the first may be the one the screens are on, and Windows
        // does not document its high-performance order between them.
        Some(at) if !looks_integrated_beside(&listed[0], &listed[at]) => {
            (Pick::Default, Why::FirstLooksDedicated)
        }
        Some(at) => (Pick::Listed(at), Why::HighPerformance),
        None => (Pick::Default, Why::NoOrder),
    }
}

/// Whether `first` is integrated (or a software adapter), beside `faster`:
/// as DXCore says (`IsIntegrated`), else when it has less than half the
/// dedicated memory of `faster` (an integrated GPU has none of its own, or a
/// carve-out of main memory; a large carve-out is only told by DXCore).
fn looks_integrated_beside(first: &Listed, faster: &Listed) -> bool {
    first.software
        || first
            .integrated
            .unwrap_or_else(|| first.dedicated.saturating_mul(2) < faster.dedicated)
}

/// A picked card, as [`make_with_fallback`] takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked<A> {
    pub(crate) card: A,
    /// It is DXGI's first card (what no adapter gives too).
    pub(crate) first: bool,
    /// `BOGDY_ADAPTER` named it.
    pub(crate) asked: bool,
}

/// Makes the device with `make` on the picked card (`Some`), and when that
/// fails, on DXGI's first card (`None`), as before the pick: a picked card
/// that cannot run the layer (an older dedicated card without enhanced
/// barriers, a card its driver stopped) must not keep upstream from starting
/// where it started before. A picked card that is DXGI's first is not tried
/// twice. True with the result: it fell back.
pub(crate) fn make_with_fallback<A, T, E: std::fmt::Display>(
    picked: Option<Picked<A>>,
    mut make: impl FnMut(Option<&A>) -> Result<T, E>,
) -> Result<(T, bool), E> {
    let Some(picked) = picked else {
        return make(None).map(|made| (made, false));
    };
    match make(Some(&picked.card)) {
        Ok(made) => Ok((made, false)),
        Err(error) if picked.first => Err(error),
        Err(error) => {
            if picked.asked {
                tracing::warn!(
                    %error,
                    "host adapter: the card BOGDY_ADAPTER names cannot run the layer; \
                     DXGI's first card is tried instead"
                );
            } else {
                tracing::warn!(
                    %error,
                    "host adapter: the picked card cannot run the layer; DXGI's first card is \
                     tried instead (set BOGDY_ADAPTER to choose another)"
                );
            }
            make(None).map(|made| (made, true))
        }
    }
}

/// Whether a `UserGpuPreferences` value (`GpuPreference=2;...`) holds a
/// choice: any `GpuPreference` but 0 (0 lets Windows decide; 1 power saving,
/// 2 high performance, other numbers with Windows 11's specific GPU), or a
/// `SpecificAdapter`.
pub(crate) fn names_a_preference(value: &str) -> bool {
    value.split(';').any(|item| {
        item.split_once('=').is_some_and(|(key, choice)| {
            let (key, choice) = (key.trim(), choice.trim());
            (key.eq_ignore_ascii_case("GpuPreference") && !choice.is_empty() && choice != "0")
                || (key.eq_ignore_ascii_case("SpecificAdapter") && !choice.is_empty())
        })
    })
}

/// The picked card (its LUID); `None`: DXGI's first card (no adapter
/// given). Decided once, on first use.
pub(crate) fn chosen() -> Option<Picked<LUID>> {
    CHOSEN_DONE.get_or_init(choose).clone()
}

/// [`chosen`]'s pick, once made.
static CHOSEN_DONE: OnceLock<Option<Picked<LUID>>> = OnceLock::new();

/// The picked card, for `D3D12CreateDevice`; `None`: no adapter given.
pub(crate) fn chosen_adapter() -> Option<Picked<IDXGIAdapter1>> {
    let picked = chosen()?;
    // SAFETY: plain factory and adapter queries.
    let card = unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(picked.card))
            .inspect_err(|e| {
                tracing::warn!(error = %e, "host adapter: picked card gone; DXGI's first used");
            })
            .ok()?
    };
    Some(Picked {
        card,
        first: picked.first,
        asked: picked.asked,
    })
}

/// The card the device was made on, once it is (`made_on`).
static MADE_ON: OnceLock<LUID> = OnceLock::new();

/// Notes the card the device was made on (its `GetAdapterLuid`), and says
/// so when that is not the picked one (the fallback of
/// [`make_with_fallback`]).
pub(crate) fn made_on(luid: LUID, fell_back: bool) {
    let _ = MADE_ON.set(luid);
    if fell_back {
        // (Upstream turns Streamline off here; this tree has no Streamline backend.)
        tracing::warn!("host device: made on DXGI's first card, not the picked one");
    }
}

/// The card the device is made on: the one it was made on, else the picked
/// one (`chosen`), else DXGI's first. Its name and LUID.
#[allow(dead_code, reason = "upstream hands it to Streamline, which this tree does not have")]
pub(crate) fn device_card() -> Option<(String, LUID)> {
    let made = MADE_ON.get().and_then(|&luid| {
        // SAFETY: plain factory and adapter queries.
        unsafe {
            CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(luid))
                .ok()
        }
    });
    // SAFETY: plain factory and adapter queries.
    let adapter = match made.or_else(|| chosen_adapter().map(|picked| picked.card)) {
        Some(adapter) => adapter,
        None => unsafe {
            CreateDXGIFactory1::<IDXGIFactory1>()
                .ok()?
                .EnumAdapters1(0)
                .ok()?
        },
    };
    // SAFETY: a descriptor of value fields.
    let desc = unsafe { adapter.GetDesc1() }.ok()?;
    Some((name_of(&desc), desc.AdapterLuid))
}

pub(crate) fn name_of(desc: &DXGI_ADAPTER_DESC1) -> String {
    let len = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    String::from_utf16_lossy(&desc.Description[..len])
}

fn listed_of(desc: &DXGI_ADAPTER_DESC1, integrated: Option<bool>) -> Listed {
    let flags = (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32;
    Listed {
        name: name_of(desc),
        // VIctory Bogdy V2.0: the real vendor (`crate::vendor`), DXGI's on
        // every card nothing spoofs.
        vendor: crate::vendor::of_desc(desc),
        device: desc.DeviceId,
        dedicated: desc.DedicatedVideoMemory as u64,
        // The Basic Render Driver, also when not flagged.
        software: desc.Flags & flags != 0 || (desc.VendorId == 0x1414 && desc.DeviceId == 0x8c),
        integrated,
    }
}

/// DXCore's `IsIntegrated` of each card (by LUID); `None` where DXCore does
/// not say. `dxcore.dll` is loaded here, not linked: it is missing before
/// Windows 10 1803.
fn integrated_of(luids: &[LUID]) -> Vec<Option<bool>> {
    use windows::Win32::Graphics::DXCore::{IDXCoreAdapter, IDXCoreAdapterFactory, IsIntegrated};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{GUID, HRESULT, s, w};
    type Create = unsafe extern "system" fn(*const GUID, *mut *mut std::ffi::c_void) -> HRESULT;
    // SAFETY: the export has `DXCoreCreateAdapterFactory`'s signature; the
    // factory it gives is owned by the interface made from it.
    let factory = unsafe {
        LoadLibraryW(w!("dxcore.dll")).ok().and_then(|module| {
            let create: Create =
                std::mem::transmute(GetProcAddress(module, s!("DXCoreCreateAdapterFactory"))?);
            let mut raw = std::ptr::null_mut();
            create(&IDXCoreAdapterFactory::IID, &mut raw).ok().ok()?;
            (!raw.is_null()).then(|| IDXCoreAdapterFactory::from_raw(raw))
        })
    };
    luids
        .iter()
        .map(|luid| {
            let factory = factory.as_ref()?;
            // SAFETY: a LUID that lives through the call, and a property
            // buffer of the size DXCore gives (at most 8 bytes).
            unsafe {
                let adapter: IDXCoreAdapter = factory.GetAdapterByLuid(luid).ok()?;
                if !adapter.IsPropertySupported(IsIntegrated) {
                    return None;
                }
                let size = adapter.GetPropertySize(IsIntegrated).ok()?;
                let mut value = [0u8; 8];
                if size == 0 || size > value.len() {
                    return None;
                }
                adapter
                    .GetProperty(IsIntegrated, size, value.as_mut_ptr().cast())
                    .ok()?;
                Some(value[..size].iter().any(|&b| b != 0))
            }
        })
        .collect()
}

fn same(a: LUID, b: LUID) -> bool {
    a.LowPart == b.LowPart && a.HighPart == b.HighPart
}

/// DXGI's cards, their LUIDs and DXGI's high-performance order (places in
/// the list).
fn enumerate() -> Option<(Vec<Listed>, Vec<LUID>, Vec<usize>)> {
    // SAFETY: plain factory and adapter queries.
    Some(unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut descs = Vec::new();
        while let Ok(adapter) = factory.EnumAdapters1(descs.len() as u32) {
            let Ok(desc) = adapter.GetDesc1() else { break };
            descs.push(desc);
        }
        let luids: Vec<LUID> = descs.iter().map(|desc| desc.AdapterLuid).collect();
        let integrated = integrated_of(&luids);
        let listed: Vec<Listed> = descs
            .iter()
            .zip(integrated)
            .map(|(desc, i)| listed_of(desc, i))
            .collect();
        let mut order = Vec::new();
        if let Ok(factory) = factory.cast::<IDXGIFactory6>() {
            let mut at = 0;
            while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                at,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            ) {
                at += 1;
                let Ok(desc) = adapter.GetDesc1() else { break };
                if let Some(place) = luids.iter().position(|&l| same(l, desc.AdapterLuid)) {
                    order.push(place);
                }
            }
        }
        (listed, luids, order)
    })
}

/// V2.8: whether DXGI lists an AMD hardware card ([`crate::vendor::amd_verdict`]):
/// `Some(false)` only when it lists a hardware card of another maker and no
/// AMD one; `None` when the cards cannot be listed or none is a hardware card
/// (the device's own checks decide then).
pub(crate) fn amd_card_listed() -> Option<bool> {
    let (listed, _, _) = enumerate()?;
    crate::vendor::amd_verdict(
        listed
            .iter()
            .map(|card| (card.vendor, card.software || crate::vendor::software_card(card.vendor, &card.name))),
    )
}

/// VIctory Bogdy V2.0: the card [`choose`] picks (its real vendor), asked
/// without its log lines (for the F10 menu, before the device is made).
pub(crate) fn quiet_card() -> Option<crate::vendor::Card> {
    let known = MADE_ON.get().copied().or_else(|| CHOSEN_DONE.get().and_then(|c| c.as_ref().map(|p| p.card)));
    if let Some(luid) = known {
        // SAFETY: plain factory and adapter queries.
        return unsafe {
            CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(luid))
                .and_then(|adapter| adapter.GetDesc1())
                .ok()
                .map(|desc| crate::vendor::Card::of_desc(&desc))
        };
    }
    let (listed, _, order) = enumerate()?;
    if crate::host::on_wine() {
        // The layer below picks: DXGI's first card (V2.8: an AMD one, as
        // `crate::host` `select_device` takes it).
        let (pick, _) = amd_only(&listed, &order, (Pick::Default, Why::NoOrder));
        let at = match pick {
            Pick::Default => 0,
            Pick::Listed(at) => at,
        };
        return listed.get(at).map(card_of);
    }
    let asked = std::env::var("BOGDY_ADAPTER").ok().and_then(|a| asked_card(&listed, &a));
    let vendor = crate::vendor::preferred(std::env::var("BOGDY_GPU_VENDOR").ok().as_deref());
    let (pick, _) = amd_only(&listed, &order, decide(&listed, &order, asked, vendor, || windows_preference(false)));
    let at = match pick {
        Pick::Default => 0,
        Pick::Listed(at) => at,
    };
    listed.get(at).map(card_of)
}

fn card_of(listed: &Listed) -> crate::vendor::Card {
    crate::vendor::Card { vendor: listed.vendor, device: listed.device, name: listed.name.clone(), memory: listed.dedicated }
}

fn choose() -> Option<Picked<LUID>> {
    if crate::host::on_wine() {
        return None;
    }
    let (listed, luids, order) = enumerate()?;
    for (at, card) in listed.iter().enumerate() {
        tracing::info!(
            at,
            name = %card.name,
            vendor = format_args!("{:#06x}", card.vendor),
            dedicated_mb = card.dedicated >> 20,
            software = card.software,
            integrated = ?card.integrated,
            "host adapters: listed"
        );
    }
    let asked = std::env::var("BOGDY_ADAPTER")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut asked_at = None;
    if let Some(asked) = &asked {
        match asked_card(&listed, asked) {
            Some(at) => asked_at = Some(at),
            None => tracing::warn!(
                asked = %asked,
                "host adapter: BOGDY_ADAPTER names no hardware card listed; picked as without it"
            ),
        }
    }
    // VIctory Bogdy V2.0: `BOGDY_GPU_VENDOR` (unset: nothing changes).
    let vendor_text = std::env::var("BOGDY_GPU_VENDOR").ok().filter(|v| !v.trim().is_empty());
    let vendor = crate::vendor::preferred(vendor_text.as_deref());
    if asked_at.is_none()
        && let Some(text) = &vendor_text
    {
        match vendor {
            Some(v) if vendor_card(&listed, &order, v).is_none() => tracing::warn!(
                asked = %text,
                "host adapter: BOGDY_GPU_VENDOR names no hardware card listed; picked as without it"
            ),
            Some(_) => {}
            None => tracing::warn!(
                asked = %text,
                "host adapter: BOGDY_GPU_VENDOR is not AMD, NVIDIA or INTEL; picked as without it"
            ),
        }
    }
    let (pick, why) = amd_only(&listed, &order, decide(&listed, &order, asked_at, vendor, || windows_preference(true)));
    let at = match pick {
        Pick::Default => 0,
        Pick::Listed(at) => at,
    };
    if let Some(card) = listed.get(at) {
        tracing::info!(
            at,
            name = %card.name,
            vendor = format_args!("{:#06x}", card.vendor),
            dedicated_mb = card.dedicated >> 20,
            why = ?why,
            "host adapter: the device is made on this card (set BOGDY_ADAPTER to override)"
        );
    }
    match pick {
        Pick::Default => None,
        Pick::Listed(at) => luids.get(at).map(|&card| Picked {
            card,
            first: at == 0,
            asked: matches!(why, Why::Asked | Why::VendorAsked),
        }),
    }
}

/// Whether Windows has a per-app graphics preference for this program
/// (`HKCU\Software\Microsoft\DirectX\UserGpuPreferences`, by its path).
fn windows_preference(log: bool) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(std::iter::once(0)).collect()
    };
    let key = wide(std::ffi::OsStr::new(
        r"Software\Microsoft\DirectX\UserGpuPreferences",
    ));
    let value = wide(exe.as_os_str());
    let mut buffer = vec![0u16; 512];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: terminated strings and a buffer of `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return false;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]);
    let named = names_a_preference(&text);
    if named && log {
        tracing::info!(preference = %text, "host adapter: Windows' preference followed");
    }
    named
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, vendor: u32, dedicated_mb: u64) -> Listed {
        Listed {
            name: name.to_owned(),
            vendor,
            device: 0,
            dedicated: dedicated_mb << 20,
            software: false,
            integrated: None,
        }
    }

    fn picked(card: &'static str, first: bool) -> Picked<&'static str> {
        Picked {
            card,
            first,
            asked: true,
        }
    }

    fn basic_render() -> Listed {
        Listed {
            software: true,
            ..card("Microsoft Basic Render Driver", 0x1414, 0)
        }
    }

    /// #617 / #426: the integrated card is DXGI's first, the dedicated one
    /// first in the high-performance order.
    fn hybrid() -> Vec<Listed> {
        vec![
            card("AMD Radeon(TM) 780M", 0x1002, 512),
            card("NVIDIA GeForce RTX 4070 Ti", 0x10de, 12282),
            basic_render(),
        ]
    }

    #[test]
    fn hybrid_machine_gets_the_high_performance_card() {
        assert_eq!(
            automatic(&hybrid(), &[1, 0, 2], false),
            (Pick::Listed(1), Why::HighPerformance)
        );
    }

    #[test]
    fn windows_per_app_preference_is_followed() {
        assert_eq!(
            automatic(&hybrid(), &[1, 0, 2], true),
            (Pick::Default, Why::WindowsPreference)
        );
    }

    #[test]
    fn one_hardware_card_keeps_the_default() {
        let one = vec![
            card("NVIDIA GeForce RTX 3060", 0x10de, 12288),
            basic_render(),
        ];
        assert_eq!(
            automatic(&one, &[0, 1], false),
            (Pick::Default, Why::OnlyOne)
        );
        assert_eq!(automatic(&[], &[], false), (Pick::Default, Why::OnlyOne));
    }

    #[test]
    fn first_card_already_high_performance_keeps_the_default() {
        let listed = vec![
            card("RTX 4090", 0x10de, 24564),
            card("Intel UHD 770", 0x8086, 128),
        ];
        assert_eq!(
            automatic(&listed, &[0, 1], false),
            (Pick::Default, Why::HighPerformance)
        );
    }

    #[test]
    fn software_adapter_is_never_picked() {
        // An order that puts the software rasterizer first (it never does).
        assert_eq!(
            automatic(&hybrid(), &[2, 1, 0], false),
            (Pick::Listed(1), Why::HighPerformance)
        );
        assert_eq!(asked_card(&hybrid(), "2"), None);
        assert_eq!(asked_card(&hybrid(), "basic render"), None);
    }

    #[test]
    fn no_high_performance_order_keeps_the_default() {
        assert_eq!(
            automatic(&hybrid(), &[], false),
            (Pick::Default, Why::NoOrder)
        );
    }

    #[test]
    fn bogdy_adapter_by_index_or_name() {
        let listed = hybrid();
        assert_eq!(asked_card(&listed, "0"), Some(0));
        assert_eq!(asked_card(&listed, " 1 "), Some(1));
        assert_eq!(asked_card(&listed, "rtx"), Some(1));
        assert_eq!(asked_card(&listed, "Radeon"), Some(0));
        assert_eq!(asked_card(&listed, "7"), None);
        assert_eq!(asked_card(&listed, "Arc"), None);
        assert_eq!(asked_card(&listed, "  "), None);
    }

    #[test]
    fn user_gpu_preferences_values() {
        assert!(names_a_preference("GpuPreference=2;"));
        assert!(names_a_preference(
            "SwapEffectUpgradeEnable=1;GpuPreference=1;"
        ));
        assert!(!names_a_preference("GpuPreference=0;"));
        assert!(!names_a_preference("SwapEffectUpgradeEnable=1;"));
        assert!(!names_a_preference(""));
    }
    /// Two dedicated cards: DXGI's first one drives the screens and is kept,
    /// even when the high-performance order puts the other first.
    #[test]
    fn two_dedicated_cards_keep_the_default() {
        let listed = vec![
            card("RTX 3070", 0x10de, 8192),
            card("RTX 3080 Ti", 0x10de, 12288),
        ];
        assert_eq!(
            automatic(&listed, &[1, 0], false),
            (Pick::Default, Why::FirstLooksDedicated)
        );
        // A 2 GiB carve-out of an integrated GPU beside an 8 GiB card: switched.
        let carve_out = vec![
            card("AMD Radeon(TM) Graphics", 0x1002, 2048),
            card("RX 7700S", 0x1002, 8176),
        ];
        assert_eq!(
            automatic(&carve_out, &[1, 0], false),
            (Pick::Listed(1), Why::HighPerformance)
        );
    }

    #[test]
    fn windows_specific_gpu_and_any_nonzero_preference_count() {
        assert!(names_a_preference(
            "SpecificAdapter=4318&9860&0;GpuPreference=2147483648;"
        ));
        assert!(names_a_preference("SpecificAdapter=4318&9860&0;"));
        assert!(names_a_preference("GpuPreference=3;"));
        assert!(!names_a_preference("SpecificAdapter=;GpuPreference=0;"));
    }

    /// The picked card refuses the device (an older dedicated card without
    /// what the layer needs): DXGI's first card, as before the pick.
    #[test]
    fn picked_card_that_fails_falls_back_to_the_default() {
        let mut tried = Vec::new();
        let made = make_with_fallback(Some(picked("dGPU", false)), |card: Option<&&str>| {
            tried.push(card.copied());
            match card {
                Some(_) => Err("no enhanced barriers"),
                None => Ok("device on DXGI's first card"),
            }
        });
        assert_eq!(made, Ok(("device on DXGI's first card", true)));
        assert_eq!(tried, [Some("dGPU"), None]);
    }

    #[test]
    fn fallback_only_after_a_failure_on_a_picked_card() {
        let mut tried = Vec::new();
        let made = make_with_fallback(Some(picked("dGPU", false)), |card: Option<&&str>| {
            tried.push(card.copied());
            Ok::<_, &str>(card.copied())
        });
        assert_eq!(made, Ok((Some("dGPU"), false)));
        let mut tried_default = Vec::new();
        let failed = make_with_fallback(None::<Picked<&str>>, |card: Option<&&str>| {
            tried_default.push(card.copied());
            Err::<(), _>("no device")
        });
        assert_eq!(failed, Err("no device"));
        assert_eq!(tried, [Some("dGPU")]);
        assert_eq!(tried_default, [None]);
    }

    /// #426: a Radeon 780M with a 4 GiB frame buffer beside an RX 7700S
    /// (8176 MB). DXCore says which one is integrated; the memory alone
    /// does not (4096 MB is more than half of 8176 MB).
    #[test]
    fn integrated_card_with_a_large_carve_out_is_left() {
        let mut listed = vec![
            card("AMD Radeon(TM) 780M", 0x1002, 4096),
            card("AMD Radeon(TM) RX 7700S", 0x1002, 8176),
        ];
        listed[0].integrated = Some(true);
        listed[1].integrated = Some(false);
        assert_eq!(
            automatic(&listed, &[1, 0], false),
            (Pick::Listed(1), Why::HighPerformance)
        );
        // Two dedicated cards as DXCore tells them: kept, whatever the memory.
        let mut two = vec![
            card("GTX 1050", 0x10de, 2048),
            card("RTX 4090", 0x10de, 24564),
        ];
        two[0].integrated = Some(false);
        two[1].integrated = Some(false);
        assert_eq!(
            automatic(&two, &[1, 0], false),
            (Pick::Default, Why::FirstLooksDedicated)
        );
    }

    /// `BOGDY_ADAPTER=0` (DXGI's first card) that fails is not tried again
    /// as "DXGI's first card": the error is the answer.
    #[test]
    fn first_card_that_fails_is_not_tried_twice() {
        let mut tried = Vec::new();
        let made = make_with_fallback(Some(picked("iGPU", true)), |card: Option<&&str>| {
            tried.push(card.copied());
            Err::<(), _>("no enhanced barriers")
        });
        assert_eq!(made, Err("no enhanced barriers"));
        assert_eq!(tried, [Some("iGPU")]);
    }

    /// VIctory Bogdy V2.0: without `BOGDY_GPU_VENDOR` the pick is
    /// [`automatic`]'s, exactly.
    #[test]
    fn should_pick_as_before_when_no_vendor_is_asked() {
        for (order, pref) in [(&[1usize, 0, 2][..], false), (&[1, 0, 2][..], true), (&[][..], false)] {
            assert_eq!(decide(&hybrid(), order, None, None, || pref), automatic(&hybrid(), order, pref));
        }
    }

    #[test]
    fn should_pick_the_asked_vendors_card_on_a_hybrid_laptop() {
        assert_eq!(decide(&hybrid(), &[1, 0, 2], None, Some(0x1002), || true), (Pick::Default, Why::VendorAsked));
        assert_eq!(decide(&hybrid(), &[1, 0, 2], None, Some(0x10de), || true), (Pick::Listed(1), Why::VendorAsked));
        // No card of that vendor: as without it.
        assert_eq!(decide(&hybrid(), &[1, 0, 2], None, Some(0x8086), || false), (Pick::Listed(1), Why::HighPerformance));
        // BOGDY_ADAPTER wins.
        assert_eq!(decide(&hybrid(), &[1, 0, 2], Some(0), Some(0x10de), || false), (Pick::Listed(0), Why::Asked));
    }

    /// V2.8: the card said before the device is made is the AMD one the device
    /// is made on (a hybrid PC's GeForce or Intel pick becomes its AMD card).
    #[test]
    fn should_turn_another_makers_pick_into_the_amd_card() {
        let order = [1usize, 0, 2];
        // The high-performance card of another maker on a Ryzen laptop: the Radeon iGPU.
        let automatic_pick = decide(&hybrid(), &order, None, None, || false);
        assert_eq!(amd_only(&hybrid(), &order, automatic_pick), (Pick::Listed(0), Why::AmdOnly));
        // BOGDY_ADAPTER or BOGDY_GPU_VENDOR naming that card: the same.
        assert_eq!(amd_only(&hybrid(), &order, (Pick::Listed(1), Why::Asked)), (Pick::Listed(0), Why::AmdOnly));
        // DXGI's first card is another maker's (Windows' preference): the Radeon.
        let geforce_first = vec![card("RTX 3060", 0x10de, 12288), card("AMD Radeon RX 6600", 0x1002, 8176)];
        assert_eq!(amd_only(&geforce_first, &[0, 1], (Pick::Default, Why::WindowsPreference)), (Pick::Listed(1), Why::AmdOnly));
        // An AMD pick stays exactly as it was.
        for pick in [(Pick::Default, Why::VendorAsked), (Pick::Default, Why::OnlyOne)] {
            assert_eq!(amd_only(&hybrid(), &order, pick), pick);
        }
        let radeon = vec![card("Intel UHD 770", 0x8086, 128), card("AMD Radeon RX 9060 XT", 0x1002, 16304)];
        assert_eq!(amd_only(&radeon, &[1, 0], (Pick::Listed(1), Why::HighPerformance)), (Pick::Listed(1), Why::HighPerformance));
        // No AMD card at all: the pick stays (the start is refused elsewhere).
        let other_only = vec![card("RTX 4070", 0x10de, 12282), basic_render()];
        assert_eq!(amd_only(&other_only, &[0, 1], (Pick::Default, Why::OnlyOne)), (Pick::Default, Why::OnlyOne));
    }

    #[test]
    fn should_prefer_the_dedicated_card_of_the_asked_vendor() {
        let mut listed = vec![
            card("AMD Radeon(TM) 780M", 0x1002, 512),
            card("AMD Radeon(TM) RX 7700S", 0x1002, 8176),
        ];
        listed[0].integrated = Some(true);
        assert_eq!(vendor_card(&listed, &[1, 0], 0x1002), Some(1));
        assert_eq!(vendor_card(&listed, &[], 0x1002), Some(0));
        assert_eq!(vendor_card(&[basic_render()], &[0], 0x1414), None);
    }
}
