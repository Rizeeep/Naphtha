//! The versions of NVIDIA's own libraries this run has loaded, for the menu:
//! read from the files Windows loaded, so that a library put in place of
//! another says which one it really is. Nothing is loaded by asking.

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};

/// The libraries asked about: what the menu calls each, and its file.
const LIBRARIES: [(&str, &str); 5] = [
    ("DLSS", "nvngx_dlss.dll"),
    ("Ray Reconstruction", "nvngx_dlssd.dll"),
    ("Frame Generation", "nvngx_dlssg.dll"),
    ("Streamline", "sl.interposer.dll"),
    ("Frame Warp", "nvngx_latewarp.dll"),
];

/// Each of them that is loaded, with its version (`310.4.0.0`).
pub fn loaded() -> Vec<(&'static str, String)> {
    LIBRARIES.iter().filter_map(|&(name, file)| Some((name, version_of_loaded(file)?))).collect()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn version_of_loaded(file: &str) -> Option<String> {
    let name = wide(file);
    // SAFETY: a NUL-terminated name; the handle is not freed (no count is taken).
    let module: HMODULE = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    // SAFETY: our buffer and its length; the module is loaded.
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    (len > 0 && len < path.len()).then(|| file_version(&path))?
}

/// The file version of the NUL-terminated `path`.
fn file_version(path: &[u16]) -> Option<String> {
    let mut unused = 0;
    // SAFETY: a NUL-terminated path.
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut unused) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let (mut fixed, mut len) = (std::ptr::null_mut(), 0u32);
    let root = wide("\\");
    // SAFETY: the buffer is of the size asked for; `fixed` points into it.
    let info = unsafe {
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0
            || VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut fixed, &mut len) == 0
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        fixed.cast::<VS_FIXEDFILEINFO>().read_unaligned()
    };
    let (high, low) = (info.dwFileVersionMS, info.dwFileVersionLS);
    Some(format!("{}.{}.{}.{}", high >> 16, high & 0xFFFF, low >> 16, low & 0xFFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_the_version_of_a_loaded_library_and_nothing_of_one_that_is_not() {
        let found = version_of_loaded("kernel32.dll").expect("kernel32 is always loaded");
        assert_eq!(found.split('.').count(), 4, "{found}");
        // Windows tells a program without a manifest an older number for its own libraries.
        assert!(found.split('.').next().and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 6), "{found}");
        assert_eq!(version_of_loaded("not-a-library-of-ours.dll"), None);
    }
}
