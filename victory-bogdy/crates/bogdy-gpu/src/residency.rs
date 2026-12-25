//! Asynchronous paging for committed, read-only textures.
//! Adapted from iPixzl/bogdy, a0267cf.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

// Committed read-only textures can be created before paging completes.
// Submitted lists wait on the GPU. A descriptor rewritten in place may
// already be visible to an earlier list, so its writer waits on the CPU.
// Placed resources stay under their heap's existing residency policy.

struct PagingFence {
    fence: ID3D12Fence,
    value: u64,
}

/// Keep the resource alive until its fence signals. Record a wait only
/// once per queue, even across concurrent command list submissions.
struct Pending {
    resource: ID3D12Resource,
    fence: ID3D12Fence,
    value: u64,
    waited: Vec<usize>,
}

struct Paging {
    /// Fences whose last signal came, for the next enqueue (one fence per
    /// enqueue in flight: the paging queue need not signal them in order).
    free: Vec<PagingFence>,
    pending: Vec<Pending>,
}

// BOGDY owns one device for the lifetime of the process.
static DEVICE: OnceLock<Option<ID3D12Device3>> = OnceLock::new();
static PAGING: Mutex<Paging> = Mutex::new(Paging {
    free: Vec::new(),
    pending: Vec::new(),
});

/// Entries in [`Paging::pending`]: 0 lets [`gate`] and [`settle`] go by
/// without the lock.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// Textures made resident asynchronously, enqueues refused, CPU waits in
/// [`settle`], queue waits put by [`gate`].
static ASYNC_COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn paging() -> std::sync::MutexGuard<'static, Paging> {
    PAGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A resource created with CREATE_NOT_RESIDENT must be enqueued before
/// publication. Older drivers keep the resident creation path.
pub(crate) fn texture_heap_flag(device: &ID3D12Device) -> D3D12_HEAP_FLAGS {
    let paging = DEVICE.get_or_init(|| {
        if !crate::perf_flags::async_resident() {
            return None;
        }
        device
            .cast::<ID3D12Device3>()
            .map_err(|err| {
                tracing::info!(%err, "ID3D12Device3 unavailable, using synchronous texture residency");
            })
            .ok()
    });
    if paging.is_some() {
        D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT
    } else {
        D3D12_HEAP_FLAG_NONE
    }
}

/// Hands `resource`, created not resident ([`texture_heap_flag`]), to the
/// paging queue. `false` where that was refused: the caller lets it go and
/// creates it resident, as before.
pub(crate) fn enqueue(device: &ID3D12Device, resource: &ID3D12Resource) -> bool {
    let Ok(pageable) = resource.cast::<ID3D12Pageable>() else {
        return false;
    };
    let Some(Some(paging_device)) = DEVICE.get() else {
        return false;
    };
    // Creation and enqueue can enter the driver. Keep them out of the lock
    // used by queue submission. The caller has yet to publish the texture.
    let free = paging().free.pop();
    let mut f = match free {
        Some(f) => f,
        // SAFETY: a plain creation.
        None => match unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) } {
            Ok(fence) => PagingFence { fence, value: 0 },
            Err(_) => {
                ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
                return false;
            }
        },
    };
    let value = f.value + 1;
    // SAFETY: a live pageable of the device and a fence of ours, used by
    // this enqueue alone; the paging queue signals `value` once it is resident.
    let asked = unsafe { paging_device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(pageable)], &f.fence, value) };
    let mut p = paging();
    if let Err(e) = asked {
        p.free.push(f);
        ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(error = %e, "residency: EnqueueMakeResident refused; that texture made resident at its creation (said once)");
        }
        return false;
    }
    f.value = value;
    p.pending.push(Pending {
        resource: resource.clone(),
        fence: f.fence,
        value,
        waited: Vec::new(),
    });
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    ASYNC_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    true
}

/// Takes the entries whose fence came out of the table, their fences back
/// for the next enqueues.
fn prune(p: &mut Paging, retired: &mut Vec<ID3D12Resource>) {
    let mut i = 0;
    while i < p.pending.len() {
        // SAFETY: a plain query (`u64::MAX` once the device is removed).
        if unsafe { p.pending[i].fence.GetCompletedValue() } >= p.pending[i].value {
            let done = p.pending.swap_remove(i);
            retired.push(done.resource);
            p.free.push(PagingFence {
                fence: done.fence,
                value: done.value,
            });
        } else {
            i += 1;
        }
    }
    PENDING.store(p.pending.len() as u64, Ordering::Release);
}

/// Submit a host command list batch behind pending texture paging work.
///
/// # Safety
/// The lists must be closed, valid for this queue, and their resources
/// kept alive until the GPU completes the batch.
pub(crate) unsafe fn execute(queue: &ID3D12CommandQueue, lists: &[Option<ID3D12CommandList>]) {
    gate(queue);
    crate::propio::sending(lists.iter().flatten().map(|l| windows::core::Interface::as_raw(l) as usize));
    // SAFETY: the caller meets ExecuteCommandLists' requirements.
    unsafe { queue.ExecuteCommandLists(lists) };
}

fn gate(queue: &ID3D12CommandQueue) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut retired = Vec::new(); // Release COM references outside the paging lock.
    let key = queue.as_raw() as usize;
    let mut p = paging();
    prune(&mut p, &mut retired);
    let mut fallback = Vec::new();
    for e in &mut p.pending {
        if e.waited.contains(&key) {
            continue;
        }
        // SAFETY: our queue and a fence of ours.
        match unsafe { queue.Wait(&e.fence, e.value) } {
            Ok(()) => {
                e.waited.push(key);
                ASYNC_COUNTS[3].fetch_add(1, Ordering::Relaxed);
            }
            Err(err) => {
                // Never submit a reference to memory that is still being paged in.
                fallback.push((e.fence.clone(), e.value));
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    tracing::warn!(error = %err, "residency: a queue could not be told to wait for a texture's residency (said once)");
                }
            }
        }
    }
    drop(p);
    for (fence, value) in fallback {
        wait_for(&fence, value);
    }
}

/// Before a view of `resource` is written where a list already sent may
/// read it: waits (on this thread) until the resource is resident, if its
/// residency is still pending.
pub(crate) fn settle(resource: &ID3D12Resource) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut retired = Vec::new();
    let key = resource.as_raw() as usize;
    let wait = {
        let mut p = paging();
        prune(&mut p, &mut retired);
        p.pending
            .iter()
            .find(|e| e.resource.as_raw() as usize == key)
            .map(|e| (e.fence.clone(), e.value))
    };
    if let Some((fence, value)) = wait {
        ASYNC_COUNTS[2].fetch_add(1, Ordering::Relaxed);
        let _zone = bogdy_tracy::zone!("residency: a view waits for its texture");
        wait_for(&fence, value);
    }
}

/// V2.8 `BOGDY_PAGING_HEARTBEAT` (on by default, `0` = V2.7's wait with a
/// null event; the idea of vodka 5db0808, written here): a CPU wait for a
/// texture's paging wakes every [`HEARTBEAT_MS`], says once past
/// [`STALL_SAY_MS`] what it waits for (the fence value and where the paging
/// queue stands), counts the stall, and ends on device removal (the fence
/// reads `u64::MAX`). It still waits until the texture is resident: nothing
/// is sent before its memory is in.
const HEARTBEAT_MS: u32 = 50;
/// A wait this long is said in the log (once per wait) with its numbers.
const STALL_SAY_MS: u64 = 1_000;

fn heartbeat_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !switch_off(bogdy_core::switches::var("BOGDY_PAGING_HEARTBEAT").as_deref()))
}

/// Whether a default-on switch's `value` turns it off.
fn switch_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Whether a default-off switch's `value` turns it on.
fn switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// V2.8 `BOGDY_PAGING_SHED` (AMD only, off unless asked for; vodka 5db0808's
/// "shed"): after a paging wait of [`HEARTBEAT_MS`] or more, the next
/// once-a-second sweep (`crate::host`) releases every empty card heap at
/// once (`crate::heaps::shed_empty_card_heaps`), outside every lock, instead
/// of waiting for their idle age: the system gets memory back while it is
/// paging the layer's textures in. The picture does not change.
fn shed_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        crate::vendor::is_amd() && switch_on(bogdy_core::switches::var("BOGDY_PAGING_SHED").as_deref())
    })
}

/// A shed asked for by a paging stall, not yet made ([`take_shed`]).
static SHED_ASKED: AtomicBool = AtomicBool::new(false);

/// Paging waits of [`HEARTBEAT_MS`] or more, and their milliseconds in all.
static STALLS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Paging stalls so far: how many, and their milliseconds in all.
pub(crate) fn stalls() -> [u64; 2] {
    STALLS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// Whether a paging stall asked for a shed since the last call (and the
/// switch is on): the caller sheds, outside its locks.
pub(crate) fn take_shed() -> bool {
    SHED_ASKED.load(Ordering::Relaxed) && SHED_ASKED.swap(false, Ordering::Relaxed)
}

/// This thread's event for [`wait_for`] (auto-reset, made once, kept for the
/// thread's life); `None` where none could be made.
fn thread_event() -> Option<windows::Win32::Foundation::HANDLE> {
    thread_local! {
        static EVENT: std::cell::Cell<Option<windows::Win32::Foundation::HANDLE>> = const { std::cell::Cell::new(None) };
    }
    EVENT.with(|cell| {
        if cell.get().is_none() {
            // SAFETY: a plain creation; the handle is this thread's for its life.
            cell.set(unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None) }.ok());
        }
        cell.get()
    })
}

fn wait_for(fence: &ID3D12Fence, value: u64) {
    if !heartbeat_on() {
        wait_blocking(fence, value);
        return;
    }
    // SAFETY: a plain query (`u64::MAX` once the device is removed).
    if unsafe { fence.GetCompletedValue() } >= value {
        return;
    }
    let Some(event) = thread_event() else {
        wait_blocking(fence, value);
        return;
    };
    // SAFETY: our fence and this thread's event, which lives as long as the thread.
    if unsafe { fence.SetEventOnCompletion(value, event) }.is_err() {
        wait_blocking(fence, value);
        return;
    }
    let started = std::time::Instant::now();
    let mut said = false;
    // An earlier wait's registration may set the event late: every wake
    // looks at the fence itself.
    // SAFETY: plain queries and a wait on this thread's event.
    while unsafe { fence.GetCompletedValue() } < value {
        let woke = unsafe { windows::Win32::System::Threading::WaitForSingleObject(event, HEARTBEAT_MS) };
        if woke == windows::Win32::Foundation::WAIT_FAILED {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let ms = started.elapsed().as_millis() as u64;
        if !said && ms >= STALL_SAY_MS {
            said = true;
            tracing::warn!(
                ms,
                value,
                completed = unsafe { fence.GetCompletedValue() },
                thread = crate::host::thread_id(),
                "residency: a texture's paging has kept this thread waiting (BOGDY_PAGING_HEARTBEAT)"
            );
        }
    }
    let ms = started.elapsed().as_millis() as u64;
    if ms >= u64::from(HEARTBEAT_MS) {
        STALLS[0].fetch_add(1, Ordering::Relaxed);
        STALLS[1].fetch_add(ms, Ordering::Relaxed);
        if shed_on() {
            SHED_ASKED.store(true, Ordering::Relaxed);
        }
    }
}

/// V2.7's wait: with no event, until the fence reaches `value`.
fn wait_blocking(fence: &ID3D12Fence, value: u64) {
    // SAFETY: a null event waits synchronously. On failure, poll until
    // completion or device removal (GetCompletedValue returns u64::MAX).
    unsafe {
        if fence
            .SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default())
            .is_err()
        {
            while fence.GetCompletedValue() < value {
                std::thread::yield_now();
            }
        }
    }
}

/// For the line of `crate::made`: textures made resident asynchronously,
/// enqueues refused, views that waited, queue waits.
pub(crate) fn async_counts() -> [u64; 4] {
    ASYNC_COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_the_paging_switches_as_default_on_and_default_off() {
        assert!(switch_off(Some("0")) && switch_off(Some(" OFF ")));
        assert!(!switch_off(None) && !switch_off(Some("1")));
        assert!(switch_on(Some("1")) && switch_on(Some("yes")));
        assert!(!switch_on(None) && !switch_on(Some("0")));
    }

    #[test]
    fn should_wait_with_a_heartbeat_until_the_fence_is_signalled_and_count_the_stall() {
        // A device of the default adapter; none (a machine with no D3D12): nothing to test.
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain creation.
        if unsafe {
            D3D12CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0, &mut device)
        }
        .is_err()
        {
            return;
        }
        let Some(device) = device else { return };
        // SAFETY: a plain creation.
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let signaller = fence.clone();
        let before = stalls()[0];
        let at = std::time::Instant::now();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(180));
            // SAFETY: a CPU signal of our fence.
            unsafe { signaller.Signal(1) }.unwrap();
        });
        wait_for(&fence, 1);
        let waited = at.elapsed();
        thread.join().unwrap();
        // SAFETY: a plain query.
        assert!(unsafe { fence.GetCompletedValue() } >= 1);
        assert!(waited >= std::time::Duration::from_millis(150), "returned before the signal: {waited:?}");
        assert!(stalls()[0] > before);
        // Already reached: no wait, no stall.
        let before = stalls()[0];
        wait_for(&fence, 1);
        assert_eq!(stalls()[0], before);
    }
}
