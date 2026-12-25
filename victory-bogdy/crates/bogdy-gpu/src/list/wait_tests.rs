use std::mem::transmute;
use std::ptr::null;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
    D3D12_COMPARISON_FUNC_EQUAL,
};

use super::{
    ALLOCATOR_IIDS, LIST_FUNCTIONS, LIST_IIDS, List, NEWER_LIST_FUNCTIONS, Object, PAGEABLE_IIDS,
    S_OK, This, Written, close, create_allocator, defer_write, new_list,
};
use crate::host::wait_test_support::{QueueGate, adapter_name, queue_state};
use crate::host::{Host, host, late};
use crate::queue::{QUEUE_TEST, Releaser, release_held};
use crate::queues::{COMPUTE, GRAPHICS, for_kind};

const DIRECT: u32 = D3D12_COMMAND_LIST_TYPE_DIRECT.0 as u32;
const COMPUTE_KIND: u32 = D3D12_COMMAND_LIST_TYPE_COMPUTE.0 as u32;
const EQUAL: u32 = D3D12_COMPARISON_FUNC_EQUAL.0 as u32;
const TIMEOUT: Duration = Duration::from_secs(5);

struct GuestObject(This);

impl GuestObject {
    fn slot(&self, index: usize) -> *const () {
        // All object pointers are live, and the test names slots in the
        // applicable guest interface table.
        unsafe { *(*self.0).table().add(index) }
    }
}

impl Drop for GuestObject {
    fn drop(&mut self) {
        let release: extern "system" fn(This) -> u32 = unsafe { transmute(self.slot(2)) };
        release(self.0);
    }
}

fn queue(kind: u32) -> GuestObject {
    let desc = D3D12_COMMAND_QUEUE_DESC {
        Type: if kind == COMPUTE_KIND {
            D3D12_COMMAND_LIST_TYPE_COMPUTE
        } else {
            D3D12_COMMAND_LIST_TYPE_DIRECT
        },
        ..Default::default()
    };
    let mut result = null();
    assert_eq!(
        crate::queue::create(
            null(),
            (&raw const desc).cast(),
            &PAGEABLE_IIDS[0],
            &mut result,
        ),
        S_OK
    );
    GuestObject(result)
}

fn fence() -> GuestObject {
    let mut result = null();
    assert_eq!(
        crate::fence::create(null(), 0, 0, &crate::fence::FENCE_IIDS[0], &mut result),
        S_OK
    );
    GuestObject(result)
}

#[test]
fn fence_wait_releases_the_following_signal_without_a_present() {
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let consumer = queue(DIRECT);
    let gate = fence();
    let completed = fence();
    let slot = if crate::device::newer() { 16 } else { 14 };
    type FenceCall = extern "system" fn(This, This, u64) -> crate::object::HRESULT;
    let signal: FenceCall = unsafe { transmute(consumer.slot(slot)) };
    let wait: FenceCall = unsafe { transmute(consumer.slot(slot + 1)) };

    assert_eq!(wait(consumer.0, gate.0, 2), S_OK);
    assert_eq!(signal(consumer.0, completed.0, 7), S_OK);
    assert_eq!(crate::fence::signal(gate.0, 1), S_OK);
    assert_eq!(crate::fence::value(completed.0), 0);
    assert_eq!(crate::fence::signal(gate.0, 2), S_OK);
    let deadline = Instant::now() + TIMEOUT;
    while crate::fence::value(completed.0) == 0 && Instant::now() < deadline {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(crate::fence::value(completed.0), 7);
}

fn list(kind: u32, newer: bool) -> GuestObject {
    let mut allocator = null();
    assert_eq!(
        create_allocator(null(), kind, &ALLOCATOR_IIDS[0], &mut allocator),
        S_OK
    );
    let allocator = GuestObject(allocator);
    let mut result = null();
    assert_eq!(
        new_list(kind, allocator.0, null(), &LIST_IIDS[0], &mut result),
        S_OK
    );
    // Select the guest interface independently of the global title profile.
    // The test owns the only reference and restores its count below.
    unsafe {
        (*result.cast_mut().cast::<List>()).object = Object::new(if newer {
            &NEWER_LIST_FUNCTIONS
        } else {
            &LIST_FUNCTIONS
        });
    }
    crate::object::add_ref(result);
    assert!(super::host_list(result).is_some());
    GuestObject(result)
}

fn submit(queue: &GuestObject, list: &GuestObject) {
    assert_eq!(close(list.0), S_OK);
    let execute: extern "system" fn(This, u32, *const This) = unsafe { transmute(queue.slot(10)) };
    execute(queue.0, 1, &list.0);
    // (With submit ahead the call returns before it is sent.)
    crate::submitahead::drain(crate::submitahead::Drain::Other);
}

struct GuestWords {
    word: AtomicU64,
    count: AtomicU64,
}

impl GuestWords {
    const fn new(word: u64) -> Self {
        Self {
            word: AtomicU64::new(word),
            count: AtomicU64::new(0),
        }
    }

    fn address(&self) -> u64 {
        self.word.as_ptr() as u64
    }

    fn count(&self) -> u64 {
        self.count.load(Ordering::Acquire)
    }

    fn increment_after(&'static self, list: &GuestObject) {
        static ONE: u64 = 1;
        defer_write(
            list.0,
            self.count.as_ptr() as u64,
            Written::Add((&raw const ONE) as usize),
            8,
        );
    }
}

fn submit_wait32(queue: &GuestObject, newer: bool, words: &'static GuestWords, mask: u32) {
    let list = list(DIRECT, newer);
    let wait: extern "system" fn(This, u64, u32, u32, u32, u32) =
        unsafe { transmute(list.slot(if newer { 73 } else { 71 })) };
    wait(list.0, words.address(), EQUAL, 1, mask, 0);
    words.increment_after(&list);
    submit(queue, &list);
}

fn pump() {
    release_held(false, Releaser::Queue);
}

fn check_runs_once(host: &Host, words: &GuestWords, case: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while words.count() == 0 && Instant::now() < deadline {
        pump();
        sleep(Duration::from_millis(1));
    }
    assert_eq!(words.count(), 1, "{case}");
    let signalled = queue_state(host, GRAPHICS).signalled;
    pump();
    assert_eq!(
        queue_state(host, GRAPHICS).signalled,
        signalled,
        "{case}: repeat poll"
    );
    assert_eq!(words.count(), 1, "{case}: repeat poll");
    println!("{case}: guest counter 1 after the command and after a repeat poll");
}

fn check_held(host: &Host, words: &GuestWords, signalled: u64, case: &str) {
    pump();
    assert_eq!(words.count(), 0, "{case}");
    assert_eq!(
        queue_state(host, GRAPHICS).signalled,
        signalled,
        "{case}: consumer submitted"
    );
    println!("{case}: guest counter 0 after processing ready work");
}

fn check_gpu_producer(host: &Host, consumer: &GuestObject) {
    // The relay can retain these addresses until completion, including
    // when an assertion fails on the test thread.
    static WORDS: GuestWords = GuestWords::new(0x0001_0000);

    let producer = queue(COMPUTE_KIND);
    let producer_list = list(COMPUTE_KIND, false);
    let graphics_before = queue_state(host, GRAPHICS).signalled;
    submit_wait32(consumer, false, &WORDS, 0xffff);
    check_held(
        host,
        &WORDS,
        graphics_before,
        "cross-queue wait before the producer",
    );

    let write: extern "system" fn(This, u64, u32, u32, u32) =
        unsafe { transmute(producer_list.slot(69)) };
    write(producer_list.0, WORDS.address(), 0x1234_0001, 0, 0);

    let compute_before = queue_state(host, COMPUTE).signalled;
    let gate = QueueGate::new(host, COMPUTE, TIMEOUT);
    submit(&producer, &producer_list);

    let compute = queue_state(host, COMPUTE);
    let graphics = queue_state(host, GRAPHICS);
    assert!(
        compute.signalled > compute_before,
        "producer was not submitted"
    );
    assert!(
        graphics.signalled > graphics_before,
        "pending masked write did not release the consumer"
    );
    assert!(
        compute_before < graphics.waited_for_other
            && graphics.waited_for_other <= compute.signalled,
        "consumer did not wait for the producer's fence: {compute:?}, {graphics:?}",
    );
    assert!(
        compute.completed < graphics.waited_for_other,
        "producer finished before the gate opened"
    );
    assert!(
        graphics.completed < graphics.signalled,
        "consumer finished while the gate was closed"
    );
    assert_eq!(WORDS.count(), 0, "consumer ran while the gate was closed");
    assert!(
        gate.is_closed(),
        "the test gate timed out during submission"
    );
    println!(
        "cross-queue wait: producer and consumer submitted, guest counter 0 with producer held"
    );

    let deferred = fence();
    assert!(crate::host::late_signal(deferred.0 as usize, 7));
    let refs = crate::object::add_ref(deferred.0);
    crate::object::release(deferred.0);
    assert_eq!(refs, 3, "the relay must hold its own fence reference");
    drop(deferred);
    drop(gate);
    check_runs_once(host, &WORDS, "cross-queue wait after producer completion");
}

/// 3.1 Deluxe: a title compute list that goes on in a direct host list runs
/// whole, each part on the queue that takes it, in order, and the title's
/// next compute submission goes behind the part on the graphics queue.
#[test]
#[ignore = "requires an AMD card, BOGDY_ASYNC_COMPUTE=1, BOGDY_DEFER_LISTS=0 and BOGDY_SUBMIT_AHEAD=0"]
fn a_compute_list_sent_on_to_graphics_runs_whole_and_in_order() {
    use crate::barriers::{Wait, wait};
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let host = host().expect("a D3D12 device with enhanced barriers");
    println!("D3D12 adapter: {}", adapter_name(host));
    assert!(!super::thin::on(), "set BOGDY_DEFER_LISTS=0 for direct host-list recording");
    assert!(crate::asyncq::strict(), "set BOGDY_ASYNC_COMPUTE=1 on an AMD card");
    assert!(!crate::submitahead::on(), "set BOGDY_SUBMIT_AHEAD=0: the counters are read right behind each submission");
    static WORDS: GuestWords = GuestWords::new(0);
    let compute = queue(COMPUTE_KIND);
    let mixed = list(COMPUTE_KIND, false);
    let host_of = |l: &GuestObject| super::host_list(l.0).expect("a host list");
    assert!(host_of(&mixed).compute);
    wait(host_of(&mixed), Wait::CopyBefore);
    WORDS.increment_after(&mixed);
    super::to_graphics(mixed.0, crate::asyncq::Refused::Upscaler);
    assert!(!host_of(&mixed).compute, "the recording goes on in a direct list");
    wait(host_of(&mixed), Wait::CopyBefore);
    WORDS.increment_after(&mixed);
    let before = [GRAPHICS, COMPUTE].map(|q| queue_state(host, q).signalled);
    let gate = QueueGate::new(host, COMPUTE, TIMEOUT);
    submit(&compute, &mixed);
    let after = [GRAPHICS, COMPUTE].map(|q| queue_state(host, q));
    assert!(after[0].signalled > before[0] && after[1].signalled > before[1], "a part was not submitted");
    assert_eq!(after[0].waited_for_other, after[1].signalled, "the direct part is behind the compute one");
    assert!(host_of(&mixed).compute, "the title's list is left a compute one");

    let next = list(COMPUTE_KIND, false);
    wait(host_of(&next), Wait::CopyBefore);
    WORDS.increment_after(&next);
    submit(&compute, &next);
    assert!(
        queue_state(host, COMPUTE).waited_for_other >= after[0].signalled,
        "the next compute submission is behind the direct part"
    );
    assert_eq!(WORDS.count(), 0, "ran while the gate was closed");
    drop(gate);
    let deadline = Instant::now() + TIMEOUT;
    while WORDS.count() < 3 && Instant::now() < deadline {
        pump();
        sleep(Duration::from_millis(1));
    }
    assert_eq!(WORDS.count(), 3);
    // SAFETY: a plain query of the host's device.
    unsafe { host.device.GetDeviceRemovedReason() }.expect("the card is still there");
}

/// A title list as the title's own creation makes it, its calls written down
/// where that is on.
fn title_list(kind: u32) -> GuestObject {
    let mut allocator = null();
    assert_eq!(create_allocator(null(), kind, &ALLOCATOR_IIDS[0], &mut allocator), S_OK);
    let allocator = GuestObject(allocator);
    let mut result = null();
    assert_eq!(new_list(kind, allocator.0, null(), &LIST_IIDS[0], &mut result), S_OK);
    GuestObject(result)
}

/// A 64x64 render target in the target state.
fn target() -> GuestObject {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 64,
        Height: 64,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let mut made = null();
    // (The title's descriptions have the header's layout.)
    let result = crate::resource::create_committed(
        null(),
        (&raw const heap).cast(),
        0,
        (&raw const desc).cast(),
        D3D12_RESOURCE_STATE_RENDER_TARGET.0 as u32,
        null(),
        &crate::resource::RESOURCE_IIDS[0],
        &mut made,
    );
    assert_eq!(result, S_OK);
    GuestObject(made)
}

/// The same way as in the game: the title's calls written down and translated
/// by threads of ours, a target's barrier refused on the compute list, and
/// the submission sent from the submit-ahead thread.
#[test]
#[ignore = "requires an AMD card, BOGDY_ASYNC_COMPUTE=1 and BOGDY_SUBMIT_AHEAD=1, with deferred lists on"]
fn a_refused_title_barrier_goes_to_graphics_through_deferred_lists() {
    use crate::submitahead::{Drain, drain};
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let host = host().expect("a D3D12 device with enhanced barriers");
    println!("D3D12 adapter: {}", adapter_name(host));
    assert!(super::thin::on(), "leave BOGDY_DEFER_LISTS as it is");
    assert!(crate::asyncq::strict(), "set BOGDY_ASYNC_COMPUTE=1 on an AMD card");
    assert!(crate::submitahead::on(), "set BOGDY_SUBMIT_AHEAD=1");
    static WORDS: [GuestWords; 3] = [const { GuestWords::new(0) }; 3];
    let texture = target();
    let compute = queue(COMPUTE_KIND);
    let write = |list: &GuestObject, words: &GuestWords, value: u32| {
        let slot = if crate::device::newer() { super::newer_slot(69) } else { 69 };
        let call: extern "system" fn(This, u64, u32, u32, u32) = unsafe { transmute(list.slot(slot)) };
        call(list.0, words.address(), value, 0, 0);
    };
    let barrier = |list: &GuestObject, before: u64, after: u64| {
        let call: extern "system" fn(This, u32, *const super::Barrier) -> u32 = unsafe { transmute(list.slot(26)) };
        let entry = super::Barrier { kind: 0, flags: 0, first: texture.0, second: before << 32 | 0xffff_ffff, last: after };
        call(list.0, 1, &entry);
    };
    let send = |list: &GuestObject| {
        let close: extern "system" fn(This) -> i32 = unsafe { transmute(list.slot(9)) };
        assert_eq!(close(list.0), 0);
        let execute: extern "system" fn(This, u32, *const This) = unsafe { transmute(compute.slot(10)) };
        execute(compute.0, 1, &list.0);
        drain(Drain::Other);
    };
    let states = || [GRAPHICS, COMPUTE].map(|q| queue_state(host, q));

    // Work, then the refused barrier (target to shader read), then work.
    let mixed = title_list(COMPUTE_KIND);
    assert!(super::thin::is_front(mixed.0));
    write(&mixed, &WORDS[0], 1);
    barrier(&mixed, 0x4, 0x40);
    write(&mixed, &WORDS[1], 1);
    let before = states();
    let gate = QueueGate::new(host, COMPUTE, TIMEOUT);
    send(&mixed);
    let after = states();
    assert!(after[1].signalled > before[1].signalled, "the compute part was not submitted");
    assert!(after[0].signalled > before[0].signalled, "the refused part did not go to the graphics queue");
    assert_eq!(after[0].waited_for_other, after[1].signalled, "the direct part is behind the compute one");
    assert!(after[0].completed < after[0].signalled, "the direct part ran while the gate was closed");
    assert!(gate.is_closed(), "the test gate timed out");
    drop(gate);

    // A refused barrier first: no compute part, so no compute submission.
    let direct = title_list(COMPUTE_KIND);
    barrier(&direct, 0x40, 0x4);
    write(&direct, &WORDS[2], 1);
    let before = states();
    send(&direct);
    let after = states();
    assert_eq!(after[1].signalled, before[1].signalled, "an empty compute part was submitted");
    assert!(after[0].signalled > before[0].signalled);

    let deadline = Instant::now() + TIMEOUT;
    let word = |w: &GuestWords| w.word.load(Ordering::Acquire);
    while WORDS.iter().any(|w| word(w) != 1) && Instant::now() < deadline {
        pump();
        sleep(Duration::from_millis(1));
    }
    assert_eq!([0, 1, 2].map(|i| word(&WORDS[i])), [1; 3]);
    // SAFETY: a plain query of the host's device.
    unsafe { host.device.GetDeviceRemovedReason() }.expect("the card is still there");
}

#[test]
#[ignore = "requires BOGDY_DEFER_LISTS=0 and D3D12 enhanced barriers with two host queues"]
fn wait32_mask_on_guest_queues() {
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let host = host().expect("a D3D12 device with enhanced barriers");
    println!("D3D12 adapter: {}", adapter_name(host));
    assert!(!super::thin::on(), "set BOGDY_DEFER_LISTS=0 for direct host-list recording");
    assert!(late(), "test requires deferred submissions");
    assert_eq!(
        for_kind(COMPUTE_KIND),
        COMPUTE,
        "test requires separate host queues"
    );
    let consumer = queue(DIRECT);

    static LEGACY: GuestWords = GuestWords::new(0xabcd_0001);
    static NEWER: GuestWords = GuestWords::new(0xabcd_0001);
    submit_wait32(&consumer, false, &LEGACY, 0xffff);
    check_runs_once(host, &LEGACY, "legacy table masked EQUAL");
    submit_wait32(&consumer, true, &NEWER, 0xffff);
    check_runs_once(host, &NEWER, "newer table masked EQUAL");

    static CPU_PUBLISHED: GuestWords = GuestWords::new(0x0001_0000);
    let before = queue_state(host, GRAPHICS).signalled;
    submit_wait32(&consumer, false, &CPU_PUBLISHED, 0xffff);
    check_held(
        host,
        &CPU_PUBLISHED,
        before,
        "masked EQUAL with only high bits set",
    );
    CPU_PUBLISHED.word.store(0x1234_0001, Ordering::Release);
    check_runs_once(host, &CPU_PUBLISHED, "masked EQUAL after CPU publication");

    static WIDE: GuestWords = GuestWords::new(0x0000_0002_0000_0001);
    let wide_list = list(DIRECT, false);
    let wait: extern "system" fn(This, u64, u32, u64, u32) =
        unsafe { transmute(wide_list.slot(72)) };
    let reference = 0x0000_0001_0000_0001;
    wait(wide_list.0, WIDE.address(), EQUAL, reference, 0);
    WIDE.increment_after(&wide_list);
    let before = queue_state(host, GRAPHICS).signalled;
    submit(&consumer, &wide_list);
    check_held(host, &WIDE, before, "64-bit EQUAL with differing high bits");
    WIDE.word.store(reference, Ordering::Release);
    check_runs_once(host, &WIDE, "64-bit EQUAL after exact CPU publication");

    check_gpu_producer(host, &consumer);

    static ZERO_MASK: GuestWords = GuestWords::new(0xffff_ffff);
    let before = queue_state(host, GRAPHICS).signalled;
    submit_wait32(&consumer, false, &ZERO_MASK, 0);
    check_held(
        host,
        &ZERO_MASK,
        before,
        "zero mask with a nonzero reference",
    );
}

/// `BOGDY_SUBMIT_AHEAD_SPLIT`: lists taken from the title's go to the card in
/// more than one submission, in their order, and each runs once.
#[test]
#[ignore = "requires BOGDY_DEFER_LISTS=0 and D3D12 enhanced barriers"]
fn detached_lists_go_in_groups_and_in_order() {
    static WORDS: GuestWords = GuestWords::new(0);
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let host = host().expect("a D3D12 device with enhanced barriers");
    println!("D3D12 adapter: {}", adapter_name(host));
    assert!(!super::thin::on(), "set BOGDY_DEFER_LISTS=0 for direct host-list recording");
    assert!(late(), "test requires deferred submissions");
    let lists: Vec<GuestObject> = (1..=6u32)
        .map(|value| {
            let list = list(DIRECT, false);
            let write: extern "system" fn(This, u64, u32, u32, u32) = unsafe { transmute(list.slot(69)) };
            write(list.0, WORDS.address(), value, 0, 0);
            WORDS.increment_after(&list);
            assert_eq!(close(list.0), S_OK);
            list
        })
        .collect();
    let named: Vec<This> = lists.iter().map(|l| l.0).collect();
    let shape: Vec<(usize, bool)> = named.iter().map(|&l| (super::host_lists_of(l).len(), false)).collect();
    let before = queue_state(host, GRAPHICS).signalled;
    let gate = QueueGate::new(host, GRAPHICS, TIMEOUT);
    let (taken, order) = super::detach(&named);
    crate::host::sendprep::execute_detached_over(host, taken, order, &shape, GRAPHICS, 2);
    let sent = queue_state(host, GRAPHICS).signalled - before;
    assert!(gate.is_closed(), "the test gate timed out during submission");
    assert!(sent >= 2, "sent as one submission");
    assert_eq!(WORDS.count(), 0, "a list ran while the gate was closed");
    drop(gate);
    let deadline = Instant::now() + TIMEOUT;
    while WORDS.count() < 6 && Instant::now() < deadline {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(WORDS.count(), 6);
    assert_eq!(WORDS.word.load(Ordering::Acquire), 6, "the last list's write is the last");
    println!("6 lists in {sent} signals, run once each and in order");
}

/// `BOGDY_SUBMIT_EARLY`: a call's first lists sent on their own run before its
/// last ones, each once, and the title's signal behind the call comes last.
#[test]
#[ignore = "requires BOGDY_DEFER_LISTS=0 and D3D12 enhanced barriers"]
fn lists_sent_early_run_first_and_the_signal_comes_last() {
    static WORDS: GuestWords = GuestWords::new(0);
    let _guard = QUEUE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let host = host().expect("a D3D12 device with enhanced barriers");
    assert!(!super::thin::on(), "set BOGDY_DEFER_LISTS=0 for direct host-list recording");
    let consumer = queue(DIRECT);
    let completed = fence();
    let lists: Vec<GuestObject> = (1..=6u32)
        .map(|value| {
            let list = list(DIRECT, false);
            let write: extern "system" fn(This, u64, u32, u32, u32) = unsafe { transmute(list.slot(69)) };
            write(list.0, WORDS.address(), value, 0, 0);
            WORDS.increment_after(&list);
            assert_eq!(close(list.0), S_OK);
            list
        })
        .collect();
    let named: Vec<This> = lists.iter().map(|l| l.0).collect();
    let before = queue_state(host, GRAPHICS).signalled;
    let gate = QueueGate::new(host, GRAPHICS, TIMEOUT);
    let count = || [crate::host::started(), crate::host::early_parts(), crate::host::title_started()];
    let counted = count();
    let early = crate::submitearly::begin_in_test(consumer.0);
    early.send_part(&named[..2]);
    let execute: extern "system" fn(This, u32, *const This) = unsafe { transmute(consumer.slot(10)) };
    execute(consumer.0, 4, named[2..].as_ptr());
    drop(early);
    let slot = if crate::device::newer() { 16 } else { 14 };
    let signal: extern "system" fn(This, This, u64) -> crate::object::HRESULT = unsafe { transmute(consumer.slot(slot)) };
    assert_eq!(signal(consumer.0, completed.0, 7), S_OK);
    crate::submitahead::drain(crate::submitahead::Drain::Other);
    // One call of the title's, in two submissions, each in its place.
    if crate::submitahead::on() {
        let now = count();
        assert_eq!([now[0] - counted[0], now[1] - counted[1], now[2] - counted[2]], [2, 1, 1]);
    }
    assert!(crate::submitearly::still_on(), "the check of the order turned it off");
    assert!(gate.is_closed(), "the test gate timed out during submission");
    assert!(queue_state(host, GRAPHICS).signalled - before >= 2, "sent as one submission");
    assert_eq!(WORDS.count(), 0, "a list ran while the gate was closed");
    assert_eq!(crate::fence::value(completed.0), 0, "signalled before the lists ran");
    drop(gate);
    let deadline = Instant::now() + TIMEOUT;
    while crate::fence::value(completed.0) == 0 && Instant::now() < deadline {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(crate::fence::value(completed.0), 7);
    assert_eq!(WORDS.count(), 6, "each list runs once, before the signal");
    assert_eq!(WORDS.word.load(Ordering::Acquire), 6, "the last list's write is the last");
}

#[test]
fn masks_the_observed_word_only() {
    let word = 0x0000_0002_ABCD_0001_u64;
    use super::ValueWait;

    let wait = ValueWait {
        address: std::ptr::from_ref(&word) as u64,
        comparison: 3,
        reference: 1,
        mask: Some(0xffff),
    };
    assert!(wait.met());
    assert!(wait.holds_for(word));

    let unmasked_reference = ValueWait {
        reference: 0xABCD_0001,
        ..wait
    };
    assert!(!unmasked_reference.met());
    assert!(!unmasked_reference.holds_for(word));

    let zero_mask = ValueWait {
        mask: Some(0),
        ..wait
    };
    assert!(!zero_mask.holds_for(u64::MAX));
    let zero_reference = ValueWait {
        reference: 0,
        ..zero_mask
    };
    assert!(zero_reference.holds_for(u64::MAX));
}
