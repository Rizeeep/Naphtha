//! The engine's own panels, drawn over the frame it presents: the settings
//! menu (`bogdy_hle::settings`) in the middle, the performance panel
//! ([`perf`]) in the corner the player picks (or the middle of the top, below
//! the progress: [`monitor_at`]), and the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, each shown and hidden on
//! its own.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is drawn into pixels on the processor once per change of its
//! content, into an upload buffer of its own. An opaque one is copied into
//! the back buffer by each present while it shows (`CopyTextureRegion`); a
//! translucent one is copied once into a texture, which each present draws
//! over the picture (`crate::planes`). Both on either path a picture
//! reaches the swap chain by (`Host::present`, and frame generation's own
//! presents). With none shown, the present reads one flag and nothing else
//! is done; nothing runs on the recording threads. The monitor and the menu
//! are rasterized and uploaded by threads of their own, so a present only
//! records the copy or the draw.

mod font;
pub mod perf;
pub mod scene;
pub mod theme;

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub use scene::Scene;

/// A place a panel is drawn at, each with a panel of its own: the middle
/// of the output (the menu's, [`show_scene`]), its top left corner
/// ([`show_in_corner`]) and the middle of its top ([`show_at_top`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    Top = 2,
}

const PLACES: [Place; 3] = [Place::Middle, Place::Corner, Place::Top];

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Arc<Scene>)>>,
}

static SLOTS: [Slot; 3] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; 3];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put(place: Place, panel: Scene) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, Arc::new(panel)));
    mark_shown(place);
    if place == Place::Middle {
        copy::menu_changed();
    }
}

fn mark_shown(place: Place) {
    let slot = &SLOTS[place as usize];
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SLOTS[place as usize].shown.store(false, Ordering::Release);
    SHOWN.store(SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)), Ordering::Release);
}

/// Shows `scene` in the middle from the next present on, in place of the one
/// shown there.
pub fn show_scene(scene: Scene) {
    put(Place::Middle, scene);
}

/// Where the cursor (`x`, `y` normalized to the client area, which may
/// stretch the output) is on the middle's scene, in the scene's units; `None`
/// while the middle shows no scene. Outside the panel the point is too.
pub fn scene_point((width, height): (u32, u32), cursor: [f32; 2]) -> Option<[f32; 2]> {
    let slot = &SLOTS[Place::Middle as usize];
    if !slot.shown.load(Ordering::Acquire) {
        return None;
    }
    let guard = slot.panel.lock().unwrap_or_else(|e| e.into_inner());
    point_on(&guard.as_ref()?.1, (width, height), cursor)
}

fn point_on(scene: &Scene, (width, height): (u32, u32), [x, y]: [f32; 2]) -> Option<[f32; 2]> {
    let s = scene::middle_scale(scene, width, height);
    if s <= 0.0 {
        return None;
    }
    let drawn = |v: f32| (v * s).round() as u32;
    let origin = [width.saturating_sub(drawn(scene.width)) / 2, height.saturating_sub(drawn(scene.height)) / 2];
    Some([(x * width as f32 - origin[0] as f32) / s, (y * height as f32 - origin[1] as f32) / s])
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    take_away(Place::Middle);
    copy::menu_gone();
}

/// How opaque the menu's grounds are, percent.
const MENU_OPACITY: u32 = 94;

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

/// F9 size relative to the monitor's text scale. At 96 DPI, 50% of the
/// normal 0.75 scale would be below the renderer's 0.5 glyph scale floor.
static PANEL_PERCENT: AtomicU32 = AtomicU32::new(100);

/// Resize the F9 panel on its next drawing, within 75% to 200%.
pub fn ask_panel_scale(percent: u32) {
    PANEL_PERCENT.store(percent.clamp(75, 200), Ordering::Relaxed);
}

/// The requested F9 size before fitting the panel to the output.
pub fn panel_scale() -> u32 {
    PANEL_PERCENT.load(Ordering::Relaxed)
}

/// Shows `scene` in the middle of the top from the next present on, in
/// place of the one shown there.
pub(crate) fn show_at_top(scene: Scene) {
    put(Place::Top, scene);
}

/// Shows no panel at the top from the next present on.
pub(crate) fn hide_top() {
    take_away(Place::Top);
}

/// The top panel drawn as a card in the middle of the output (the loading
/// card while the start holds the player) instead of across the top.
static TOP_CENTRED: AtomicBool = AtomicBool::new(false);

/// Draws the top panel in the middle (`true`) or at the top.
pub(crate) fn centre_top(on: bool) {
    TOP_CENTRED.store(on, Ordering::Relaxed);
}

/// The pixels the top panel takes down from the output's top edge (its inset and height) as
/// its copy was last recorded across the top; 0 when it was not.
static TOP_BELOW: AtomicU32 = AtomicU32::new(0);

/// What the monitor at the top centre stays below: the top panel while it shows across the
/// top, not as the card in the middle. Its last recording's, so a frame late at most, and with
/// no lock of the top's own taken by the monitor's copy.
fn top_below() -> u32 {
    let across = SLOTS[Place::Top as usize].shown.load(Ordering::Acquire) && !TOP_CENTRED.load(Ordering::Relaxed);
    if across { TOP_BELOW.load(Ordering::Relaxed) } else { 0 }
}

/// Where the monitor's `w` x `h` panel goes on a `width` x `height` output, `inset` from its
/// edges, at `corner` ([`perf::Look::corner`]). The top centre goes `below` pixels further
/// down ([`top_below`]), or up at the top where it would not fit there. The caller has seen
/// that the panel and one inset fit the output.
fn monitor_at(corner: u32, width: u32, height: u32, w: u32, h: u32, inset: u32, below: u32) -> (u32, u32) {
    if corner == perf::TOP_CENTRE {
        let under = inset + below;
        return (width.saturating_sub(w) / 2, if under + h + inset <= height { under } else { inset });
    }
    let x = if corner & 1 == 0 { inset } else { width.saturating_sub(w + inset) };
    (x, if corner & 2 == 0 { inset } else { height.saturating_sub(h + inset) })
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// A panel drawn: `width` x `height` pixels, RGB, rows top to bottom.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 3]>,
    /// How opaque each pixel is; `None`: all are.
    pub(crate) alpha: Option<Vec<u8>>,
}

/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one. HDR10 uploads use the paper white bits
/// captured with the output, including when a worker draws the panel later.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode_with_white(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize, pq_white: Option<u32>) {
    let pq = pq_white.map(f32::from_bits);
    let mut pq_cache: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = match pq {
                            Some(white) => *pq_cache
                                .entry([r, g, b])
                                .or_insert_with(|| crate::hdr::pq_word([r, g, b], white)),
                            None => ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30,
                        };
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

/// Writes a translucent `picture` into `to` as display values times their
/// alpha, eight bits each (what `crate::planes` blends).
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch` at
/// least four times the width.
unsafe fn encode_over(picture: &Picture, alpha: &[u8], to: *mut u8, pitch: usize) {
    let wide = picture.width as usize;
    for (y, (row, alphas)) in picture.pixels.chunks(wide).zip(alpha.chunks(wide)).enumerate() {
        for (x, (c, &a)) in row.iter().zip(alphas).enumerate() {
            let over = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
            // SAFETY: inside the caller's rows.
            unsafe { to.add(y * pitch + 4 * x).cast::<[u8; 4]>().write_unaligned([over(c[0]), over(c[1]), over(c[2]), a]) };
        }
    }
}

/// Snapshot the new panel under the same lock as its generation. Fitting,
/// rasterizing and uploading all happen after releasing the lock.
fn changed_panel(place: Place, drawn: u64) -> Option<(u64, Arc<Scene>)> {
    let panel = SLOTS[place as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
    let (number, panel) = panel.as_ref()?;
    (*number != drawn).then(|| (*number, panel.clone()))
}

pub(crate) use copy::record;
use copy::{Output as CornerOutput, Prepared, prepare_corner};

/// The copy of the drawn panel into the back buffer (D3D12).
mod copy {
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::{PLACES, Picture, Place, SLOTS, Scene, Texel, changed_panel, encode_over, encode_with_white, perf, scene};

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: Output,
        panel: Option<Prepared>,
        number: u64,
    }

    /// Both drawing paths key their uploads by the same snapshot. A size or
    /// HDR paper white change also prevents publishing a stale F9 upload.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Output {
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        panel_percent: Option<u32>,
        /// Percent; 100 is copied, not drawn.
        opacity: u32,
        /// The HDR10 paper white (`f32` bits) an opaque, copied panel is
        /// encoded at. A translucent panel is blended by `crate::planes`,
        /// which reads the paper white at every frame, so it carries none
        /// and a live change does not redraw it.
        pq_white: Option<u32>,
    }

    impl Output {
        /// An existing HDR upload can stay visible while F9 redraws at a new
        /// brightness. A resize, scale change or SDR transition must discard it.
        pub(super) fn only_white_changed(self, next: Self) -> bool {
            self.pq_white.is_some() && next.pq_white.is_some()
                && self != next && Self { pq_white: next.pq_white, ..self } == next
        }

        fn new(place: Place, width: u32, height: u32, format: DXGI_FORMAT, hdr_white: Option<f32>) -> Self {
            let opacity = match place {
                // The float format's planes are drawn as they are: not for display values.
                _ if format == DXGI_FORMAT_R16G16B16A16_FLOAT => 100,
                Place::Middle => super::MENU_OPACITY,
                Place::Corner => perf::look().opacity,
                Place::Top => 100,
            };
            let panel_percent = (place == Place::Corner).then(super::panel_scale);
            let pq_white = if format == DXGI_FORMAT_R10G10B10A2_UNORM && opacity == 100 {
                hdr_white.map(f32::to_bits)
            } else {
                None
            };
            Self { width, height, format, panel_percent, opacity, pq_white }
        }
    }

    #[derive(Clone)]
    pub(super) struct Prepared {
        buffer: ID3D12Resource,
        footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        inset: u32,
        /// A translucent panel's texture.
        over: Option<Over>,
    }

    /// The texture a translucent panel is drawn from. It is in the common
    /// state between lists (a simultaneous-access texture goes back to it by
    /// itself), so no list depends on another having run.
    #[derive(Clone)]
    struct Over {
        texture: ID3D12Resource,
        /// How many lists copied the buffer into it.
        copies: Arc<AtomicU8>,
    }

    /// The first lists copy the buffer again: one recorded may not be run.
    const COPIES: u8 = 3;

    /// Between the corner's panel and the output's edges, before scaling.
    const CORNER_INSET: u32 = 16;

    /// Account for monitor DPI and stretching the back buffer into the
    /// window. Keep the original eighths at 100%. Sixteenths give exact
    /// 75% and 125% steps at 96 DPI.
    fn scale_for(dpi: u32, client_height: u32, back_height: u32, percent: u32) -> f32 {
        const AT_96_DPI: f32 = 0.75;
        let stretch = if client_height > 0 { back_height as f32 / client_height as f32 } else { 1.0 };
        let asked = percent as f32 / 100.0;
        let steps = if percent == 100 { 8.0 } else { 16.0 };
        ((dpi as f32 / 96.0 * AT_96_DPI * stretch * asked * steps).round() / steps).clamp(0.5, 4.0)
    }

    static DRAWN: [Mutex<Option<Drawn>>; 3] = [const { Mutex::new(None) }; 3];

    fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    /// `v` logical units at `scale`, in the output's pixels.
    fn px(v: u32, scale: f32) -> u32 {
        (v as f32 * scale).round() as u32
    }

    /// The scale the corner's and the top's panels are drawn at.
    fn corner_scale(panel: &Scene, output: Output) -> Option<f32> {
        let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, output.height));
        fit_corner(panel, output, dpi, client_height)
    }

    /// The scale the corner's panel is drawn at on a `width` x `height`
    /// output at 96 DPI with the window as large as the picture and F9 at
    /// `percent`, and the inset from the edges in logical units: the
    /// monitor's snapshots of what a player sees.
    #[cfg(test)]
    pub(in crate::overlay) fn corner_scale_at(panel: &Scene, width: u32, height: u32, percent: u32) -> Option<(f32, f32)> {
        let output = Output { width, height, format: DXGI_FORMAT_R8G8B8A8_UNORM, panel_percent: Some(percent), opacity: 100, pq_white: None };
        fit_corner(panel, output, 96, height).map(|s| (s, CORNER_INSET as f32))
    }

    fn fit_corner(panel: &Scene, output: Output, dpi: u32, client_height: u32) -> Option<f32> {
        let Output { width, height, panel_percent, .. } = output;
        let at = |percent| scale_for(dpi, client_height, height, percent);
        let mut s = at(panel_percent.unwrap_or(100));
        let (w, h) = (panel.width.ceil() as u32, panel.height.ceil() as u32);
        let fits = |s: f32| px(w + 2 * CORNER_INSET, s) <= width && px(h + 2 * CORNER_INSET, s) <= height;
        if fits(s) {
            return Some(s);
        }

        // Only F9 can shrink. Try smaller presets first, then take smaller
        // steps for tall panels on small outputs at high desktop DPI.
        let requested = panel_percent?;
        for percent in [150, 125, 100, 75] {
            if percent < requested {
                s = at(percent);
                if fits(s) {
                    return Some(s);
                }
            }
        }
        while s > 0.5 {
            s -= 1.0 / 16.0;
            if fits(s) {
                return Some(s);
            }
        }
        None
    }

    /// A translucent panel: its pixels in an upload buffer and the texture
    /// they go to.
    fn prepare_over(host: &crate::host::Host, picture: &Picture, alpha: &[u8], inset: u32) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * 4).next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode_over(picture, alpha, data, pitch as usize) };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(picture.width),
            Height: picture.height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        let mut texture: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation; the result is ours.
        let made = unsafe {
            host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut texture)
        };
        if let Err(e) = made {
            tracing::warn!(error = %e, "overlay: no texture for a translucent panel");
            return None;
        }
        let texture = texture?;
        crate::hostmem::committed(crate::hostmem::Pool::Upload, &heap, &texture);
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        Some(Prepared { buffer, footprint, inset, over: Some(Over { texture, copies: Arc::default() }) })
    }

    fn prepare(
        host: &crate::host::Host,
        picture: &Picture,
        output: Output,
        texel: Texel,
        inset: u32,
    ) -> Option<Prepared> {
        if let Some(alpha) = &picture.alpha {
            return prepare_over(host, picture, alpha, inset);
        }
        let pitch = (u64::from(picture.width) * texel.bytes() as u64)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: output.format,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode_with_white(picture, texel, data, pitch as usize, output.pq_white) };
        Some(Prepared { buffer, footprint, inset, over: None })
    }

    pub(super) fn prepare_corner(panel: &Scene, output: Output) -> Option<Prepared> {
        let host = crate::host::host()?;
        let format = output.format;
        let s = corner_scale(panel, output)?;
        prepare(host, &scene::raster(panel, s, see_through(output)), output, texel(format)?, px(CORNER_INSET, s))
    }

    fn see_through(output: Output) -> Option<u32> {
        (output.opacity < 100).then_some(output.opacity)
    }

    /// The menu's drawing, on a thread of its own: opening it or moving in it
    /// does not hold the picture back.
    #[derive(Default)]
    struct MenuWork {
        /// What the presents ask for.
        output: Option<Output>,
        /// The menu changed, or is asked for another output.
        stale: bool,
        panel: Option<Prepared>,
    }

    static MENU: Mutex<MenuWork> = Mutex::new(MenuWork { output: None, stale: false, panel: None });
    static MENU_WAKE: Condvar = Condvar::new();

    fn menu() -> MutexGuard<'static, MenuWork> {
        MENU.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn menu_thread() -> bool {
        static THREAD: OnceLock<bool> = OnceLock::new();
        *THREAD.get_or_init(|| match std::thread::Builder::new().name("suspect-menu".into()).spawn(draw_menus) {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "settings menu: no thread to draw it, it is drawn at the present");
                false
            }
        })
    }

    /// Another menu is to be drawn.
    pub(super) fn menu_changed() {
        menu().stale = true;
        MENU_WAKE.notify_one();
    }

    /// The menu closed: its picture goes.
    pub(super) fn menu_gone() {
        let before = menu().panel.take();
        drop(before);
    }

    fn draw_menus() {
        loop {
            let output = {
                let mut work = menu();
                loop {
                    if work.stale
                        && let Some(output) = work.output
                    {
                        work.stale = false;
                        break output;
                    }
                    work = MENU_WAKE.wait(work).unwrap_or_else(|e| e.into_inner());
                }
            };
            let made = std::panic::catch_unwind(|| {
                let (_, panel) = changed_panel(Place::Middle, 0)?;
                prepare_menu(crate::host::host()?, &panel, output)
            });
            let ready = made.unwrap_or_else(|_| {
                tracing::warn!("settings menu: drawing it panicked");
                None
            });
            let mut work = menu();
            // A newer one is drawn next; until then this one shows.
            let shown = SLOTS[Place::Middle as usize].shown.load(Ordering::Acquire);
            let before = if shown && work.output == Some(output) { std::mem::replace(&mut work.panel, ready) } else { ready };
            drop(work);
            drop(before);
        }
    }

    fn prepare_menu(host: &crate::host::Host, panel: &Scene, output: Output) -> Option<Prepared> {
        let s = scene::middle_scale(panel, output.width, output.height);
        prepare(host, &scene::raster(panel, s, see_through(output)), output, texel(output.format)?, 0)
    }

    /// The menu as its thread last drew it for `output`.
    fn menu_drawn(output: Output) -> Option<Prepared> {
        let mut work = menu();
        if work.output == Some(output) {
            return work.panel.clone();
        }
        (work.output, work.stale) = (Some(output), true);
        let before = work.panel.take();
        drop(work);
        MENU_WAKE.notify_one();
        drop(before);
        None
    }

    /// Records into `list` the copies of the panels shown into `back` (in
    /// the copy-destination state, `width` x `height` of `format`), drawing
    /// a panel first if it changed. Returns the buffers copied from, which
    /// the caller keeps until the list has run; `None` if nothing was
    /// recorded.
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Option<Vec<ID3D12Resource>> {
        let texel = texel(format)?;
        // All visible panels share one snapshot, even during a live adjustment.
        let hdr_white = crate::hdr::hdr_active().then(crate::hdr::paper_white);
        let buffers: Vec<ID3D12Resource> = PLACES
            .iter()
            .filter(|&&place| SLOTS[place as usize].shown.load(Ordering::Acquire))
            .filter_map(|&place| {
                let output = Output::new(place, width, height, format, hdr_white);
                let recorded = record_one(host, list, back, output, texel, place);
                // Nothing drawn at the top (not ready, or too large): nothing for the monitor
                // at the top centre to stay below.
                if place == Place::Top && recorded.is_none() {
                    super::TOP_BELOW.store(0, Ordering::Relaxed);
                }
                recorded
            })
            .flatten()
            .collect();
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        output: Output,
        texel: Texel,
        place: Place,
    ) -> Option<Vec<ID3D12Resource>> {
        let Output { width, height, .. } = output;
        if place == Place::Corner {
            return record_prepared(host, list, back, output, place, &perf::drawn(output)?);
        }
        if place == Place::Middle && menu_thread() {
            return record_prepared(host, list, back, output, place, &menu_drawn(output)?);
        }
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn { output, panel: None, number: 0 });
        if let Some((number, panel)) = changed_panel(place, d.number) {
            // An unrenderable replacement must not freeze the old panel.
            // Keep retrying transient upload failures on the next present.
            d.panel = None;
            // The menu and the loading card are sized by the output; the
            // top's by the desktop's text size too.
            let centred = place == Place::Middle || super::TOP_CENTRED.load(Ordering::Relaxed);
            let (s, inset) = if centred {
                (scene::middle_scale(&panel, width, height), 0)
            } else {
                let s = corner_scale(&panel, output)?;
                (s, px(CORNER_INSET, s))
            };
            let picture = scene::raster(&panel, s, see_through(output));
            d.panel = Some(prepare(host, &picture, output, texel, inset)?);
            d.number = number;
        }
        record_prepared(host, list, back, output, place, d.panel.as_ref()?)
    }

    /// The copy (or, translucent, the draw) of a prepared panel into `back`,
    /// a copy destination before and after; what the list reads is returned.
    fn record_prepared(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        output: Output,
        place: Place,
        panel: &Prepared,
    ) -> Option<Vec<ID3D12Resource>> {
        let Output { width, height, format, .. } = output;
        let Prepared { buffer, footprint, inset, over } = panel;
        let inset = *inset;
        let f = footprint.Footprint;
        if f.Width + inset > width || f.Height + inset > height {
            return None;
        }
        let (x, y) = match place {
            Place::Middle => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner => super::monitor_at(perf::look().corner, width, height, f.Width, f.Height, inset, super::top_below()),
            Place::Top if super::TOP_CENTRED.load(Ordering::Relaxed) => {
                super::TOP_BELOW.store(0, Ordering::Relaxed);
                ((width - f.Width) / 2, (height - f.Height) / 2)
            }
            Place::Top => {
                // What the monitor at the top centre stays below from the next present on.
                super::TOP_BELOW.store(inset + f.Height, Ordering::Relaxed);
                ((width - f.Width) / 2, inset)
            }
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let whole = |resource: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        if let Some(Over { texture, copies }) = over {
            use crate::host::transition;
            // SAFETY: an open list of the layer's own; the texture is in the
            // common state as each list begins and is promoted by its use;
            // the back buffer is a copy destination and left as one.
            unsafe {
                if copies.load(Ordering::Relaxed) < COPIES {
                    copies.fetch_add(1, Ordering::Relaxed);
                    list.CopyTextureRegion(&whole(texture), 0, 0, 0, &from, None);
                    list.ResourceBarrier(&[transition(texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)]);
                }
                list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                let target = host.rtv(0, Some(back), None);
                let size = [f.Width, f.Height];
                crate::planes::record_at(host, list, target, [x, y], size, format, texture, DXGI_FORMAT_R8G8B8A8_UNORM, true);
                list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            return Some(vec![buffer.clone(), texture.clone()]);
        }
        // SAFETY: an open list; the back buffer is a copy destination and
        // holds the footprint at (x, y); the caller keeps the buffer until
        // the list has run.
        unsafe { list.CopyTextureRegion(&whole(back), x, y, 0, &from, None) };
        Some(vec![buffer.clone()])
    }

    #[cfg(test)]
    mod panel_scale_tests {
        use super::super::{ask_panel_scale, panel_scale};
        use super::*;

        #[test]
        fn panel_scale_preserves_default_rounding_and_accounts_for_desktop_scale() {
            for (percent, expected) in [(75, 0.5625), (100, 0.75), (125, 0.9375), (150, 1.125), (200, 1.5)] {
                assert_eq!(scale_for(96, 1080, 1080, percent), expected);
            }
            assert_eq!(scale_for(120, 1080, 1080, 100), 1.0);
            assert_eq!(scale_for(144, 2160, 2160, 200), 2.25);
            assert_eq!(scale_for(144, 2160, 1080, 200), 1.125);
            assert_eq!(scale_for(96, 2160, 720, 75), 0.5);
            assert_eq!(scale_for(96, 0, 720, 100), 0.75);
        }

        #[test]
        fn only_f9_uploads_are_invalidated_by_a_panel_scale_change() {
            let output = |place| Output::new(place, 1920, 1080, DXGI_FORMAT_R8G8B8A8_UNORM, None);
            let original = PLACES.map(output);
            assert_eq!(panel_scale(), 100);
            for (asked, kept) in [(50, 75), (75, 75), (125, 125), (200, 200), (900, 200), (100, 100)] {
                ask_panel_scale(asked);
                let [menu, corner, banner] = PLACES.map(output);
                assert_eq!(corner.panel_percent, Some(kept));
                assert_eq!(corner == original[1], kept == 100);
                assert_eq!(menu, original[0]);
                assert_eq!(banner, original[2]);
            }
        }

        #[test]
        fn sdr_ten_bit_overlay_uses_display_values_without_a_pq_snapshot() {
            let picture = Picture { width: 1, height: 1, pixels: vec![[255, 128, 0]], alpha: None };
            let mut word = 0u32;
            // SAFETY: one writable R10G10B10A2 texel.
            unsafe { encode_with_white(&picture, Texel::Rgb10a2, std::ptr::from_mut(&mut word).cast(), 4, None) };
            assert_eq!(word, 1023 | (513 << 10) | (3 << 30));
        }

        #[test]
        fn paper_white_rekeys_the_opaque_hdr10_panels_only() {
            for place in PLACES {
                let output = |format, white| Output::new(place, 1920, 1080, format, white);
                let hdr = |white| output(DXGI_FORMAT_R10G10B10A2_UNORM, white);
                let old = hdr(Some(150.0));
                let new = hdr(Some(203.0));
                // A translucent panel is blended by the planes at the live
                // paper white: nothing to redraw when it changes.
                if old.opacity < 100 {
                    assert_eq!(old, new);
                    assert_eq!(old.pq_white, None);
                    continue;
                }
                assert_ne!(old, new);
                assert_eq!(old.pq_white, Some(150.0f32.to_bits()));
                assert_eq!(new.pq_white, Some(203.0f32.to_bits()));
                assert_eq!(hdr(None).pq_white, None);
                for format in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT] {
                    assert_eq!(output(format, Some(203.0)).pq_white, None);
                }
            }
        }

        #[test]
        fn delayed_corner_upload_uses_the_captured_white() {
            let picture = Picture { width: 1, height: 1, pixels: vec![[255; 3]], alpha: None };
            let snapshot = |white: Option<f32>| Output {
                width: 1920,
                height: 1080,
                format: DXGI_FORMAT_R10G10B10A2_UNORM,
                panel_percent: Some(100),
                opacity: 100,
                pq_white: white.map(f32::to_bits),
            };
            let old = snapshot(Some(150.0));
            let new = snapshot(Some(203.0));
            assert!(old.only_white_changed(new));
            assert!(!old.only_white_changed(snapshot(None)));
            assert!(!old.only_white_changed(Output { width: 1280, ..new }));
            assert!(!old.only_white_changed(Output { panel_percent: None, ..new }));
            let pixel = |output: Output| {
                let mut word = 0u32;
                // SAFETY: the single pixel occupies the entire four-byte destination.
                unsafe { encode_with_white(&picture, Texel::Rgb10a2, std::ptr::from_mut(&mut word).cast(), 4, output.pq_white) };
                word
            };
            assert_eq!(pixel(new), crate::hdr::pq_word([255; 3], 203.0));
            assert_eq!(pixel(old), crate::hdr::pq_word([255; 3], 150.0));
            assert_eq!(pixel(snapshot(None)), u32::MAX);
        }

        #[test]
        fn large_panels_fit_both_axes_down_to_the_smallest_scale() {
            let panel = Scene::new(384.0, 904.0);
            let fit = |width, height, dpi, panel_percent| {
                let output = Output { width, height, format: DXGI_FORMAT_R8G8B8A8_UNORM, panel_percent, opacity: 100, pq_white: None };
                fit_corner(&panel, output, dpi, height)
            };
            for scale in [0.5, 0.5625, 0.75, 0.9375, 1.125, 1.5] {
                let width = px(384 + 2 * CORNER_INSET, scale);
                let height = px(904 + 2 * CORNER_INSET, scale);
                assert_eq!(fit(width, 2160, 96, Some(200)), Some(scale));
                assert_eq!(fit(3840, height, 96, Some(200)), Some(scale));
            }
            // Even 75% at 200% desktop DPI would exceed a 720p output.
            for percent in [75, 100, 200] {
                let s = fit(1280, 720, 192, Some(percent)).unwrap();
                let picture = scene::raster(&panel, s, None);
                assert_eq!(s, 0.75);
                assert!(picture.width + 2 * px(CORNER_INSET, s) <= 1280);
                assert!(picture.height + 2 * px(CORNER_INSET, s) <= 720);
            }
            assert!(fit(1280, 720, 192, None).is_none());
            assert!(fit(640, 360, 96, Some(200)).is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The monitor in each of its places, on a 720p and a 4K output: the corners as always, the
    /// top centre below the progress at the top (`below`: its inset and height) while that shows,
    /// and at the top itself where it would not fit below.
    #[test]
    fn the_monitor_sits_in_its_corner_or_below_the_progress_at_the_top_centre() {
        // Compact monitor and the progress banner (460 x 52) at 0.75 and 1.5, and their insets.
        for (width, height, w, h, inset, below) in [(1280u32, 720u32, 324u32, 75u32, 12u32, 51u32), (3840, 2160, 648, 150, 24, 102)] {
            for below in [0, below] {
                let at = |corner| monitor_at(corner, width, height, w, h, inset, below);
                assert_eq!(at(0), (inset, inset), "{width}x{height}");
                assert_eq!(at(1), (width - w - inset, inset));
                assert_eq!(at(2), (inset, height - h - inset));
                assert_eq!(at(3), (width - w - inset, height - h - inset));
                let (x, y) = at(perf::TOP_CENTRE);
                assert_eq!((x, y), ((width - w) / 2, inset + below), "{width}x{height} below {below}");
                assert_eq!(x + w + x, width, "as far from both sides");
                // One inset clear of the progress, which ends `below` pixels down.
                assert!(below == 0 || y == below + inset);
            }
            // A panel too tall to go below it goes up to the top (over the progress) rather
            // than past the bottom edge; one that just fits stays below.
            let room = height - 2 * inset - below;
            assert_eq!(monitor_at(4, width, height, w, room, inset, below).1, inset + below);
            assert_eq!(monitor_at(4, width, height, w, room + 1, inset, below).1, inset);
        }
        // An odd width is centred to the pixel on the left.
        assert_eq!(monitor_at(perf::TOP_CENTRE, 1281, 720, 324, 75, 12, 0), (478, 12));
    }

    #[test]
    fn the_monitor_place_past_the_last_is_the_top_centre() {
        let before = perf::look().corner;
        perf::ask_corner(9);
        assert_eq!(perf::look().corner, perf::TOP_CENTRE);
        perf::ask_corner(3);
        assert_eq!(perf::look().corner, 3);
        perf::ask_corner(before);
    }

    #[test]
    fn scene_points_follow_the_centred_scaled_panel() {
        let scene = Scene::new(1240.0, 800.0);
        for (width, height) in [(1280u32, 720u32), (1920, 1080), (3840, 2160), (3440, 1440)] {
            let s = scene::middle_scale(&scene, width, height);
            let origin = [(width - (scene.width * s).round() as u32) / 2, (height - (scene.height * s).round() as u32) / 2];
            let cursor = [(origin[0] as f32 + 100.0 * s) / width as f32, (origin[1] as f32 + 50.0 * s) / height as f32];
            let [x, y] = point_on(&scene, (width, height), cursor).unwrap();
            assert!((x - 100.0).abs() < 0.01 && (y - 50.0).abs() < 0.01, "{width}x{height}: {x} {y}");
        }
    }
}
