//! What kind of disk a folder is on, said once in the log at the start.
//! Late DirectStorage reads mean little without it: a mechanical disk
//! serves a few hundred scattered reads a second, a solid-state one tens of
//! thousands. Only the volume's letter goes in the log, never the folder.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    self as fs, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetVolumePathNameW, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_ID,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
};

/// What Windows says of the disk under a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// The volume, as `F:\`.
    pub volume: String,
    /// `Some(true)`: it pays to seek (a spinning disk); `None`: not said.
    pub seek_penalty: Option<bool>,
    /// The bus the disk is on (NVMe, SATA, USB, ...); `None`: not said.
    pub bus: Option<&'static str>,
}

fn bus_name(bus: fs::STORAGE_BUS_TYPE) -> &'static str {
    match bus {
        fs::BusTypeNvme => "NVMe",
        fs::BusTypeSata => "SATA",
        fs::BusTypeUsb => "USB",
        fs::BusTypeRAID => "RAID",
        fs::BusTypeSas => "SAS",
        fs::BusTypeAta => "ATA",
        fs::BusTypeScsi => "SCSI",
        fs::BusTypeSpaces => "Storage Spaces",
        _ => "other",
    }
}

fn words(seek_penalty: Option<bool>) -> &'static str {
    match seek_penalty {
        Some(false) => "solid state",
        Some(true) => "mechanical (seek penalty)",
        None => "unknown",
    }
}

/// An output buffer the driver writes into, aligned for its structures.
#[repr(C, align(8))]
struct Out([u8; 512]);

/// Asks the volume `handle` for the storage property `id`; the bytes it
/// gave, or `None`.
fn property(handle: windows_sys::Win32::Foundation::HANDLE, id: STORAGE_PROPERTY_ID, out: &mut Out) -> Option<usize> {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut got = 0u32;
    // SAFETY: an open volume handle, the query and an output buffer with their sizes.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            out.0.as_mut_ptr().cast(),
            out.0.len() as u32,
            &mut got,
            null_mut(),
        )
    };
    (ok != 0).then_some(got as usize)
}

/// The disk under `path`; `None` where it is not on a lettered local volume
/// (a mounted folder, a network share).
pub fn of(path: &Path) -> Option<Kind> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = [0u16; 261];
    // SAFETY: a NUL-ended path, and a buffer with its length.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0)?;
    let volume = String::from_utf16_lossy(&buf[..n]);
    let letter = volume.strip_suffix('\\').filter(|v| v.len() == 2 && v.ends_with(':'))?.to_owned();
    let device: Vec<u16> = format!(r"\\.\{letter}").encode_utf16().chain([0]).collect();
    // SAFETY: a NUL-ended device name; no access asked, only the queries below.
    let handle = unsafe {
        CreateFileW(device.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
    };
    if handle == INVALID_HANDLE_VALUE {
        return Some(Kind { volume, seek_penalty: None, bus: None });
    }
    let mut out = Out([0; 512]);
    // DEVICE_SEEK_PENALTY_DESCRIPTOR: Version, Size, then a BOOLEAN at byte 8.
    let seek_penalty =
        property(handle, StorageDeviceSeekPenaltyProperty, &mut out).filter(|&got| got >= 9).map(|_| out.0[8] != 0);
    let mut out = Out([0; 512]);
    let bus = property(handle, StorageDeviceProperty, &mut out)
        .filter(|&got| got >= size_of::<STORAGE_DEVICE_DESCRIPTOR>() - 1)
        .map(|_| {
            // SAFETY: the driver wrote the descriptor's fixed part at the start of the aligned buffer.
            let descriptor = unsafe { out.0.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned() };
            bus_name(descriptor.BusType)
        });
    // SAFETY: the handle opened above.
    unsafe { CloseHandle(handle) };
    Some(Kind { volume, seek_penalty, bus })
}

/// Says in the log what disk `path` (the `label` folder: game, caches) is on.
pub fn log(label: &str, path: &Path) {
    match of(path) {
        Some(kind) => tracing::info!(
            folder = label,
            volume = %kind.volume,
            kind = words(kind.seek_penalty),
            bus = kind.bus.unwrap_or("unknown"),
            "disk: the {label} folder's disk"
        ),
        None => tracing::info!(folder = label, "disk: the {label} folder's disk is not a lettered local volume"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_windows_said_and_unknown_otherwise() {
        assert_eq!(words(Some(false)), "solid state");
        assert_eq!(words(Some(true)), "mechanical (seek penalty)");
        assert_eq!(words(None), "unknown");
        assert_eq!((bus_name(fs::BusTypeNvme), bus_name(fs::BusTypeSata), bus_name(999)), ("NVMe", "SATA", "other"));
    }

    /// By hand: `cargo test -p bogdy-hle --lib diskkind -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn say_this_pcs_disks() {
        for letter in 'C'..='H' {
            println!("{letter}: {:?}", of(Path::new(&format!("{letter}:\\"))));
        }
    }

    #[test]
    fn the_system_folder_is_on_a_lettered_volume() {
        let windows = std::env::var_os("SystemRoot").expect("SystemRoot");
        let kind = of(Path::new(&windows)).expect("a lettered volume");
        assert!(kind.volume.len() == 3 && kind.volume.ends_with(":\\"), "{kind:?}");
    }
}
