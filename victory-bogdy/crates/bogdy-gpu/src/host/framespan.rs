//! The card's span of a frame on the graphics queue (`BOGDY_AMD_GPU_SPAN`,
//! opt-in, AMD cards only; never under Wine): from the first submission
//! after a present to the present, timed on the card's own clock.
//!
//! The frame line's "ms on the GPU" is the time the CPU stood waiting for
//! the card, which says nothing once submissions are sent ahead. This is
//! the card's side: two timestamps a frame, each in a tiny list of its own
//! recorded once at the start ([`Span::new`]) and sent again for every
//! frame of its slot, so nothing is recorded or reset per frame. The start
//! list (one `EndQuery`) goes to the graphics queue ahead of the first
//! submission sent after a present ([`started`]); the end list (`EndQuery`
//! and `ResolveQueryData` into a read-back buffer that stays mapped) right
//! after the present's own submission ([`ended`]), with a signal of a fence
//! of its own behind it. A slot is read, and only then sent again, once
//! that fence passed it: nothing waits for the card, and a slot the card
//! has not finished is skipped (that frame is not timed).
//!
//! What a span holds: the card's time from the frame's first submission on
//! the graphics queue to its last before the present, idle stretches inside
//! it included (where the card waited for the CPU). A span near the frame
//! time says the card had work through all of it.
//!
//! Off by default because it sends two lists more a frame to the graphics
//! queue (it changes what is sent, if not what is drawn). Runtime-only: no
//! pipeline changes, the prepared cache is kept.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

/// Frames in flight the slots cover: a slot is sent again after this many
/// frames, if the card has finished it.
const SLOTS: usize = 8;

/// The switch.
pub(crate) const SWITCH: &str = "BOGDY_AMD_GPU_SPAN";

/// Whether opt-in `value` turns the spans on, on a card that `is_amd`,
/// not under Wine.
pub(crate) fn wanted(value: Option<&str>, is_amd: bool, wine: bool) -> bool {
    is_amd && !wine && crate::perf_flags::opt_in(value)
}

/// Where a slot is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    /// Free to be sent.
    Free,
    /// Its start list was sent.
    Started,
    /// Its end list was sent, with the fence's value behind it.
    Ended(u64),
}

/// The slots' lists, the timestamps' heap and read-back buffer, the fence.
pub(crate) struct Span {
    _heap: ID3D12QueryHeap,
    _back: ID3D12Resource,
    /// The read-back buffer's mapping: two ticks a slot.
    data: *const u64,
    starts: Vec<ID3D12GraphicsCommandList>,
    ends: Vec<ID3D12GraphicsCommandList>,
    _allocators: Vec<ID3D12CommandAllocator>,
    fence: ID3D12Fence,
    state: Mutex<State>,
}

// SAFETY: D3D12 objects are free-threaded; `data` is a mapping that lives
// as long as the buffer, read under `state`'s lock only.
unsafe impl Send for Span {}
// SAFETY: as above.
unsafe impl Sync for Span {}

struct State {
    slots: [Slot; SLOTS],
    /// The slot the frame under way took, once its start was sent.
    current: Option<usize>,
    /// The next slot to take.
    next: usize,
    /// A present was made since the last start: the next send starts.
    armed: bool,
    /// The fence's last value signalled.
    signalled: u64,
}

/// Ticks of the spans read since the last line, the spans, the frames that
/// took none (the slot was not finished), the card's ticks a second.
static TICKS: AtomicU64 = AtomicU64::new(0);
static SPANS: AtomicU64 = AtomicU64::new(0);
static MISSED: AtomicU64 = AtomicU64::new(0);
static FREQUENCY: AtomicU64 = AtomicU64::new(0);

static SPAN: OnceLock<Option<Span>> = OnceLock::new();

/// The spans, when on ([`wanted`]); made at the first ask.
fn span(host: &super::Host) -> Option<&'static Span> {
    SPAN.get_or_init(|| {
        let on = wanted(
            bogdy_core::switches::var(SWITCH).as_deref(),
            host.is_amd(),
            super::on_wine(),
        );
        if !on {
            return None;
        }
        match Span::new(host) {
            Some(span) => {
                tracing::info!("card frame span: on (BOGDY_AMD_GPU_SPAN; two timestamps a frame on the graphics queue)");
                Some(span)
            }
            None => {
                tracing::warn!("card frame span: its lists or timestamps could not be made; off");
                None
            }
        }
    })
    .as_ref()
}

impl Span {
    fn new(host: &super::Host) -> Option<Span> {
        let device = &host.device;
        let queue = &host.queues[crate::queues::GRAPHICS];
        // SAFETY: a plain query of our queue.
        let frequency = unsafe { queue.GetTimestampFrequency() }.ok().filter(|&f| f > 0)?;
        FREQUENCY.store(frequency, Ordering::Relaxed);
        let mut heap: Option<ID3D12QueryHeap> = None;
        let mut back: Option<ID3D12Resource> = None;
        let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: (SLOTS * 2 * 8) as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        // SAFETY: plain object creation and recording of lists of our own;
        // the mapping lives as long as `back`, which the span holds.
        unsafe {
            device
                .CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC {
                        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                        Count: (SLOTS * 2) as u32,
                        NodeMask: 0,
                    },
                    &mut heap,
                )
                .ok()?;
            device
                .CreateCommittedResource(
                    &readback,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut back,
                )
                .ok()?;
            let (heap, back) = (heap?, back?);
            crate::hostmem::committed(crate::hostmem::Pool::Diagnostics, &readback, &back);
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).ok()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            let mut allocators = Vec::with_capacity(2 * SLOTS);
            let mut starts = Vec::with_capacity(SLOTS);
            let mut ends = Vec::with_capacity(SLOTS);
            for k in 0..SLOTS as u32 {
                for end in [false, true] {
                    let allocator: ID3D12CommandAllocator =
                        device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
                    let list: ID3D12GraphicsCommandList =
                        device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).ok()?;
                    if end {
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * k + 1);
                        list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * k, 2, &back, u64::from(k) * 16);
                    } else {
                        list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * k);
                    }
                    list.Close().ok()?;
                    super::name(&list, || {
                        format!("card frame span: slot {k} {}", if end { "end" } else { "start" })
                    });
                    allocators.push(allocator);
                    if end { ends.push(list) } else { starts.push(list) }
                }
            }
            Some(Span {
                _heap: heap,
                _back: back,
                data: data.cast::<u64>().cast_const(),
                starts,
                ends,
                _allocators: allocators,
                fence,
                state: Mutex::new(State {
                    slots: [Slot::Free; SLOTS],
                    current: None,
                    next: 0,
                    armed: true,
                    signalled: 0,
                }),
            })
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads the slots the fence passed into the sums and frees them.
    fn land(&self, state: &mut State) {
        // SAFETY: a plain query of our fence.
        let done = unsafe { self.fence.GetCompletedValue() };
        // (u64::MAX: the device was removed; nothing is read any more.)
        if done == u64::MAX {
            return;
        }
        for k in 0..SLOTS {
            if let Slot::Ended(value) = state.slots[k]
                && value <= done
            {
                // SAFETY: the mapping, two ticks of slot `k`, written by
                // its end list, which the card has finished.
                let (start, end) = unsafe { (self.data.add(2 * k).read_volatile(), self.data.add(2 * k + 1).read_volatile()) };
                let frequency = FREQUENCY.load(Ordering::Relaxed).max(1);
                if let Some(ticks) = span_ticks(start, end, frequency) {
                    TICKS.fetch_add(ticks, Ordering::Relaxed);
                    SPANS.fetch_add(1, Ordering::Relaxed);
                }
                state.slots[k] = Slot::Free;
            }
        }
    }
}

/// The ticks between `start` and `end`, if they make a span: the end after
/// the start, and under a second (longer: a frame that never presented, or
/// a removed device).
fn span_ticks(start: u64, end: u64, frequency: u64) -> Option<u64> {
    let ticks = end.checked_sub(start)?;
    (start != 0 && ticks > 0 && ticks < frequency).then_some(ticks)
}

/// Before host lists are sent to queue `queue`: the start of a frame's span
/// if this is the first send to the graphics queue since a present.
pub(crate) fn started(host: &super::Host, queue: usize) {
    if queue != crate::queues::GRAPHICS {
        return;
    }
    let Some(span) = span(host) else { return };
    let mut state = span.state();
    if !state.armed || state.current.is_some() {
        return;
    }
    state.armed = false;
    span.land(&mut state);
    let k = state.next;
    if state.slots[k] != Slot::Free {
        // The card has not finished the slot's last frame: not timed.
        MISSED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: a closed list of ours, not running (its slot is free).
    unsafe {
        host.queues[queue].ExecuteCommandLists(&[Some(span.starts[k].cast().expect("a command list"))]);
    }
    state.slots[k] = Slot::Started;
    state.current = Some(k);
}

/// After the present's own submission (or frame generation's present): the
/// end of the frame's span, and the next send starts another.
pub(crate) fn ended(host: &super::Host) {
    let Some(span) = span(host) else { return };
    let mut state = span.state();
    state.armed = true;
    let Some(k) = state.current.take() else { return };
    let queue = &host.queues[crate::queues::GRAPHICS];
    let value = state.signalled + 1;
    // SAFETY: a closed list of ours, not running (its slot was free when
    // its start was sent), then a signal of our fence behind it.
    let sent = unsafe {
        queue.ExecuteCommandLists(&[Some(span.ends[k].cast().expect("a command list"))]);
        queue.Signal(&span.fence, value)
    };
    if sent.is_ok() {
        state.signalled = value;
        state.slots[k] = Slot::Ended(value);
        state.next = (k + 1) % SLOTS;
    } else {
        // Never read: the slot stays taken (a lost device stops the spans).
        state.slots[k] = Slot::Ended(u64::MAX - 1);
    }
}

/// The line, from the frame line's place every 30 s while on: the spans'
/// mean and how many frames were timed.
pub(crate) fn line() {
    let Some(span) = SPAN.get().and_then(Option::as_ref) else { return };
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        match *last {
            Some(at) if at.elapsed() < std::time::Duration::from_secs(30) => return,
            None => {
                *last = Some(std::time::Instant::now());
                return;
            }
            _ => *last = Some(std::time::Instant::now()),
        }
    }
    span.land(&mut span.state());
    let ticks = TICKS.swap(0, Ordering::Relaxed);
    let spans = SPANS.swap(0, Ordering::Relaxed);
    let missed = MISSED.swap(0, Ordering::Relaxed);
    let frequency = FREQUENCY.load(Ordering::Relaxed).max(1);
    let ms = if spans == 0 { 0.0 } else { ticks as f64 / spans as f64 / frequency as f64 * 1e3 };
    tracing::info!(
        "card frame span: {ms:.2} ms a frame on the card's clock (graphics queue, first submission after a present \
         to the present's own), {spans} frames timed, {missed} not timed (slot not finished) in 30 s"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_only_on_amd_when_asked_and_never_under_wine() {
        assert!(!wanted(None, true, false));
        assert!(wanted(Some("1"), true, false));
        assert!(wanted(Some("on"), true, false));
        assert!(!wanted(Some("1"), false, false));
        assert!(!wanted(Some("1"), true, true));
        assert!(!wanted(Some("0"), true, false));
    }

    #[test]
    fn a_span_needs_a_later_end_under_a_second() {
        assert_eq!(span_ticks(1000, 1500, 1_000_000), Some(500));
        assert_eq!(span_ticks(1500, 1000, 1_000_000), None);
        assert_eq!(span_ticks(0, 1000, 1_000_000), None);
        assert_eq!(span_ticks(1000, 1000, 1_000_000), None);
        assert_eq!(span_ticks(1000, 2_000_000, 1_000_000), None);
    }
}
