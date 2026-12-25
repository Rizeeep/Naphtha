//! Maintainer-requested visible identity. Upstream notices stay unchanged.

pub const WINDOW_TITLE: &str = "GRAND THEFT AUTO 6 - BY BOGDY";

/// The product name shown to the player (overlay headers, message boxes).
pub const PRODUCT_NAME: &str = "BY BOGDY 6 PC EDITION";

pub fn window_title_wide() -> &'static [u16] {
    static WORDS: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    WORDS.get_or_init(|| WINDOW_TITLE.encode_utf16().chain([0]).collect())
}

/// The BOGDY VI logo (project artwork, multi-size ICO: 16 to 256 px, PNG
/// frames) used as the program's icon resource.
pub fn icon_file() -> Vec<u8> {
    include_bytes!("../assets/bogdy-vi.ico").to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_a_multi_size_ico() {
        let ico = icon_file();
        assert_eq!(&ico[..4], &[0, 0, 1, 0], "ICO header");
        let images = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
        assert!(images >= 4, "{images} images");
        for i in 0..images {
            let entry = &ico[6 + 16 * i..22 + 16 * i];
            let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let at = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            assert!(size > 0 && at + size <= ico.len(), "image {i} inside the file");
        }
    }

    #[test]
    fn the_window_title_is_unchanged() {
        assert_eq!(WINDOW_TITLE, "GRAND THEFT AUTO 6 - BY BOGDY");
    }
}