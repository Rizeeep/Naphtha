//! V2.8, AMD: the FSR upscaler's inputs against the frame's render size.
//! FidelityFX-SDK issue #218 (26-11-2026): FSR 4.1.2's output is corrupt
//! when the colour, depth or motion vector textures are larger than
//! `renderSize`, as with dynamic resolution into targets made for the
//! largest size (even without auto exposure).
//!
//! Always (log only, free): a dispatch whose colour, depth or motion vectors
//! (these at render size; not with display-size motion vectors) are larger
//! than its render size is counted, the first one said with its sizes and
//! the FSR version, and the count every 30 s while it happens.
//!
//! `BOGDY_FSR_INPUT_FIT=1` (off by default, only with FSR 4): such inputs are
//! described to the runtime with the render size as their width and height
//! (the texture is the same; the frame's part of it starts at its corner, as
//! FSR reads it). A guard for the A/B of #218: whether the runtime sizes its
//! reads by the description is not documented, hence off. A copy into
//! exact-size textures is not possible for depth (D3D12 copies a depth
//! texture whole only) and would cost memory and bandwidth.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use crate::ffx::Resource;

/// The inputs looked at (places in the dispatch): colour, depth, motion vectors.
const COLOUR: usize = 0;
const DEPTH: usize = 1;
const VECTORS: usize = 2;

/// Whether `size` is larger than `render` on either side.
pub(crate) fn oversized(size: [u32; 2], render: [u32; 2]) -> bool {
    render[0] != 0 && render[1] != 0 && (size[0] > render[0] || size[1] > render[1])
}

/// The places of the inputs larger than `render` (motion vectors only when
/// they are at render size).
pub(crate) fn oversized_inputs(resources: &[Resource; 7], render: [u32; 2], vectors_at_output: bool) -> Vec<usize> {
    [COLOUR, DEPTH, VECTORS]
        .into_iter()
        .filter(|&i| !(i == VECTORS && vectors_at_output))
        .filter(|&i| !resources[i].resource.is_null())
        .filter(|&i| oversized([resources[i].description.width, resources[i].description.height], render))
        .collect()
}

/// The descriptions of `places` given the render size (`BOGDY_FSR_INPUT_FIT`).
pub(crate) fn fit(resources: &mut [Resource; 7], places: &[usize], render: [u32; 2]) {
    for &i in places {
        let d = &mut resources[i].description;
        d.width = d.width.min(render[0]);
        d.height = d.height.min(render[1]);
    }
}

fn fit_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

fn fit_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| fit_switch(bogdy_core::switches::var("BOGDY_FSR_INPUT_FIT").as_deref()))
}

/// Whether the FSR version running is 4.x.
fn fsr4() -> bool {
    crate::fsr::version().is_some_and(|v| v.trim_start_matches(|c: char| !c.is_ascii_digit()).starts_with('4'))
}

static OVERSIZED: AtomicU64 = AtomicU64::new(0);
static FITTED: AtomicU64 = AtomicU64::new(0);

/// At a dispatch with the host resources in `resources` and render size
/// `render`: counted and said where an input is larger, and fitted where asked.
pub(crate) fn check(resources: &mut [Resource; 7], render: [u32; 2], vectors_at_output: bool) {
    let places = oversized_inputs(resources, render, vectors_at_output);
    if places.is_empty() {
        return;
    }
    let n = OVERSIZED.fetch_add(1, Relaxed) + 1;
    let four = fsr4();
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        let sizes: Vec<String> = places
            .iter()
            .map(|&i| format!("{}: {}x{}", i, resources[i].description.width, resources[i].description.height))
            .collect();
        tracing::warn!(
            render = format_args!("{}x{}", render[0], render[1]),
            inputs = ?sizes,
            version = crate::fsr::version().as_deref().unwrap_or("?"),
            fit = four && fit_asked(),
            "FSR: inputs larger than the render size (colour 0, depth 1, motion vectors 2); FSR 4.1.2 can draw a \
             corrupt picture so (FidelityFX-SDK #218). BOGDY_FSR_INPUT_FIT=1 describes them at the render size \
             (said once; counted)"
        );
    }
    if four && fit_asked() {
        fit(resources, &places, render);
        FITTED.fetch_add(1, Relaxed);
    }
    // Every 30 s while it happens (at 30 fps: every 900th such dispatch).
    if n.is_multiple_of(900) {
        tracing::debug!(
            oversized = n,
            fitted = FITTED.load(Relaxed),
            "FSR: dispatches with inputs larger than the render size since the start"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, fit_switch, oversized, oversized_inputs};
    use crate::ffx::Resource;

    fn named(w: u32, h: u32) -> Resource {
        let mut r = Resource::NONE;
        r.resource = 8 as *mut _;
        r.description.width = w;
        r.description.height = h;
        r
    }

    #[test]
    fn should_tell_larger_inputs_from_fitting_ones() {
        assert!(!oversized([1706, 960], [1706, 960]));
        assert!(oversized([2560, 1440], [1706, 960]));
        assert!(oversized([1706, 961], [1706, 960]));
        assert!(!oversized([2560, 1440], [0, 0]));
    }

    #[test]
    fn should_pick_colour_depth_and_render_size_vectors_only() {
        let mut rs = [Resource::NONE; 7];
        rs[0] = named(2560, 1440);
        rs[1] = named(1706, 960);
        rs[2] = named(2560, 1440);
        rs[6] = named(2560, 1440);
        assert_eq!(oversized_inputs(&rs, [1706, 960], false), [0, 2]);
        assert_eq!(oversized_inputs(&rs, [1706, 960], true), [0]);
        fit(&mut rs, &[0, 2], [1706, 960]);
        assert_eq!((rs[0].description.width, rs[0].description.height), (1706, 960));
        assert_eq!(rs[6].description.width, 2560);
        assert!(oversized_inputs(&rs, [1706, 960], false).is_empty());
        assert!(!fit_switch(None) && fit_switch(Some("1")));
    }
}
