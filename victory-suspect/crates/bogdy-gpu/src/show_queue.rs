//! A queue of its own for the presents of the layer's FSR frame generation
//! (`SUSPECT_FG_SHOW_QUEUE`; off unless `1`). Ported code: see NOTICE.md.
//!
//! A swap chain's presents run in order on the queue it is made on. On the
//! graphics queue a picture of ours that the pacer presents on time still waits
//! there behind every list sent before its present: where the card is the
//! limit that is most of the title's next frame, so the title's own picture
//! reached the screen together with the next generated one, whatever the time
//! of the call. Here the swap chain is made on a second direct queue, of high
//! priority, which has nothing else to do: a picture is put into the window and
//! presented when its time has come, beside the next frame's rendering.
//!
//! - [`crate::dlssfg`]'s pictures are shown from this queue once the graphics
//!   queue has made them, each a step behind the last one shown ([`due`]).
//! - Only the queue a swap chain is made on may write its buffers: a list of
//!   another removes the device. A frame presented as it is (no generation, a
//!   menu, a saved frame) is drawn by the graphics queue as ever, into a texture
//!   that stands in for the buffer ([`stand_in`]); this queue waits for it,
//!   copies it and presents ([`present_behind`]).
//! - Only with the layer's own swap chain: never with Streamline's, Intel's or
//!   AMD's, which bring a queue and a pacing of their own.
//! - Decided where the swap chain is made, for as long as it lives: on this
//!   queue where FSR frame generation shown by the layer is asked for then
//!   ([`for_swap_chain`]). The swap chain is not made again when frame
//!   generation is turned off or on in the menu: with it off, each frame costs a
//!   copy of the window on this queue; turned on in a run that started without
//!   it, the pictures are shown from the graphics queue, as before.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_PRIORITY_HIGH, D3D12_FENCE_FLAG_NONE,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT, ID3D12CommandAllocator, ID3D12CommandQueue,
    ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::{HRESULT, Interface};

use crate::host::transition;

/// What stands in for the swap chain's buffers while it is on this queue, the
/// buffers' width, height and format, and `ran`'s value behind the last copy
/// of it into a buffer.
struct StandIn {
    texture: ID3D12Resource,
    key: (u64, u32, i32),
    copied: u64,
}

struct ShowQueue {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    /// Around every call on the queue and every present, from a buffer's index
    /// to its present ([`Turn`], [`present_behind`]): the title's presenting
    /// thread and the pacer's.
    calls: Mutex<()>,
    /// Signalled on the graphics queue, waited for on this one ([`present_behind`]).
    behind: ID3D12Fence,
    behind_sent: AtomicU64,
    /// Signalled on this one, for [`idle`] and the stand-in's copies.
    ran: ID3D12Fence,
    ran_sent: AtomicU64,
    /// The lists that copy the stand-in, each with the value of `ran` behind its last run.
    copies: Mutex<Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList, u64)>>,
    stand_in: Mutex<Option<StandIn>>,
}

// SAFETY: D3D12 objects are free-threaded; the lists are used under `copies`'s lock.
unsafe impl Send for ShowQueue {}
// SAFETY: as above.
unsafe impl Sync for ShowQueue {}

static QUEUE: OnceLock<Option<ShowQueue>> = OnceLock::new();

/// The queue the window's swap chain is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum On {
    /// Streamline's, Intel's or AMD's swap chain, theirs to present; or none yet.
    Another,
    Graphics,
    /// This one.
    Own,
}

static SWAP_CHAIN: AtomicU8 = AtomicU8::new(On::Another as u8);

/// `SUSPECT_FG_SHOW_QUEUE`, read once: on only with `1`, `on`, `true` or `yes`.
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| says(bogdy_core::switches::var("SUSPECT_FG_SHOW_QUEUE").as_deref()))
}

/// What a value of the switch says (unset or unknown: off, the default).
fn says(value: Option<&str>) -> bool {
    matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("1" | "on" | "true" | "yes"))
}

/// The swap chain could not be made on this queue: not asked for again in this run.
static GIVEN_UP: AtomicBool = AtomicBool::new(false);

/// Whether a swap chain made now goes on this queue: where the switch says so,
/// the swap chain is the layer's own (no Streamline, Intel or AMD swap chain)
/// and FSR frame generation shown by the layer is asked for. A pure rule.
fn goes_on_own(asked: bool, given_up: bool, plain_swap_chain: bool, fsr_shown_by_us: bool) -> bool {
    asked && !given_up && plain_swap_chain && fsr_shown_by_us
}

/// The swap chain could not be made on this queue; the caller makes it on the
/// graphics queue.
pub(crate) fn give_up(why: &windows::core::Error) {
    GIVEN_UP.store(true, Relaxed);
    tracing::warn!(
        error = %why,
        "frame generation: no swap chain on the presents' own queue (SUSPECT_FG_SHOW_QUEUE); they stay on the graphics queue"
    );
}

fn queue() -> Option<&'static ShowQueue> {
    QUEUE.get().and_then(Option::as_ref)
}

/// The queue to make the layer's own swap chain on, where this one is wanted
/// now (`plain_swap_chain`: no other's factory or swap chain stands in); none:
/// the graphics queue, as ever.
pub(crate) fn for_swap_chain(device: &ID3D12Device, plain_swap_chain: bool) -> Option<&'static ID3D12CommandQueue> {
    // (Nothing else is asked with the switch off.)
    if !asked() || !goes_on_own(true, GIVEN_UP.load(Relaxed), plain_swap_chain, crate::dlssfg::fsr_shown_by_us()) {
        return None;
    }
    let made = QUEUE.get_or_init(|| match make(device) {
        Ok(made) => Some(made),
        Err(e) => {
            tracing::warn!(
                error = %e,
                "frame generation: no queue of its own for the presents (SUSPECT_FG_SHOW_QUEUE); they stay on the graphics queue"
            );
            None
        }
    });
    made.as_ref().map(|s| &s.queue)
}

fn make(device: &ID3D12Device) -> windows::core::Result<ShowQueue> {
    // SAFETY: plain object creation. Above the graphics queue: its short lists
    // are not to wait for the long ones there.
    unsafe {
        Ok(ShowQueue {
            device: device.clone(),
            queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                ..Default::default()
            })?,
            calls: Mutex::new(()),
            behind: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
            behind_sent: AtomicU64::new(0),
            ran: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
            ran_sent: AtomicU64::new(0),
            copies: Mutex::new(Vec::new()),
            stand_in: Mutex::new(None),
        })
    }
}

/// A swap chain was made for the window, `on` that queue: said for each one
/// made, with the frame pacing switches as this run has them.
pub(crate) fn swap_chain_made(on: On) {
    SWAP_CHAIN.store(on as u8, Relaxed);
    tracing::info!(
        "frame pacing: SUSPECT_FG_SHOW_QUEUE={} SUSPECT_FG_SHOWN_METER={} {}; the window's swap chain is on {}",
        if asked() { "on" } else { "off" },
        if crate::dlssfg::shown_meter_said() { "on" } else { "off" },
        crate::reflex::switches_said(),
        match on {
            On::Own => "the presents' own queue, of high priority: FSR's pictures are shown from there",
            On::Graphics => "the graphics queue",
            On::Another => "a queue of the swap chain's own maker (Streamline, Intel or AMD)",
        }
    );
}

/// Whether the window's swap chain is on this queue.
#[inline]
pub(crate) fn presents() -> bool {
    SWAP_CHAIN.load(Relaxed) == On::Own as u8
}

/// The queue's timestamp ticks a second, where it was made.
pub(crate) fn timestamp_frequency() -> Option<u64> {
    // SAFETY: a live queue.
    queue().and_then(|s| unsafe { s.queue.GetTimestampFrequency() }.ok()).filter(|&hz| hz > 0)
}

/// The back buffers for a swap chain on this queue: one shown, one sent and one
/// drawn while the next is made; `asked` elsewhere.
pub(crate) fn buffers(asked: u32, own: bool) -> u32 {
    if own { asked.max(3) } else { asked }
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The texture the graphics queue draws a frame into in place of the swap
/// chain's buffer `back`, in the state a buffer rests in. Where its copy into a
/// buffer before has not run yet the graphics queue waits for it (`wait`) before
/// anything sent to it from here on, the caller's list included.
pub(crate) fn stand_in(
    back: &ID3D12Resource,
    wait: impl FnOnce(&ID3D12Fence, u64) -> windows::core::Result<()>,
) -> Option<ID3D12Resource> {
    let s = queue()?;
    // SAFETY: a live buffer.
    let mut desc = unsafe { back.GetDesc() };
    let key = (desc.Width, desc.Height, desc.Format.0);
    let before = held(&s.stand_in).as_ref().map(|held| (held.texture.clone(), held.key, held.copied));
    if let Some((texture, of, copied)) = before.as_ref()
        && *of == key
    {
        // SAFETY: our fence.
        if *copied > unsafe { s.ran.GetCompletedValue() } {
            wait(&s.ran, *copied).ok()?;
        }
        return Some(texture.clone());
    }
    if before.is_some() {
        // The copies of the one before have run (outside its lock: a present
        // takes it under the queue's).
        idle();
    }
    desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    desc.Alignment = 0;
    let texture = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_COMMON)?;
    *held(&s.stand_in) = Some(StandIn { texture: texture.clone(), key, copied: 0 });
    Some(texture)
}

/// A closed list that copies the stand-in into the current buffer of
/// `swap_chain`, to be behind `value`.
fn copy_list(s: &ShowQueue, swap_chain: &IDXGISwapChain3, value: u64) -> windows::core::Result<ID3D12GraphicsCommandList> {
    let unexpected = || windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED);
    let from = {
        let mut stand_in = held(&s.stand_in);
        let stand_in = stand_in.as_mut().ok_or_else(unexpected)?;
        stand_in.copied = value;
        stand_in.texture.clone()
    };
    let mut copies = held(&s.copies);
    // SAFETY: plain object creation; a list whose last run has finished; live
    // resources in the states they rest in, which they are left in.
    unsafe {
        let finished = s.ran.GetCompletedValue();
        let place = match copies.iter().position(|(_, _, sent)| *sent <= finished) {
            Some(place) => place,
            None => {
                let allocator: ID3D12CommandAllocator = s.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList =
                    s.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                copies.push((allocator, list, 0));
                copies.len() - 1
            }
        };
        let (allocator, list, sent) = &mut copies[place];
        let back = swap_chain.GetBuffer::<ID3D12Resource>(swap_chain.GetCurrentBackBufferIndex())?;
        allocator.Reset()?;
        list.Reset(&*allocator, None)?;
        list.ResourceBarrier(&[
            transition(&from, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE),
            transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.CopyResource(&back, &from);
        list.ResourceBarrier(&[
            transition(&from, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON),
            transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT),
        ]);
        list.Close()?;
        *sent = value;
        Ok(list.clone())
    }
}

/// Presents the frame the graphics queue drew into the stand-in: behind all that
/// queue was sent. `signal` signals a fence on it, behind the list that drew it.
/// (The graphics queue waits for this copy only before it writes the stand-in
/// again: [`stand_in`].)
pub(crate) fn present_behind(
    swap_chain: &IDXGISwapChain3,
    interval: u32,
    flags: DXGI_PRESENT,
    signal: impl FnOnce(&ID3D12Fence, u64) -> windows::core::Result<()>,
) -> HRESULT {
    let Some(s) = queue() else { return windows::Win32::Foundation::E_UNEXPECTED };
    let value = s.behind_sent.fetch_add(1, Relaxed) + 1;
    if let Err(e) = signal(&s.behind, value) {
        return e.code();
    }
    let _calls = held(&s.calls);
    // SAFETY: our queue and fences, and a live swap chain made on that queue.
    unsafe {
        if let Err(e) = s.queue.Wait(&s.behind, value) {
            return e.code();
        }
        let ran = s.ran_sent.fetch_add(1, Relaxed) + 1;
        let list = match copy_list(s, swap_chain, ran).and_then(|list| list.cast()) {
            Ok(list) => list,
            Err(e) => return e.code(),
        };
        // Not gated on residency: the list reads the stand-in alone, a texture
        // of ours never paged out.
        s.queue.ExecuteCommandLists(&[Some(list)]);
        if let Err(e) = s.queue.Signal(&s.ran, ran) {
            return e.code();
        }
        swap_chain.Present(interval, flags)
    }
}

/// One picture shown by this queue: its buffer found, written and presented,
/// with no present of another thread between. (One that came between would
/// have the two write the same buffer, and an old picture shown by the second.)
pub(crate) struct Turn {
    queue: &'static ID3D12CommandQueue,
    _calls: MutexGuard<'static, ()>,
}

/// Taken before the buffer's index is read, and held up to its present.
pub(crate) fn turn() -> Option<Turn> {
    let s = queue()?;
    Some(Turn { queue: &s.queue, _calls: held(&s.calls) })
}

impl Turn {
    /// Runs `list`, closed, once `made` has reached its value, and signals
    /// `fence` with `value` behind it.
    pub(crate) fn run(
        &self,
        list: &ID3D12GraphicsCommandList,
        made: (&ID3D12Fence, u64),
        fence: &ID3D12Fence,
        value: u64,
    ) -> windows::core::Result<()> {
        // SAFETY: a closed list, our queue and the caller's fences.
        unsafe {
            self.queue.Wait(made.0, made.1)?;
            // Not gated on residency: the list reads frame generation's pictures
            // and the panels', of ours, never paged out; a wait for the title's
            // textures would hold a picture back behind the streaming.
            self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            self.queue.Signal(fence, value)
        }
    }

    /// Presents the buffer the list wrote.
    pub(crate) fn present(self, swap_chain: &IDXGISwapChain3, interval: u32, flags: DXGI_PRESENT) -> HRESULT {
        // SAFETY: a live swap chain made on our queue.
        unsafe { swap_chain.Present(interval, flags) }
    }
}

/// Waits until the queue has run all it was sent, presents included (bounded:
/// a removed device's fence reads as done): before the swap chain's buffers are
/// made again, or it is let go.
pub(crate) fn idle() {
    let Some(s) = queue() else { return };
    let value = {
        let _calls = held(&s.calls);
        let value = s.ran_sent.fetch_add(1, Relaxed) + 1;
        // SAFETY: our queue and fence.
        if unsafe { s.queue.Signal(&s.ran, value) }.is_err() {
            return;
        }
        value
    };
    let until = Instant::now() + Duration::from_secs(2);
    // SAFETY: our fence.
    while unsafe { s.ran.GetCompletedValue() } < value {
        if Instant::now() >= until {
            tracing::warn!("frame generation: the presents' own queue still runs after 2 s");
            return;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// How far behind its time a picture may be shown and still count as on time:
/// the next one's is taken from the time, not from the call, so that waits that
/// end late do not add up.
const ON_TIME: Duration = Duration::from_millis(3);

/// When a picture the card has made is shown: `gap` behind the last one
/// (`last`), or now where there is none or that is past. With `more` than one
/// frame's pictures made and waiting the gap is a quarter less, until they are
/// caught up with.
pub(crate) fn due(now: Instant, last: Option<Instant>, gap: Duration, more: bool) -> Instant {
    let gap = if more { gap * 3 / 4 } else { gap };
    last.map_or(now, |last| now.max(last + gap))
}

/// The time the picture due at `due` and shown at `now` counts as shown at.
pub(crate) fn shown_at(due: Instant, now: Instant, last: Option<Instant>, gap: Duration) -> Instant {
    // (`due` is never before the call that asked: lateness is against the last one's step.)
    match last.map(|last| last + gap) {
        Some(time) if now >= time && now - time <= ON_TIME => time,
        _ => now.max(due),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn the_switch_is_off_unless_said_on() {
        for v in [None, Some(""), Some("2"), Some("0"), Some(" off "), Some("FALSE"), Some("no")] {
            assert!(!says(v), "{v:?}");
        }
        for v in ["1", " on ", "TRUE", "yes"] {
            assert!(says(Some(v)), "{v}");
        }
    }

    #[test]
    fn only_the_layers_own_swap_chain_with_fsr_shown_by_it_goes_on_the_queue() {
        assert!(goes_on_own(true, false, true, true));
        assert!(!goes_on_own(false, false, true, true), "switch off");
        assert!(!goes_on_own(true, true, true, true), "given up");
        assert!(!goes_on_own(true, false, false, true), "Streamline's, Intel's or AMD's swap chain");
        assert!(!goes_on_own(true, false, true, false), "no FSR frame generation shown by the layer");
    }

    #[test]
    fn a_swap_chain_on_the_queue_has_three_buffers_at_least() {
        assert_eq!(buffers(2, true), 3);
        assert_eq!(buffers(4, true), 4);
        assert_eq!(buffers(2, false), 2);
    }

    /// What no device is needed to check: the order of the calls that keep the
    /// two queues apart.
    #[test]
    fn the_calls_come_in_the_order_the_queues_need() {
        let text = |s: &str| {
            let s = s.replace("\r\n", "\n");
            s.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
        };
        let here = text(include_str!("show_queue.rs"));
        let here = &here[..here.find("mod tests {").expect("the tests")];
        let (fg, host) = (text(include_str!("dlssfg.rs")), text(include_str!("host.rs")));
        fn body<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
            let at = source.find(from).unwrap_or_else(|| panic!("no `{from}`"));
            &source[at..at + from.len() + source[at + from.len()..].find(to).unwrap_or_else(|| panic!("no `{to}` behind `{from}`"))]
        }
        let in_order = |what: &str, body: &str, steps: &[&str]| {
            let mut from = 0;
            for step in steps {
                let at = body[from..].find(step).unwrap_or_else(|| panic!("{what}: `{step}` is missing, or out of order"));
                from += at + step.len();
            }
        };
        in_order("a frame of the graphics queue's", body(here, "fn present_behind(", "\n}\n"), &[
            "signal(&s.behind, value)",
            "held(&s.calls)",
            "s.queue.Wait(&s.behind, value)",
            "copy_list(s, swap_chain, ran)",
            "s.queue.ExecuteCommandLists(",
            "s.queue.Signal(&s.ran, ran)",
            "swap_chain.Present(interval, flags)",
        ]);
        in_order("the stand-in", body(here, "fn stand_in(", "\n}\n"), &[
            "wait(&s.ran, *copied)",
            "return Some(texture.clone());",
            "idle();",
            "crate::dlssfg::texture(",
        ]);
        in_order("our list on the presents' queue", body(here, "pub(crate) fn run(", "\n    }\n"), &[
            "self.queue.Wait(made.0, made.1)?;",
            "self.queue.ExecuteCommandLists(",
            "self.queue.Signal(fence, value)",
        ]);
        in_order("a picture of ours", body(&fg, "    fn show_of(", "\n    }\n"), &[
            "crate::show_queue::turn()",
            "GetCurrentBackBufferIndex()",
            "self.run_shown(host, turn, made, record)",
            "self.present(turn, shown, mark_reflex)",
        ]);
        in_order("a list of ours on the presents' queue", body(&fg, "    fn run_shown(", "\n    }\n"), &[
            "turn.run(list, (fence, made), shown, value)",
        ]);
        in_order("a present of the host's", body(&host, "let Ok(buffer) = p.swap_chain.GetBuffer", "p.meter.frame(p.hwnd);"), &[
            "let back = if crate::show_queue::presents() {",
            "crate::show_queue::stand_in(&buffer,",
            "list.CopyResource(&back, copy_src);",
            "copy.close();",
            "crate::show_queue::present_behind(",
        ]);
        in_order("a resize", body(&host, "if (p.width, p.height, p.format) != (width, height, format) {", "Err(e) =>"), &[
            "crate::dlssfg::before_resize();",
            "crate::show_queue::idle();",
            ".ResizeBuffers(",
            "crate::show_queue::buffers(buffers(), crate::show_queue::presents())",
        ]);
        in_order("the swap chains", body(&host, "let plain = !upgraded", "crate::hdr::apply_swap_chain("), &[
            "crate::show_queue::for_swap_chain(",
            "crate::show_queue::buffers(buffers(), true)",
            "crate::show_queue::give_up(&e)",
            "crate::show_queue::On::Own",
            "crate::show_queue::On::Graphics",
            "crate::show_queue::swap_chain_made(on)",
        ]);
    }

    #[test]
    fn a_picture_is_due_a_gap_behind_the_last_one_shown() {
        let t = Instant::now();
        assert_eq!(due(t, None, 20 * MS, false), t);
        assert_eq!(due(t + 5 * MS, Some(t), 20 * MS, false), t + 20 * MS);
        assert_eq!(due(t + 30 * MS, Some(t), 20 * MS, false), t + 30 * MS, "late: at once");
        assert_eq!(due(t + 5 * MS, Some(t), 20 * MS, true), t + 15 * MS, "behind: a quarter less");
    }

    #[test]
    fn a_call_a_little_late_does_not_move_the_next_one() {
        let t = Instant::now();
        assert_eq!(shown_at(t + 20 * MS, t + 21 * MS, Some(t), 20 * MS), t + 20 * MS);
        assert_eq!(shown_at(t + 30 * MS, t + 30 * MS, Some(t), 20 * MS), t + 30 * MS, "late: from now on");
        assert_eq!(shown_at(t + 15 * MS, t + 15 * MS, Some(t), 20 * MS), t + 15 * MS, "early, to catch up");
        assert_eq!(shown_at(t, t, None, 20 * MS), t);
    }

    /// A card always a frame and more behind, each frame made a little early or
    /// late: the pictures come out evenly, in order, two to a frame, and what
    /// waits does not grow.
    #[test]
    fn uneven_frames_come_out_evenly() {
        let t = Instant::now();
        let frame = 44.0;
        let off = [0.0, 3.0, -2.0, 5.0, -4.0, 1.0, 4.0, -3.0];
        let made: Vec<f64> = (0..200).map(|i| 50.0 + frame * i as f64 + off[i % off.len()]).collect();
        let at = |ms: f64| t + Duration::from_secs_f64(ms / 1000.0);
        let gap = Duration::from_secs_f64(frame / 2000.0);
        let (mut now, mut last, mut shown, mut most) = (t, None, Vec::new(), 0usize);
        for (i, &made_at) in made.iter().enumerate() {
            for _ in 0..2 {
                now = now.max(at(made_at));
                let waiting = made[i..].iter().filter(|&&m| at(m) <= now).count();
                most = most.max(waiting);
                let time = due(now, last, gap, waiting > 1);
                // The wait ends up to a millisecond late.
                now = time + Duration::from_micros(700);
                last = Some(shown_at(time, now, last, gap));
                shown.push(now);
            }
        }
        assert!(most <= 2, "{most} frames waited");
        let gaps: Vec<f64> = shown.windows(2).skip(40).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        assert!(gaps.iter().all(|g| (15.0..=29.0).contains(g)), "{gaps:?}");
    }
}
