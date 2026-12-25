//! `BOGDY_HOLD_WATCHDOG` (off by default; `1`/`on` turns it on, AMD cards
//! only): the title does not end itself over a long stall. Ported from
//! PengVIn (`watchdog.rs`, GPL-3.0-or-later; there credited to the
//! pengvin-linux-nvidia branch Kowalski, the 300 s check found by Sqaarf;
//! see NOTICE.md).
//!
//! The title's watchdog thread (`+0x2215a60`) counts 30 s without a frame;
//! at 0 each of its two loops jumps to a store to address 0 (`+0x2215c35`),
//! and a heartbeat older than 300 s ends the title too. The handler at
//! `+0x23cf620` (reached only from those ends) writes `0x4d8bd421` to address
//! 0 at `+0x23cf683`: the "no frame begun for 20 s" / write-to-0 crash of
//! issues #240 and #222, after a GPU wait of seconds. With the switch on,
//! the two jumps and the 300 s check become no-ops, and so does the store:
//! a wait that does end lets the game go on instead of closing it.
//!
//! It is a diagnostic: a real hang then stays a hang (the window has to be
//! closed by hand) instead of a crash report. Off by default for that reason.
//! We also feed the heartbeat while a pipeline is made (`feed_watchdog_at`);
//! that is unchanged.

use super::Site;
use crate::patched::Patched;

const SWITCH: &str = "BOGDY_HOLD_WATCHDOG";

/// A site and what is written there in its place (as long).
pub(crate) struct Held {
    pub site: Site,
    pub code: &'static [u8],
}

pub(crate) const HELD: [Held; 4] = [
    Held {
        site: Site {
            at: 0x221_5c6e,
            what: "the frame watchdog's end of its 30 s",
            bytes: &[0xff, 0xcd, 0x74, 0x04, 0x89, 0xeb], // dec ebp; je +4; mov ebx, ebp
        },
        code: &[0xff, 0xcd, 0x66, 0x90, 0x89, 0xeb],
    },
    Held {
        site: Site {
            at: 0x221_5d82,
            what: "the frame watchdog's end of its 30 s, in its other loop",
            bytes: &[0xff, 0xcd, 0x74, 0x04, 0x89, 0xe8], // dec ebp; je +4; mov eax, ebp
        },
        code: &[0xff, 0xcd, 0x66, 0x90, 0x89, 0xe8],
    },
    Held {
        site: Site {
            at: 0x221_5bd8,
            what: "the frame watchdog's 300 s heartbeat check",
            bytes: &[0xc5, 0x78, 0x2e, 0xc7, 0x73, 0x2e], // vucomiss xmm8, xmm7; jae +0x2e
        },
        code: &[0xc5, 0x78, 0x2e, 0xc7, 0x66, 0x90],
    },
    Held {
        site: Site {
            at: 0x23c_f683,
            what: "the hang handler's store to address 0",
            // mov dword ptr [0], 0x4d8bd421
            bytes: &[
                0xc7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, 0x21, 0xd4, 0x8b, 0x4d,
            ],
        },
        // An 11-byte no-op: nopw 0x0(rax,rax,1); xchg ax, ax.
        code: &[
            0x66, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x90,
        ],
    },
];

/// What [`install`] writes over.
pub(crate) fn patched() -> Vec<Patched> {
    HELD.iter().map(|h| h.site.first(h.code.len())).collect()
}

/// # Safety
/// The image of `size` bytes at `base` is the supported title build, stays
/// mapped, and no title thread runs yet.
pub(crate) unsafe fn install(base: usize, size: usize) {
    let raw = bogdy_core::switches::var(SWITCH);
    if !super::on_if_asked(raw.as_deref()) {
        return;
    }
    let sites: Vec<&Site> = HELD.iter().map(|h| &h.site).collect();
    // SAFETY: the caller's.
    let bad = unsafe { super::differing(base, size, &sites) };
    if !bad.is_empty() {
        tracing::warn!(
            "title watchdog ({SWITCH}): NOT held, the title's bytes differ: {}",
            bad.join("; ")
        );
        return;
    }
    for (n, h) in HELD.iter().enumerate() {
        // SAFETY: the caller's; the bytes were compared above and again by `patch`.
        if let Err(e) = unsafe { bogdy_loader::patch(base + h.site.at, h.site.bytes, h.code) } {
            tracing::warn!(
                "title watchdog ({SWITCH}): {} at +{:#x} not written: {e}",
                h.site.what,
                h.site.at
            );
            // All or none: put back what was written.
            for back in &HELD[..n] {
                // SAFETY: as above; the bytes written a moment ago.
                let _ =
                    unsafe { bogdy_loader::patch(base + back.site.at, back.code, back.site.bytes) };
            }
            return;
        }
    }
    tracing::warn!(
        "title watchdog ({SWITCH}): held; the title no longer ends itself after 30 s without a frame or a 300 s \
         heartbeat (diagnostic: a real hang stays a hang)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_take_out_the_jumps_and_nothing_else() {
        for (h, jump, to) in [
            (&HELD[0], 2, 0x221_5c76),
            (&HELD[1], 2, 0x221_5d8a),
            (&HELD[2], 4, 0x221_5c0c),
        ] {
            let (was, now) = (h.site.bytes, h.code);
            assert!(
                matches!(was[jump], 0x74 | 0x73),
                "{}: a je or jae",
                h.site.what
            );
            assert_eq!(
                h.site.at + jump + 2 + was[jump + 1] as usize,
                to,
                "{}",
                h.site.what
            );
            assert_eq!(now[jump..jump + 2], [0x66, 0x90]);
            assert_eq!(
                (&now[..jump], &now[jump + 2..]),
                (&was[..jump], &was[jump + 2..])
            );
        }
        for h in &HELD {
            assert_eq!(h.code.len(), h.site.bytes.len(), "{}", h.site.what);
        }
    }

    #[test]
    fn should_turn_the_store_to_zero_into_a_no_op() {
        let store = &HELD[3];
        assert_eq!(
            store.site.bytes[..7],
            [0xc7, 0x04, 0x25, 0, 0, 0, 0],
            "mov dword [0], imm32"
        );
        assert_eq!(store.site.bytes[7..], 0x4d8b_d421u32.to_le_bytes());
        assert_eq!(store.code[..4], [0x66, 0x0f, 0x1f, 0x84], "nopw");
    }

    #[test]
    fn should_be_off_unless_asked() {
        assert!(!crate::pengvin::on_if_asked(None));
        assert!(crate::pengvin::on_if_asked(Some("1")));
    }
}
