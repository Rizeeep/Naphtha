//! The start picture on the card (D3D12): a thread draws it for the output's
//! size and format, a present copies what is ready and looks at what the
//! title presented under it.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::super::{Picture, Texel, encode};
use super::{Layout, Spot, Stage, bar_part, end, layout, lines, stage, up};

/// The output the picture is drawn for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Output {
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    /// The same ten-bit format carries SDR and HDR10.
    hdr: bool,
}

/// A picture in an upload buffer, laid out as a texture.
#[derive(Clone)]
struct Uploaded {
    buffer: ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

/// What a present copies.
struct Ready {
    output: Output,
    at: Layout,
    /// The whole picture, in the card's memory once `upload` has been copied.
    base: ID3D12Resource,
    /// Copied into `base` by the first presents (more than one: a list may
    /// not have been sent), then let go.
    upload: Option<(Uploaded, u8)>,
    bar: Uploaded,
    /// The status lines, and what they say.
    line: Option<((String, Option<String>), Uploaded)>,
}

/// Some rows of a picture the title presented, on their way to the processor.
struct Probe {
    buffer: ID3D12Resource,
    /// The buffer mapped (an address, for the thread).
    data: usize,
    output: Output,
    pitch: usize,
    rows: usize,
    /// Its last word reads this once the card has copied the rows.
    stamp: u32,
    since: Instant,
}

struct Work {
    started: Option<Instant>,
    thread: bool,
    /// The output of the last present, and the lines wanted for it.
    wanted: Option<(Output, (String, Option<String>))>,
    ready: Option<Ready>,
    flying: Option<Probe>,
    landed: Option<Probe>,
    /// A probe's buffer to use again.
    spare: Option<Probe>,
    stamps: u32,
    /// Probes in a row that saw something.
    seen: u32,
    presents: u64,
}

static WORK: Mutex<Work> = Mutex::new(Work {
    started: None,
    thread: false,
    wanted: None,
    ready: None,
    flying: None,
    landed: None,
    spare: None,
    stamps: 0,
    seen: 0,
    presents: 0,
});
static WAKE: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, Work> {
    WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Lets everything go; what lists still read is kept by those who sent them
/// ([`record`]). Returns the presents the picture was up for.
pub(super) fn release() -> u64 {
    let (held, presents) = {
        let mut work = lock();
        ((work.ready.take(), work.flying.take(), work.landed.take(), work.spare.take()), work.presents)
    };
    drop(held);
    WAKE.notify_all();
    presents
}

/// One in this many presents is looked at, one row in this many of a
/// 135th of the height.
const PROBE_EVERY: u64 = 2;
const PROBE_ROWS: u32 = 135;
/// A sent list that has not run by now never will (it was not sent).
const PROBE_LOST: Duration = Duration::from_secs(20);

/// Records into `list` the look at what the title presented (`back`, a copy
/// destination, left as one) and the copies of the start picture over it.
/// What the list uses is added to `held`, for the caller to keep until it has run.
pub(in crate::overlay) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    texel: Texel,
    (width, height): (u32, u32),
    held: &mut Vec<ID3D12Resource>,
) {
    let output = Output { width, height, format, hdr: crate::hdr::hdr_active() };
    let now = Instant::now();
    let stage = *stage();
    let mut work = lock();
    // [`release`] came first: nothing may be made again.
    if !up() {
        return;
    }
    if !work.thread {
        let spawned = std::thread::Builder::new().name("bogdy-start-picture".into()).spawn(run);
        if let Err(error) = spawned {
            drop(work);
            tracing::warn!(%error, "start picture: no thread to draw it");
            end("it could not be drawn");
            return;
        }
        work.thread = true;
    }
    work.presents += 1;
    if work.flying.as_ref().is_some_and(|p| landed(p)) {
        work.landed = work.flying.take();
        WAKE.notify_one();
    } else if work.flying.as_ref().is_some_and(|p| p.since.elapsed() > PROBE_LOST) {
        work.flying = None;
    }
    if work.presents.is_multiple_of(PROBE_EVERY) && work.flying.is_none() && work.landed.is_none() {
        match probe(host, list, back, output, texel, &mut work) {
            Some(sent) => {
                held.push(sent.buffer.clone());
                work.flying = Some(sent);
            }
            // Without it nobody would say when to stop.
            None => {
                drop(work);
                end("what the title presents could not be looked at");
                return;
            }
        }
    }
    let text = lines(stage);
    if work.wanted.as_ref().is_none_or(|w| (w.0, &w.1) != (output, &text)) {
        work.wanted = Some((output, text));
        WAKE.notify_one();
    }
    let started = *work.started.get_or_insert(now);
    let Some(ready) = work.ready.as_mut().filter(|r| r.output == output) else { return };
    draw(list, back, ready, stage, started.elapsed().as_secs_f32(), held);
}

fn landed(probe: &Probe) -> bool {
    // SAFETY: the mapped buffer's last word, aligned, written by the card.
    unsafe { ((probe.data + probe.pitch * probe.rows) as *const u32).read_volatile() == probe.stamp }
}

fn transition(of: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(of) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn whole(of: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(of) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

fn placed(buffer: &ID3D12Resource, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
    }
}

fn box_of(left: u32, top: u32, right: u32, bottom: u32) -> D3D12_BOX {
    D3D12_BOX { left, top, front: 0, right, bottom, back: 1 }
}

fn draw(
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    ready: &mut Ready,
    stage: Stage,
    seconds: f32,
    held: &mut Vec<ID3D12Resource>,
) {
    let to = whole(back);
    // SAFETY: an open list; `back` is a copy destination of the size and
    // format everything here was made for. `base` allows simultaneous access:
    // it is in the common state at every list's start, whatever became of the
    // list before, and takes the state of its first use. Every resource goes
    // into `held`.
    unsafe {
        if let Some((from, times)) = &mut ready.upload {
            list.CopyTextureRegion(&whole(&ready.base), 0, 0, 0, &placed(&from.buffer, from.footprint), None);
            list.ResourceBarrier(&[transition(&ready.base, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            held.push(from.buffer.clone());
            *times -= 1;
            if *times == 0 {
                ready.upload = None;
            }
        }
        list.CopyTextureRegion(&to, 0, 0, 0, &whole(&ready.base), None);
        held.push(ready.base.clone());
        let Spot { x, y, w, h } = ready.at.bar;
        let bar = placed(&ready.bar.buffer, ready.bar.footprint);
        list.CopyTextureRegion(&to, x, y, 0, &bar, Some(&box_of(0, 0, w, h)));
        let (from, until) = bar_part(stage, seconds);
        let (from, until) = ((from * w as f32).round() as u32, (until * w as f32).round() as u32);
        if from < until.min(w) {
            list.CopyTextureRegion(&to, x + from, y, 0, &bar, Some(&box_of(from, h, until.min(w), 2 * h)));
        }
        held.push(ready.bar.buffer.clone());
        if let Some((_, line)) = &ready.line {
            list.CopyTextureRegion(&to, ready.at.line.x, ready.at.line.y, 0, &placed(&line.buffer, line.footprint), None);
            held.push(line.buffer.clone());
        }
    }
}

/// Copies [`PROBE_ROWS`] rows of `back` into a buffer the processor reads.
fn probe(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    output: Output,
    texel: Texel,
    work: &mut Work,
) -> Option<Probe> {
    let list2 = list.cast::<ID3D12GraphicsCommandList2>().ok()?;
    let rows = PROBE_ROWS.min(output.height);
    // Each row is a texture of its own in the buffer: 512 bytes aligned.
    let pitch = (output.width as usize * texel.bytes()).next_multiple_of(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as usize);
    let mut probe = match work.spare.take().filter(|p| p.output == output) {
        Some(probe) => probe,
        None => {
            let (buffer, data) = readback(host, (pitch * rows as usize + 4) as u64)?;
            Probe { buffer, data, output, pitch, rows: rows as usize, stamp: 0, since: Instant::now() }
        }
    };
    work.stamps = work.stamps.wrapping_add(1).max(1);
    (probe.stamp, probe.since) = (work.stamps, Instant::now());
    // SAFETY: an open list; `back` is a copy destination and is left as one;
    // the buffer holds every row and the word after them, and is kept by the
    // caller until the list has run.
    unsafe {
        list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        let from = whole(back);
        for row in 0..rows {
            let y = (row * 2 + 1) * output.height / (rows * 2);
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: u64::from(row) * pitch as u64,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: output.format,
                    Width: output.width,
                    Height: 1,
                    Depth: 1,
                    RowPitch: pitch as u32,
                },
            };
            list.CopyTextureRegion(&placed(&probe.buffer, footprint), 0, 0, 0, &from, Some(&box_of(0, y, output.width, y + 1)));
        }
        list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
        // Written behind everything the list has done before it.
        let stamp = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER {
            Dest: probe.buffer.GetGPUVirtualAddress() + (pitch * rows as usize) as u64,
            Value: probe.stamp,
        };
        let mode = D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT;
        list2.WriteBufferImmediate(1, &stamp, Some(&mode));
    }
    Some(probe)
}

fn committed(
    host: &crate::host::Host,
    kind: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a resource.
    unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }
        .inspect_err(|error| tracing::warn!(%error, "start picture: memory for it could not be had"))
        .ok()?;
    made
}

fn readback(host: &crate::host::Host, size: u64) -> Option<(ID3D12Resource, usize)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let buffer = committed(host, D3D12_HEAP_TYPE_READBACK, &desc, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let mut data = std::ptr::null_mut();
    // SAFETY: a new read-back buffer, mapped whole for its lifetime.
    unsafe { buffer.Map(0, None, Some(&mut data)) }.ok()?;
    Some((buffer, data as usize))
}

fn upload(host: &crate::host::Host, picture: &Picture, format: DXGI_FORMAT, texel: Texel) -> Option<Uploaded> {
    let pitch = (picture.width as usize * texel.bytes()).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT as usize);
    let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, (pitch * picture.height as usize) as u64)?;
    // SAFETY: the new mapped buffer holds `pitch` bytes for each row.
    unsafe { encode(picture, texel, data, pitch) };
    let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: 0,
        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
            Format: format,
            Width: picture.width,
            Height: picture.height,
            Depth: 1,
            RowPitch: pitch as u32,
        },
    };
    Some(Uploaded { buffer, footprint })
}

fn make(host: &crate::host::Host, output: Output, texel: Texel) -> Option<Ready> {
    let Output { width, height, format, .. } = output;
    let at = layout(width, height);
    let picture = super::base(width, height).filter(|p| (p.width, p.height) == (width, height))?;
    let from = upload(host, &picture, format, texel)?;
    drop(picture);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
        ..Default::default()
    };
    let base = committed(host, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COMMON)?;
    let bar = upload(host, &super::bar(&at), format, texel)?;
    Some(Ready { output, at, base, upload: Some((from, 4)), bar, line: None })
}

/// The thread: draws what is wanted and looks at the probes, until the start
/// picture is over.
fn run() {
    let done = std::panic::catch_unwind(work);
    match done {
        Ok(None) => {}
        Ok(Some(why)) => end(why),
        Err(_) => end("drawing it panicked"),
    }
}

/// `None` once it is over; else why it cannot go on.
fn work() -> Option<&'static str> {
    loop {
        let (wanted, probe, anew) = {
            let mut work = lock();
            loop {
                if !up() {
                    return None;
                }
                let anew = work.wanted.as_ref().is_some_and(|w| work.ready.as_ref().is_none_or(|r| r.output != w.0));
                let other = work
                    .wanted
                    .as_ref()
                    .is_some_and(|w| work.ready.as_ref().is_none_or(|r| r.line.as_ref().is_none_or(|l| l.0 != w.1)));
                if work.landed.is_some() || anew || other {
                    let wanted = (anew || other).then(|| work.wanted.clone()).flatten();
                    break (wanted, work.landed.take(), anew);
                }
                work = WAKE.wait(work).unwrap_or_else(|e| e.into_inner());
            }
        };
        if let Some(probe) = probe {
            let texel = super::super::copy::texel(probe.output.format)?;
            // SAFETY: the mapped buffer's rows, which the card has written
            // ([`landed`]) and nothing writes until it is sent again.
            let bytes = unsafe { std::slice::from_raw_parts(probe.data as *const u8, probe.pitch * probe.rows) };
            let something = has_picture(bytes, probe.pitch, probe.output.width as usize, texel);
            let mut work = lock();
            work.seen = if something { work.seen + 1 } else { 0 };
            // Twice in a row: one odd picture is not a screen.
            if work.seen >= 2 {
                drop(work);
                end("the title's own first screen is there");
                return None;
            }
            if up() {
                work.spare = Some(probe);
            }
        }
        let Some((output, text)) = wanted else { continue };
        let Some(texel) = super::super::copy::texel(output.format) else { return Some("not for this format") };
        let Some(host) = crate::host::host() else { return Some("no device") };
        let made = if anew {
            let began = Instant::now();
            let Some(made) = make(host, output, texel) else { return Some("it could not be drawn") };
            tracing::info!(
                width = output.width,
                height = output.height,
                format = output.format.0,
                hdr = output.hdr,
                ms = began.elapsed().as_millis() as u64,
                "start picture: drawn"
            );
            Some(made)
        } else {
            None
        };
        let at = layout(output.width, output.height);
        let Some(line) = upload(host, &super::line(&at, &text), output.format, texel) else {
            return Some("its line could not be drawn");
        };
        let mut work = lock();
        if !up() {
            return None;
        }
        // Another size meanwhile: this one is not shown, the next is on its way.
        let old = made.and_then(|made| work.ready.replace(made));
        if let Some(ready) = work.ready.as_mut().filter(|r| r.output == output) {
            ready.line = Some((text, line));
        }
        drop(work);
        drop(old);
    }
}

/// Whether the rows hold anything but one flat colour, the first pixel's:
/// more than a few pixels off it by over about five steps of 255.
fn has_picture(rows: &[u8], pitch: usize, width: usize, texel: Texel) -> bool {
    const OFF: i32 = 20;
    const FEW: usize = 12;
    let size = texel.bytes();
    let Some(first) = rows.get(..size) else { return false };
    let ground = levels(first, texel);
    // A flat row is most of what there is: compared whole first.
    let mut off = 0;
    for row in rows.chunks_exact(pitch) {
        for pixel in row[..width * size].chunks_exact(size) {
            if pixel != first && levels(pixel, texel).iter().zip(&ground).any(|(a, b)| (a - b).abs() > OFF) {
                off += 1;
                if off > FEW {
                    return true;
                }
            }
        }
    }
    false
}

/// A pixel's three colours, 0 to 1023, as the screen steps them.
fn levels(pixel: &[u8], texel: Texel) -> [i32; 3] {
    match texel {
        Texel::Rgba8 | Texel::Bgra8 => std::array::from_fn(|i| i32::from(pixel[i]) * 4),
        Texel::Rgb10a2 => {
            let v = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            [0, 10, 20].map(|shift| (v >> shift & 0x3FF) as i32)
        }
        Texel::Rgba16f => std::array::from_fn(|i| {
            // Linear halves: positive ones up to 1, back to the sRGB steps.
            let v = u16::from_le_bytes([pixel[2 * i], pixel[2 * i + 1]]);
            if v & 0x8000 != 0 || v < 0x400 {
                return 0;
            }
            let linear = f32::from_bits((u32::from(v) << 13) + (112 << 23)).min(1.0);
            let shown = if linear <= 0.003_130_8 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 };
            (shown * 1023.0).round() as i32
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's bytes as the back buffer has them, rows `pitch` apart.
    fn bytes(picture: &Picture, texel: Texel) -> (Vec<u8>, usize) {
        let pitch = (picture.width as usize * texel.bytes()).next_multiple_of(512);
        let mut out = vec![0u8; pitch * picture.height as usize];
        // SAFETY: `out` holds every row.
        unsafe { encode(picture, texel, out.as_mut_ptr(), pitch) };
        (out, pitch)
    }

    #[test]
    fn a_flat_picture_is_none_and_the_titles_prompts_are_one() {
        for texel in [Texel::Rgba8, Texel::Bgra8, Texel::Rgb10a2, Texel::Rgba16f] {
            let seen = |picture: &Picture| {
                let (rows, pitch) = bytes(picture, texel);
                has_picture(&rows, pitch, picture.width as usize, texel)
            };
            for ground in [[0, 0, 0], [32, 32, 44], [255, 255, 255]] {
                let mut picture = Picture { width: 1920, height: 135, pixels: vec![ground; 1920 * 135] };
                assert!(!seen(&picture), "{texel:?} {ground:?}");
                // A dither of one step is still flat.
                for (i, p) in picture.pixels.iter_mut().enumerate() {
                    p[i % 3] = p[i % 3].saturating_add((i % 2) as u8);
                }
                assert!(!seen(&picture), "{texel:?} {ground:?} dithered");
            }
            // The title's first screen: its prompts are 2% of the height, low
            // on the right; a fifth of their pixels are lit.
            let mut picture = Picture { width: 1920, height: 135, pixels: vec![[32, 32, 44]; 1920 * 135] };
            for y in 127..130 {
                for x in (1512..1880).step_by(5) {
                    picture.pixels[y * 1920 + x] = [250, 250, 250];
                }
            }
            assert!(seen(&picture), "{texel:?}");
        }
    }

    #[test]
    fn a_dark_picture_that_fades_in_is_seen_early() {
        let mut picture = Picture { width: 640, height: 135, pixels: vec![[0, 0, 0]; 640 * 135] };
        for p in picture.pixels.iter_mut().skip(640 * 60).take(3000) {
            *p = [20, 20, 20];
        }
        for texel in [Texel::Rgba8, Texel::Rgb10a2, Texel::Rgba16f] {
            let (rows, pitch) = bytes(&picture, texel);
            assert!(has_picture(&rows, pitch, 640, texel), "{texel:?}");
        }
    }

    /// The whole way on a real card: the title presents a flat picture, the
    /// start picture covers it texel for texel, the title's prompts end it,
    /// and what the title presents after that is left alone.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn on_a_card_it_covers_the_flat_picture_and_leaves_with_the_first_prompt() {
        let host = crate::host::host().expect("a D3D12 device");
        for (width, height, format) in [
            (1920, 1080, DXGI_FORMAT_R10G10B10A2_UNORM),
            (2490, 1371, DXGI_FORMAT_R8G8B8A8_UNORM),
            (3440, 1440, DXGI_FORMAT_R16G16B16A16_FLOAT),
        ] {
            let texel = super::super::super::copy::texel(format).unwrap();
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            let back = committed(host, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COPY_DEST).unwrap();
            let pitch = (width as usize * texel.bytes()).next_multiple_of(256);
            let (seen, data) = readback(host, (pitch * height as usize) as u64).unwrap();
            let mut title = Picture { width, height, pixels: vec![[32, 32, 44]; (width * height) as usize] };
            let flat = upload(host, &title, format, texel).unwrap();
            for y in height - 60..height - 30 {
                for x in width - 300..width - 40 {
                    title.pixels[(y * width + x) as usize] = [250, 250, 250];
                }
            }
            let prompts = upload(host, &title, format, texel).unwrap();
            let list = host.new_list().unwrap();
            let mut first = true;
            // One present: the title's picture, ours over it, and all of it read back.
            let mut present = |shown: &Uploaded, look: bool| {
                if !std::mem::take(&mut first) {
                    list.reset();
                }
                list.note_gpu_work();
                let mut held = Vec::new();
                // SAFETY: an open list and resources that outlive its run, which `execute` waits for.
                unsafe {
                    list.list.CopyTextureRegion(&whole(&back), 0, 0, 0, &placed(&shown.buffer, shown.footprint), None);
                    if up() {
                        record(host, &list.list, &back, format, texel, (width, height), &mut held);
                    }
                    if look {
                        list.list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                        list.list.CopyTextureRegion(&placed(&seen, flat.footprint), 0, 0, 0, &whole(&back), None);
                        list.list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
                    }
                }
                list.close();
                host.execute(&[&list]);
                std::thread::sleep(Duration::from_millis(8));
                held.len()
            };
            let is = |picture: &Picture| {
                let mut wanted = vec![0u8; pitch * height as usize];
                // SAFETY: `wanted` holds every row; the read-back buffer too, and the card is done with it.
                let got = unsafe {
                    encode(picture, texel, wanted.as_mut_ptr(), pitch);
                    std::slice::from_raw_parts(data as *const u8, wanted.len())
                };
                let row = width as usize * texel.bytes();
                let off = |y: &usize| wanted[y * pitch..][..row] != got[y * pitch..][..row];
                let rows: Vec<usize> = (0..height as usize).filter(off).collect();
                if let Some(y) = rows.first() {
                    let x = (0..row).find(|x| wanted[y * pitch + x] != got[y * pitch + x]).unwrap() / texel.bytes();
                    let at = y * pitch + x * texel.bytes();
                    println!("first off at {x},{y}: {:x?}, not {:x?}", &got[at..at + texel.bytes()], &wanted[at..at + texel.bytes()]);
                }
                rows.len()
            };
            // A bar that stands still: the comparison needs no clock.
            let still = Stage::Shaders { count: Some((94_147, 94_148)), low: None };
            *stage() = still;
            lock().thread = false;
            super::super::STATE.store(super::super::UP, std::sync::atomic::Ordering::Release);
            let began = Instant::now();
            // Drawn: the bar, the line and the picture are copied.
            while present(&flat, false) < 3 {
                assert!(up() && began.elapsed() < Duration::from_secs(60), "never drawn");
            }
            for _ in 0..12 {
                present(&flat, true);
            }
            assert!(up(), "a flat picture does not end it");
            let expected = super::super::tests::whole(width, height, still, 0.0);
            assert_eq!(is(&expected), 0, "rows that differ from the picture drawn for {width}x{height}");
            let mut late = 0;
            while up() {
                present(&prompts, false);
                late += 1;
                assert!(late < 60, "the title's prompts do not end it");
            }
            println!("{width}x{height}: over {late} presents after the title's first prompt");
            assert_eq!(present(&prompts, true), 0);
            assert_eq!(is(&title), 0, "the title's picture is its own again");
            let work = lock();
            assert!(work.ready.is_none() && work.flying.is_none() && work.landed.is_none() && work.spare.is_none());
            drop(work);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
