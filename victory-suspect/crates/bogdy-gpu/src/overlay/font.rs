//! The panels' type: lines of text in the system's proportional fonts, as
//! coverage masks.

/// A line of text as coverage, `width` x `height` pixels.
#[derive(Clone)]
pub(crate) struct Mask {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) alpha: std::sync::Arc<[u8]>,
}

/// `text` in the system's proportional type, `px` pixels high, `spacing`
/// pixels more between characters. `None` without a system font.
pub(super) fn rasterize_line(text: &str, px: u32, weight: super::scene::Weight, spacing: i32) -> Option<Mask> {
    #[cfg(windows)]
    {
        windows_gdi::line(text, px, weight, spacing)
    }
    #[cfg(not(windows))]
    {
        let _ = (text, px, weight, spacing);
        None
    }
}

#[cfg(windows)]
mod windows_gdi {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels_per_meter: i32,
        y_pels_per_meter: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[repr(C)]
    struct GdiSize {
        cx: i32,
        cy: i32,
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut c_void,
            info: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            section: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        #[allow(clippy::too_many_arguments)]
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strikeout: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
        fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
        #[allow(clippy::too_many_arguments)]
        fn ExtTextOutW(hdc: *mut c_void, x: i32, y: i32, options: u32, rect: *const c_void, text: *const u16, count: u32, dx: *const i32) -> i32;
        #[allow(clippy::too_many_arguments)]
        fn GetTextExtentExPointW(hdc: *mut c_void, text: *const u16, count: i32, most: i32, fit: *mut i32, dx: *mut i32, size: *mut GdiSize) -> i32;
        fn GetTextExtentPoint32W(hdc: *mut c_void, text: *const u16, count: i32, size: *mut GdiSize) -> i32;
        fn GetTextFaceW(hdc: *mut c_void, count: i32, face: *mut u16) -> i32;
        fn GdiFlush() -> i32;
        fn SetTextCharacterExtra(hdc: *mut c_void, extra: i32) -> i32;
    }

    const TRANSPARENT: i32 = 1;
    const ANTIALIASED_QUALITY: u32 = 4;
    const FW_NORMAL: i32 = 400;

    fn installed(families: &[&str]) -> Vec<u16> {
        let wide = |name: &str| name.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: self-owned DC and font objects, deleted before returning.
        let found = unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return wide(families[0]);
            }
            let found = families.iter().copied().find(|family| {
                let asked = wide(family);
                let font = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, 1, 0, 0, 0, 0, asked.as_ptr());
                if font.is_null() {
                    return false;
                }
                let old = SelectObject(dc, font);
                if old.is_null() {
                    DeleteObject(font);
                    return false;
                }
                let mut got = [0u16; 64];
                let len = GetTextFaceW(dc, got.len() as i32, got.as_mut_ptr());
                SelectObject(dc, old);
                DeleteObject(font);
                let len = usize::try_from(len).unwrap_or(0).min(got.len());
                let got = String::from_utf16_lossy(&got[..len]);
                got.trim_end_matches('\0').eq_ignore_ascii_case(family)
            });
            DeleteDC(dc);
            found
        };
        wide(found.unwrap_or(families[0]))
    }

    /// Where each character begins, from the ends of the characters as the
    /// font has them (`ends`): the figures in cells of one width, `cell`, each
    /// in the middle of its own. Returns the starts and the whole width.
    fn places(units: &[u16], ends: &[i32], cell: i32) -> (Vec<i32>, i32) {
        let (mut at, mut before) = (0, 0);
        let mut starts = Vec::with_capacity(units.len());
        for (&unit, &end) in units.iter().zip(ends) {
            let wide = end - before;
            before = end;
            let room = if (0x30..0x3A).contains(&unit) { cell.max(wide) } else { wide };
            starts.push(at + (room - wide) / 2);
            at += room;
        }
        (starts, at)
    }

    #[cfg(test)]
    #[test]
    fn a_narrow_figure_stands_in_the_middle_of_its_cell() {
        let units: Vec<u16> = "a11".encode_utf16().collect();
        assert_eq!(places(&units, &[5, 9, 13], 8), (vec![0, 7, 15], 21));
        assert_eq!(places(&units[..1], &[5], 8), (vec![0], 5));
    }

    type LineKey = (String, u32, super::super::scene::Weight, i32);

    /// [`super::rasterize_line`], cached (the panels repeat their words; the
    /// cache is emptied when the changing numbers have filled it).
    pub(super) fn line(text: &str, px: u32, weight: super::super::scene::Weight, spacing: i32) -> Option<super::Mask> {
        use super::super::scene::Weight;
        static CACHE: OnceLock<Mutex<HashMap<LineKey, super::Mask>>> = OnceLock::new();
        static FACES: OnceLock<[Vec<u16>; 3]> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = (text.to_owned(), px, weight, spacing);
        if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Some(hit.clone());
        }
        let [body, display, icons] = FACES.get_or_init(|| {
            [installed(&["Segoe UI Variable Text", "Segoe UI", "Tahoma"]), installed(&["Bahnschrift", "Segoe UI", "Tahoma"]), installed(&["Segoe Fluent Icons", "Segoe MDL2 Assets"])]
        });
        let (face, heavy) = match weight {
            Weight::Regular => (body, FW_NORMAL),
            Weight::Semibold => (body, 600),
            Weight::Bold => (body, 700),
            Weight::Display => (display, 700),
            Weight::Icon => (icons, FW_NORMAL),
        };
        let units: Vec<u16> = text.encode_utf16().collect();
        let count = i32::try_from(units.len()).ok()?;
        // SAFETY: the DC, the font and the DIB section are owned by this call
        // and released before it returns; the DIB holds width x height words.
        let mask = unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let font = CreateFontW(-(px as i32), 0, 0, 0, heavy, 0, 0, 0, 1, 0, 0, ANTIALIASED_QUALITY, 0, face.as_ptr());
            if font.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old_font = SelectObject(dc, font);
            SetTextCharacterExtra(dc, spacing);
            let mut extent = GdiSize { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, units.as_ptr(), count, &mut extent);
            // The figures all as wide as the widest, so that a changing
            // number does not move.
            let mut starts = None;
            if units.iter().any(|u| (0x30..0x3A).contains(u)) {
                let ends_of = |text: &[u16]| {
                    let mut ends = vec![0i32; text.len()];
                    let mut size = GdiSize { cx: 0, cy: 0 };
                    let ok = GetTextExtentExPointW(dc, text.as_ptr(), text.len() as i32, 0, std::ptr::null_mut(), ends.as_mut_ptr(), &mut size);
                    (ok != 0).then_some(ends)
                };
                let figures: Vec<u16> = (0x30..0x3A).collect();
                if let (Some(all), Some(ends)) = (ends_of(&figures), ends_of(&units)) {
                    let cell = (0..10).map(|i| all[i] - if i == 0 { 0 } else { all[i - 1] }).max().unwrap_or(0);
                    let (at, wide) = places(&units, &ends, cell);
                    extent.cx = wide;
                    starts = Some(at);
                }
            }
            // A pixel of room on each side for the antialiasing.
            let (width, height) = ((extent.cx.max(0) as u32 + 2).min(8192), extent.cy.max(1) as u32);
            let info = BitmapInfo {
                header: BitmapInfoHeader {
                    size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    width: width as i32,
                    height: -(height as i32),
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_pels_per_meter: 0,
                    y_pels_per_meter: 0,
                    clr_used: 0,
                    clr_important: 0,
                },
                colors: [0],
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
            let mask = (!bmp.is_null() && !bits.is_null()).then(|| {
                let old_bmp = SelectObject(dc, bmp);
                let total = (width * height) as usize;
                std::ptr::write_bytes(bits.cast::<u32>(), 0, total);
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, 0x00FF_FFFF);
                // From one start to the next; the last one's is not read.
                let steps: Option<Vec<i32>> =
                    starts.as_ref().map(|s| s.windows(2).map(|w| w[1] - w[0]).chain([0]).collect());
                let first = starts.as_ref().map_or(0, |s| s[0]);
                let dx = steps.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
                ExtTextOutW(dc, 1 + first, 0, 0, std::ptr::null(), units.as_ptr(), count as u32, dx);
                GdiFlush();
                let raw = std::slice::from_raw_parts(bits.cast::<u32>(), total);
                let alpha = raw.iter().map(|&p| (((p >> 16 & 0xFF) + 2 * (p >> 8 & 0xFF) + (p & 0xFF)) / 4) as u8).collect();
                SelectObject(dc, old_bmp);
                super::Mask { width, height, alpha }
            });
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            SelectObject(dc, old_font);
            DeleteObject(font);
            DeleteDC(dc);
            mask
        }?;
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 1500 {
            cache.clear();
        }
        cache.insert(key, mask.clone());
        Some(mask)
    }
}
