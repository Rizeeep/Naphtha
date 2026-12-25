//! What is known of the places the title closes at, for one line of the crash
//! report: from the players' reports and the disassembly of the one build
//! (Series X 1.0.2.1). An address says little to a player, and the most
//! common one, `+0x23cf683`, says the wrong thing: it reads as a bad write and
//! is the title ending itself because the frames had stopped.

/// The supported image's name, up to its extension.
const IMAGE: &str = "bogdy-image-b99f876b74d4a77f";

const WATCHDOG: &str = "the title's own watchdog: it closes the game after 30 s without a frame. This address is not the \
                        fault; what stopped the frames is (the card hung, or a wait that did not end), and the log's \
                        lines before it say which";
const FULL_POOL: &str = "a pool of the title's was full or was never made, and its code stops there";
const SCRIPT: &str = "a mission script of the title used an object that no longer exists";
const CLEARED: &str = "an object the title still listed had been cleared (BOGDY_TITLE_GUARDS=1 passes over it)";
const NO_STORAGE: &str = "a list of the title's had no storage for its entries (BOGDY_TITLE_GUARDS=1 leaves the entry out)";

/// The places, as RVAs of the image.
const PLACES: [(usize, &str); 26] = [
    (0x23c_f683, WATCHDOG),
    (0x221_5c35, WATCHDOG),
    (0xc3_2642, FULL_POOL),
    (0x8f_67e7, FULL_POOL),
    (0x4f3_fc13, FULL_POOL),
    (0x3_1f50, "the title asked a ring of its own for memory before the ring was made, or for more than it has"),
    (0x3bf4, "the title could not make one of its objects (it was given no memory)"),
    (0x26_eacf, "the title's scene queue ran over the end of its storage (BOGDY_SCENE_QUEUE=1 gives it more)"),
    (0x3de_5030, SCRIPT),
    (0x3de_5cea, SCRIPT),
    (0x3de_5f4f, SCRIPT),
    (0x3ea_f1f3, SCRIPT),
    (0x4e5_984b, CLEARED),
    (0x4e5_9bca, CLEARED),
    (0x4e5_978c, CLEARED),
    (0x7_acf6, CLEARED),
    (0x4ee_e4ec, CLEARED),
    (0x4ee_e543, CLEARED),
    (0x4ee_e65a, CLEARED),
    (0x4ee_e682, CLEARED),
    (0x4ee_e6ed, CLEARED),
    (0x4db_9ad6, NO_STORAGE),
    (0x4db_9b52, NO_STORAGE),
    (0x4da_10b9, "the title walked past the end of a model's parts: the model's data was not what it expected"),
    (0x4da_6315, "a streamed resource held a pointer outside itself: a damaged game file, or damaged memory. Verify the \
                  game's files"),
    (0x221_06e0, "the title stopped itself: something it has no answer for, asked of one of its memory allocators"),
];

/// What is known of `place` (`module+0xrva`, `crate::crash::locate`).
pub(crate) fn known(place: &str) -> Option<&'static str> {
    let (module, rva) = place.split_once("+0x")?;
    if !module.starts_with(IMAGE) {
        return None;
    }
    let rva = usize::from_str_radix(rva, 16).ok()?;
    PLACES.iter().find(|(at, _)| *at == rva).map(|(_, what)| *what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_say_that_the_watchdog_is_not_the_fault() {
        let said = known("bogdy-image-b99f876b74d4a77f.dll+0x23cf683").unwrap();
        assert!(said.contains("not the fault"), "{said}");
        assert!(known("bogdy-image-b99f876b74d4a77f.dll+0x3bf4").is_some());
        // Every place the title reads a cleared part (#514) or writes a list with no storage (#481).
        for at in ["4e5984b", "4e59bca", "4e5978c", "7acf6", "4eee4ec", "4eee543", "4eee65a", "4eee682", "4eee6ed", "4db9ad6", "4db9b52"] {
            let said = known(&format!("bogdy-image-b99f876b74d4a77f.dll+0x{at}")).unwrap_or_else(|| panic!("+0x{at}"));
            assert!(said.contains("BOGDY_TITLE_GUARDS"), "{said}");
        }
    }

    #[test]
    fn should_know_nothing_of_other_places_and_other_images() {
        assert_eq!(known("bogdy-image-b99f876b74d4a77f.dll+0x23cf684"), None);
        assert_eq!(known("bogdy-image-0123456789abcdef.dll+0x23cf683"), None);
        assert_eq!(known("amdxc64.dll+0x23cf683"), None);
        assert_eq!(known("0x23cf683"), None);
    }

    #[test]
    fn should_hold_each_place_once() {
        let mut at: Vec<usize> = PLACES.iter().map(|(at, _)| *at).collect();
        at.sort_unstable();
        at.dedup();
        assert_eq!(at.len(), PLACES.len());
    }
}
