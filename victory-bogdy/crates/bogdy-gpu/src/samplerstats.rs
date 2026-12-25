//! What kinds of samplers the title uses, on AMD cards: a count by class of
//! the pipelines' static samplers (one per pipeline stage that has it, as
//! made, comparable with the 2.1 counts) and, apart, of the sampler
//! descriptors made. A line at info after the title's render phases are
//! built and then at most every 60 s while the counts move. Nothing is
//! changed; on other cards nothing is counted.
//!
//! Counted where pipelines and descriptors are made, never per frame:
//! relaxed atomic adds only.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::D3D12_SAMPLER_DESC;

/// The classes, in the order of the line.
const CLASSES: [&str; 14] = [
    "aniso1",
    "aniso2",
    "aniso4",
    "aniso8",
    "aniso16",
    "trilinear_wrap",
    "trilinear_clamp",
    "trilinear_border",
    "trilinear_mirror",
    "bilinear",
    "point",
    "comparison",
    "min_max",
    "other",
];

/// The sampler bias buckets, in the order of the line (V2.7: a NaN or an
/// infinity has its own, last, instead of falling in `above_0`).
const BIASES: [&str; 5] = ["below_minus_1", "minus_1_to_0", "zero", "above_0", "non_finite"];

struct Counts {
    classes: [AtomicU64; CLASSES.len()],
    biases: [AtomicU64; BIASES.len()],
}

impl Counts {
    const fn new() -> Self {
        Counts { classes: [const { AtomicU64::new(0) }; CLASSES.len()], biases: [const { AtomicU64::new(0) }; BIASES.len()] }
    }

    /// Adds one; the total before it.
    fn add(&self, class: usize, bias: usize) -> u64 {
        self.biases[bias].fetch_add(1, Relaxed);
        self.classes[class].fetch_add(1, Relaxed)
    }

    fn total(&self) -> u64 {
        self.classes.iter().map(|c| c.load(Relaxed)).sum()
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for (name, n) in CLASSES.iter().zip(&self.classes) {
            let n = n.load(Relaxed);
            if n > 0 {
                out.push_str(&format!(" {name}={n}"));
            }
        }
        out.push_str(" | bias");
        for (name, n) in BIASES.iter().zip(&self.biases) {
            out.push_str(&format!(" {name}={}", n.load(Relaxed)));
        }
        out
    }
}

/// Static samplers, one per pipeline stage that has it.
static STATIC: Counts = Counts::new();
/// Sampler descriptors made (the title's and the console's descriptions).
static MADE: Counts = Counts::new();
/// Seconds from [`START`] at the last line, and the totals then.
static LAST_LINE_S: AtomicU64 = AtomicU64::new(0);
static LAST_TOTAL: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

const EVERY_S: u64 = 60;

/// The class of a sampler: `filter` a `D3D12_FILTER`, `address_u` its first
/// address mode (1 wrap, 2 mirror, 3 clamp, 4 border, 5 mirror once).
pub(crate) fn class_of(filter: u32, address_u: u32, anisotropy: u32) -> usize {
    let index = |name: &str| CLASSES.iter().position(|c| *c == name).unwrap_or(CLASSES.len() - 1);
    match filter >> 7 & 3 {
        1 => return index("comparison"),
        2 | 3 => return index("min_max"),
        _ => {}
    }
    match filter & 0x7f {
        0x55 | 0x54 => match anisotropy {
            0 | 1 => index("aniso1"),
            2 => index("aniso2"),
            3 | 4 => index("aniso4"),
            5..=8 => index("aniso8"),
            _ => index("aniso16"),
        },
        0x15 => match address_u {
            1 => index("trilinear_wrap"),
            3 => index("trilinear_clamp"),
            4 => index("trilinear_border"),
            _ => index("trilinear_mirror"),
        },
        0x14 => index("bilinear"),
        0x00 => index("point"),
        _ => index("other"),
    }
}

/// The bias bucket of a sampler's bias.
pub(crate) fn bias_of(bias: f32) -> usize {
    if !bias.is_finite() {
        4
    } else if bias < -1.0 {
        0
    } else if bias < 0.0 {
        1
    } else if bias == 0.0 {
        2
    } else {
        3
    }
}

/// One static sampler of a pipeline stage, as it goes in the root signature.
pub(crate) fn count_static(filter: u32, address_u: u32, anisotropy: u32, bias: f32) {
    if !bogdy_shader::emit::host_is_amd() {
        return;
    }
    let before = STATIC.add(class_of(filter, address_u, anisotropy), bias_of(bias));
    if before % 256 == 255 {
        tick();
    }
}

/// The bias bucket of a descriptor: `non_finite` when the title's own bias
/// (`own`, before any clean-up) was not finite, else the bias as made.
fn made_bias_of(made: f32, own: f32) -> usize {
    if own.is_finite() { bias_of(made) } else { bias_of(own) }
}

/// One sampler descriptor, as made on the host; `own` the title's own bias.
pub(crate) fn count_made(desc: &D3D12_SAMPLER_DESC, own: f32) {
    if !bogdy_shader::emit::host_is_amd() {
        return;
    }
    let class = class_of(desc.Filter.0 as u32, desc.AddressU.0 as u32, desc.MaxAnisotropy);
    let before = MADE.add(class, made_bias_of(desc.MipLODBias, own));
    if before % 256 == 255 {
        tick();
    }
}

fn seconds() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_secs()
}

/// The line, if the counts moved and 60 s went by since the last one.
fn tick() {
    let now = seconds();
    let last = LAST_LINE_S.load(Relaxed);
    if now < last + EVERY_S || STATIC.total() + MADE.total() == LAST_TOTAL.load(Relaxed) {
        return;
    }
    if LAST_LINE_S.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        write("every 60 s");
    }
}

/// The line now (`when`: what it follows), on AMD cards only.
pub(crate) fn line(when: &str) {
    if !bogdy_shader::emit::host_is_amd() {
        return;
    }
    LAST_LINE_S.store(seconds(), Relaxed);
    write(when);
}

fn write(when: &str) {
    LAST_TOTAL.store(STATIC.total() + MADE.total(), Relaxed);
    tracing::info!(
        when,
        "samplers: static (per pipeline stage){} || made (descriptors){}",
        STATIC.text(),
        MADE.text()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(class: usize) -> &'static str {
        CLASSES[class]
    }

    #[test]
    fn should_class_samplers_by_filter_anisotropy_and_address() {
        assert_eq!(name(class_of(0x55, 1, 1)), "aniso1");
        assert_eq!(name(class_of(0x55, 1, 2)), "aniso2");
        assert_eq!(name(class_of(0x54, 3, 4)), "aniso4");
        assert_eq!(name(class_of(0x55, 3, 8)), "aniso8");
        assert_eq!(name(class_of(0x55, 3, 16)), "aniso16");
        assert_eq!(name(class_of(0x15, 1, 1)), "trilinear_wrap");
        assert_eq!(name(class_of(0x15, 3, 1)), "trilinear_clamp");
        assert_eq!(name(class_of(0x15, 4, 1)), "trilinear_border");
        assert_eq!(name(class_of(0x15, 2, 1)), "trilinear_mirror");
        assert_eq!(name(class_of(0x14, 1, 1)), "bilinear");
        assert_eq!(name(class_of(0x00, 1, 1)), "point");
        assert_eq!(name(class_of(0x95, 3, 1)), "comparison");
        assert_eq!(name(class_of(0xd5, 3, 4)), "comparison");
        assert_eq!(name(class_of(0x115, 3, 1)), "min_max");
        assert_eq!(name(class_of(0x195, 3, 1)), "min_max");
        assert_eq!(name(class_of(0x10, 1, 1)), "other");
    }

    #[test]
    fn should_bucket_the_bias_around_zero_and_minus_one() {
        assert_eq!(bias_of(-1.5), 0);
        assert_eq!(bias_of(-1.0), 1);
        assert_eq!(bias_of(-0.5), 1);
        assert_eq!(bias_of(0.0), 2);
        assert_eq!(bias_of(-0.0), 2);
        assert_eq!(bias_of(0.25), 3);
    }

    #[test]
    fn should_bucket_a_nan_or_infinite_bias_apart() {
        for bad in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(BIASES[bias_of(bad)], "non_finite", "{bad}");
            // The title's NaN is counted as such even once the clean-up made it 0.
            assert_eq!(BIASES[made_bias_of(0.0, bad)], "non_finite", "{bad}");
        }
        assert_eq!(BIASES[bias_of(15.99)], "above_0");
        assert_eq!(BIASES[made_bias_of(-1.5, -0.5)], "below_minus_1");
        let c = Counts::new();
        c.add(0, bias_of(f32::NAN));
        assert!(c.text().ends_with(" non_finite=1"), "{}", c.text());
    }
}
