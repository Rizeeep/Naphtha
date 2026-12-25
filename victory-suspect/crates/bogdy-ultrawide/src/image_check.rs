//! Offline check of the patch lists against the title's executable on disk
//! (the patcher writes all of a list or none of it): `SUSPECT_UW_TEST_IMAGE` =
//! the path of the retail executable, then `cargo test -- --ignored`.
use crate::{options::Options, patches, resolve_options};

/// The executable's sections laid out at their RVAs, as the loader maps them.
fn mapped(path: &std::ffi::OsStr) -> Vec<u8> {
    let file = std::fs::read(path).expect("the title's executable");
    let u16_at = |at: usize| u16::from_le_bytes(file[at..at + 2].try_into().unwrap()) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let pe = u32_at(0x3c);
    let mut image = vec![0u8; u32_at(pe + 24 + 56)];
    let headers = u32_at(pe + 24 + 60);
    image[..headers].copy_from_slice(&file[..headers]);
    let table = pe + 24 + u16_at(pe + 20);
    for s in (0..u16_at(pe + 6)).map(|i| table + i * 40) {
        let (rva, raw, at) = (u32_at(s + 12), u32_at(s + 16), u32_at(s + 20));
        let n = raw.min(image.len() - rva);
        image[rva..rva + n].copy_from_slice(&file[at..at + n]);
    }
    image
}

#[test]
#[ignore = "needs the title's executable (SUSPECT_UW_TEST_IMAGE)"]
fn every_offered_size_patches_the_title() {
    let image = mapped(&std::env::var_os("SUSPECT_UW_TEST_IMAGE").expect("SUSPECT_UW_TEST_IMAGE"));
    let read = |rva: usize, n: usize| image.get(rva..rva.checked_add(n)?).map(<[u8]>::to_vec);
    let mut failed = Vec::new();
    let sizes = [
        (3840, 2400), (3840, 2160), (3440, 1440), (2560, 1600), (2560, 1440), (1920, 1200), (1920, 1080),
        (1680, 1050), (1664, 936), (1280, 800), (1280, 720), (2560, 1080), (3840, 1600), (5120, 1440), (5120, 2160),
        (2580, 1080), (3414, 1440), (3456, 1440), (2304, 1440), (3840, 1080),
    ];
    for size in sizes {
        for custom in [true, false] {
            let o = if custom {
                resolve_options(Some(size), None, Options::default)
            } else {
                resolve_options(None, None, || Options { res: Some(size), ..Default::default() })
            };
            match patches::patch_list(&o, &read) {
                Ok(list) => { println!("{size:?} custom={custom}: {} patches", list.len()); }
                Err(bad) => failed.push((size, custom, bad)),
            }
        }
    }
    assert!(failed.is_empty(), "the title's code differs: {failed:x?}");
}
