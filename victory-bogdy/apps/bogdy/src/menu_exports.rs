//! The engine handshake with Bogdy Menu (`logs/bogdy-menu-plan.md`): optional
//! exports of the program, which the menu finds with
//! `GetProcAddress(GetModuleHandleW(nullptr), ...)`. `build.rs` exports
//! them (`/EXPORT:`); without them the menu works as a plain menu.
//!
//! V3.0 (`docs/settings-v3.md`): the settings exports, so Bogdy Menu's Engine
//! page is a thin client of the same settings F10 and the launcher use.

use std::ffi::{CStr, c_char};

/// Nonzero while the layer's own F10 menu is open; Bogdy Menu (F2) then
/// refuses to open. Lock-free: the menu may ask from any thread.
#[unsafe(no_mangle)]
pub extern "C" fn bogdy_engine_menu_open() -> u32 {
    guarded("bogdy_engine_menu_open", 0, || u32::from(bogdy_hle::engine_menu_open()))
}

/// The input Bogdy Menu takes, as XInput button bits (d-pad 0x000F, A
/// 0x1000, B 0x2000, RB 0x0200) plus 0x8000_0000 for the keyboard's
/// navigation keys; 0 releases it (`bogdy_hle::menu_hold`).
#[unsafe(no_mangle)]
pub extern "C" fn bogdy_menu_hold(mask: u32) {
    guarded("bogdy_menu_hold", (), || bogdy_hle::menu_hold::set(mask));
}

/// V3.0 (audit A, minor): runs an export's body with a panic caught, so a
/// fault in the settings code costs the caller `fallback`, said once in the
/// log, never the game (a panic out of an `extern "C"` function aborts).
fn guarded<R>(name: &str, fallback: R, body: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(r) => r,
        Err(_) => {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::error!("settings: Bogdy Menu's {name} failed inside the engine (a panic, caught); it gets a refusal (said once)");
            }
            fallback
        }
    }
}

/// The longest start of `text` of at most `n` bytes that ends on a whole
/// UTF-8 character.
fn whole_chars(text: &str, n: usize) -> usize {
    let mut n = n.min(text.len());
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    n
}

/// `text` into the caller's buffer of `cap` bytes, NUL-terminated and cut to fit
/// on a whole UTF-8 character (audit A, minor); the bytes it needs, its NUL included.
///
/// # Safety
/// `buf` is null or writable for `cap` bytes.
unsafe fn give(text: &str, buf: *mut c_char, cap: u32) -> u32 {
    let need = text.len() + 1;
    if !buf.is_null() && cap > 0 {
        let n = whole_chars(text, cap as usize - 1);
        // SAFETY: the caller's buffer holds `cap` bytes; n + 1 <= cap.
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), buf.cast::<u8>(), n);
            *buf.add(n) = 0;
        }
    }
    u32::try_from(need).unwrap_or(u32::MAX)
}

/// # Safety
/// `text` is null or a NUL-terminated string.
unsafe fn arg<'a>(text: *const c_char) -> Option<&'a str> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller's NUL-terminated string.
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}

/// The settings schema (settings.schema.json's text). Returns the bytes needed.
///
/// # Safety
/// `buf` is null or writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bogdy_setting_schema(buf: *mut c_char, cap: u32) -> u32 {
    // SAFETY: as the caller promises (give runs inside the guard).
    guarded("bogdy_setting_schema", 0, || unsafe { give(&bogdy_hle::settings::settings_schema_json(), buf, cap) })
}

/// The values in force (effective.json's text; `{}` before the settings load).
///
/// # Safety
/// `buf` is null or writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bogdy_setting_list(buf: *mut c_char, cap: u32) -> u32 {
    guarded("bogdy_setting_list", 0, || {
        let text = bogdy_hle::settings::settings_list_json().unwrap_or_else(|| "{}".to_owned());
        // SAFETY: as the caller promises.
        unsafe { give(&text, buf, cap) }
    })
}

/// The file's value of setting `key` (`default` or a choice's text); 0 for an
/// unknown key or before the settings load (nothing written).
///
/// # Safety
/// `key` is a NUL-terminated string; `buf` is null or writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bogdy_setting_get(key: *const c_char, buf: *mut c_char, cap: u32) -> u32 {
    guarded("bogdy_setting_get", 0, || {
        // SAFETY: as the caller promises.
        let Some(value) = unsafe { arg(key) }.and_then(bogdy_hle::settings::setting_get) else { return 0 };
        // SAFETY: as the caller promises.
        unsafe { give(&value, buf, cap) }
    })
}

/// Setting `key` becomes `value`, as an F10 change: 0 applied, 1 applied by a
/// frame reset, 2 saved for the next start; below 0 refused (`SetOutcome`).
///
/// # Safety
/// `key` and `value` are NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bogdy_setting_set(key: *const c_char, value: *const c_char) -> i32 {
    guarded("bogdy_setting_set", bogdy_hle::settings::SetOutcome::BadValue as i32, || {
        // SAFETY: as the caller promises.
        let (Some(key), Some(value)) = (unsafe { arg(key) }, unsafe { arg(value) }) else {
            return bogdy_hle::settings::SetOutcome::BadValue as i32;
        };
        let outcome = bogdy_hle::settings::setting_set(key, value);
        println!("settings       Bogdy Menu: {key} = {value} -> {outcome:?}");
        outcome as i32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_cut_on_a_whole_character_and_survive_a_panic() {
        // "\u{f1}" (n with a tilde) is two bytes: a buffer of 3 holds "a" and the NUL, never half of it.
        let mut buf = [0x7f as c_char; 3];
        // SAFETY: a local buffer of 3 bytes.
        assert_eq!(unsafe { give("a\u{f1}b", buf.as_mut_ptr(), 3) }, 5);
        // SAFETY: as above.
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap(), "a");
        let mut buf = [0x7f as c_char; 4];
        // SAFETY: a local buffer of 4 bytes.
        unsafe { give("a\u{f1}b", buf.as_mut_ptr(), 4) };
        // SAFETY: as above.
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap(), "a\u{f1}");
        assert_eq!(whole_chars("a\u{f1}b", 2), 1);
        assert_eq!(whole_chars("a\u{f1}b", 99), 4);
        assert_eq!(guarded("test", -7, || -> i32 { panic!("inside") }), -7, "a panic is the fallback");
        assert_eq!(guarded("test", -7, || 3), 3);
    }

    #[test]
    fn should_size_cut_and_terminate_what_it_gives() {        let mut buf = [0x7f as c_char; 8];
        // SAFETY: a local buffer of 8 bytes.
        assert_eq!(unsafe { give("abcdefghij", buf.as_mut_ptr(), 8) }, 11);
        assert_eq!(buf[7], 0);
        // SAFETY: as above.
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap(), "abcdefg");
        // SAFETY: a null buffer only sizes.
        assert_eq!(unsafe { give("abc", std::ptr::null_mut(), 0) }, 4);
    }

    #[test]
    fn should_refuse_before_the_settings_load_and_give_the_schema() {
        // SAFETY: NUL-terminated literals.
        assert_eq!(unsafe { bogdy_setting_set(c"hdr".as_ptr(), c"on".as_ptr()) }, bogdy_hle::settings::SetOutcome::NotLoaded as i32);
        // SAFETY: as above; a null buffer.
        assert_eq!(unsafe { bogdy_setting_get(c"hdr".as_ptr(), std::ptr::null_mut(), 0) }, 0);
        // SAFETY: a sizing call.
        assert!(unsafe { bogdy_setting_schema(std::ptr::null_mut(), 0) } > 1000);
    }
}
