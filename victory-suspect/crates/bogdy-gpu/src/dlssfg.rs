//! Frame generation between the title's presented frames, by one of two
//! generators: NVIDIA's DLSS frame generation, through NVIDIA Streamline
//! ([`crate::streamline`]), or AMD's FSR frame generation
//! ([`crate::fsrfg`]). How many frames are generated to each of
//! the title's (none, or one, two or three: 2x to 4x) and by which
//! generator are asked for at any time ([`ask`], [`ask_generator`], from the
//! layer's settings: at the start and from its menu), within what the
//! generator offers ([`offered`]: DLSS up to three, FSR one); off until
//! asked. Unless one is named, DLSS generates where Streamline is loaded
//! and offers it, else FSR where AMD's runtime does. Either generator works
//! with either of the layer's upscalers: both answer the title's upscaler
//! dispatch, which gives frame generation its inputs.
//!
//! The two differ in who shows the frames. With DLSS, Streamline does: the
//! swap chain is its proxy, a frame's camera and inputs are given to it
//! ([`streamline_frame`]) and the title's present, made as it always is,
//! becomes the generated frames and the title's own, each shown at its time
//! by Streamline's pacing. With FSR the layer does: the context is made and
//! driven through AMD's runtime ([`crate::ffx`]), it writes into pictures of
//! ours, and a thread of ours shows them (below). Both need the same three
//! things of each of the title's frames:
//!
//! - its depth and motion vectors, which the title names in its upscaler
//!   dispatch and may write again before its present: [`dispatched`] copies
//!   them, in the title's list where the dispatch stands, into textures of
//!   ours;
//! - its camera, read from the title's viewport record at the same point
//!   (through what `apps/bogdy` set with [`set_camera_source`]);
//! - its final picture, which is what the title presents: [`present`].
//!
//! The title records a frame's dispatch, submits its lists and presents on
//! different threads, and it records the next frame while this one is still
//! to be presented; so what [`dispatched`] gathers waits by title list until
//! that list is submitted ([`submitted`], on the thread that also presents).
//!
//! With FSR, at a present the frames between the last picture and this one
//! are generated on a list of ours and the first is shown at once; the others
//! and the title's own picture, kept in a texture of ours, are shown at
//! even steps of the title's frame time by a thread of ours ([`pacer`]).
//! An early next present waits for the kept picture before reusing its textures.
//!
//! Where the title presents more planes than its picture (`crate::planes`:
//! its interface, of another size), frames are generated from the picture
//! alone, at its own size. The other planes are copied into textures of
//! ours at the present, since the title draws into its own again before
//! the last of the frame's pictures is shown, and every picture shown is
//! drawn over the window with those copies blended over it: the generated
//! ones carry the interface of the frame they lead up to, and no interface
//! goes through the generation.
//!
//! A count asked for is taken at the title's next present ([`switch`]),
//! the one point where nothing of ours is between two of its frames but
//! what still waits to be shown of the last, which every present catches
//! up with:
//!
//! - FSR on: the presenting side ([`Presenting`]) is made there and the
//!   pacer started; inputs gathered before are let go, so the first frame
//!   generated to is one whose dispatch was copied after; the context is
//!   made at the first frame with inputs;
//! - FSR off: what waits of the last frame is caught up with, our lists are
//!   retired as their fences complete, and the presenting side, our pictures and
//!   input copies are released; the title's presents go the plain way, as
//!   in a run that never had frame generation;
//! - DLSS on, off, or from one count to another: Streamline is given the
//!   new options ([`crate::streamline::dlssg`]); it keeps its resources
//!   while off;
//! - from one generator to the other: the one before goes off first, then
//!   the other comes on as above; the generation starts anew.
//!
//! FSR given up after failures ([`give_up`]) goes off at the next
//! present and stays off: a count asked of it later is not taken, and
//! [`offered`] says why. A context AMD's runtime refuses to make is not
//! asked of it again for the same picture, render size and flags; FSR
//! steps aside meanwhile, and DLSS does not take over.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_QUERY_HEAP_DESC, D3D12_QUERY_HEAP_TYPE_TIMESTAMP, D3D12_QUERY_TYPE_TIMESTAMP,
    D3D12_RANGE, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATES, ID3D12CommandAllocator, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12QueryHeap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, IDXGISwapChain3};
use windows::core::Interface;

use crate::host::{Host, HostList, transition};
use crate::object::This;

mod live;
pub use live::{Backend, Blocked, Cap, DlssStack, Live, live};
pub(crate) use live::OBSERVED;
use live::Refusal;

/// The most frames generated to one of the title's (a 4x rate).
const MOST_GENERATED: u32 = 3;
/// On an NVIDIA card up to five (6x, as V2.1), where Streamline offers it
/// (RTX 50); it steps down where the driver refuses.
const MOST_GENERATED_NVIDIA: u32 = 5;

/// The most frames ever asked for on a card ([`MOST_GENERATED_NVIDIA`] on
/// NVIDIA's alone).
const fn most_generated(nvidia: bool) -> u32 {
    if nvidia { MOST_GENERATED_NVIDIA } else { MOST_GENERATED }
}

/// The state our input copies are in between the lists that use them.
const INPUT_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// The state our pictures (the kept frame and the generated ones) are in
/// between the lists that use them: the two they are shown from, a copy
/// where a picture has the window's size and nothing lies over it, a draw
/// where not.
const PICTURE_REST: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

/// The state our copies of the planes over the picture are in between the
/// lists that use them: the one they are drawn from.
const OVER_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

/// Evaluations that fail in a row before a generator is given up for the
/// run.
const FAILURES_TO_GIVE_UP: u32 = 8;

/// The frames FSR generates to one of the title's: the one between two of
/// them (`frame-interpolation.md`).
const FSR_MOST: u32 = 1;

/// What generates the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generator {
    /// NVIDIA's, through Streamline ([`crate::streamline`]), which also
    /// shows the frames.
    Dlss,
    /// AMD's, through its FidelityFX runtime ([`crate::fsrfg`]).
    Fsr,
}

impl Generator {
    const BOTH: [Generator; 2] = [Generator::Dlss, Generator::Fsr];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Generator::Dlss => "DLSS",
            Generator::Fsr => "FSR",
        }
    }
}

/// The count last given to [`ask`].
static ASKED: AtomicU32 = AtomicU32::new(0);

/// [`ask`] has been called: the settings, read before the host device is
/// made (`apps/bogdy` `run`), have said whether frames are generated at the
/// start ([`asked_at_start`]).
static TOLD: AtomicBool = AtomicBool::new(false);

/// The generator last given to [`ask_generator`]: 1 DLSS, 2 FSR, 3 XeSS,
/// 0 the default.
static ASKED_GENERATOR: AtomicU32 = AtomicU32::new(0);

/// [`prepare`]'s findings by generator: the most frames it generates to one
/// of the title's, or why it is not there.
static OFFERED: [OnceLock<Result<u32, Refusal>>; 2] = [OnceLock::new(), OnceLock::new()];

/// The versions of FSR frame generation AMD's runtime offers on the card,
/// newest first; and the one it runs for the last context made.
static FSR_VERSIONS: OnceLock<Vec<String>> = OnceLock::new();
static FSR_RUNS: Mutex<Option<String>> = Mutex::new(None);

/// Why a generator was given up for the run, once it was.
static GAVE_UP: [OnceLock<String>; 2] = [OnceLock::new(), OnceLock::new()];

/// `SUSPECT_FG_HANG_FALLBACK` (on; `0` turns it off): frame generation goes
/// off for the rest of the run when the card stops answering while DLSS
/// generates. Seen once (an RTX 4090, v1.0.0, first start, HDR on): right
/// after Streamline's flip metering logged "FC feedback: 1", every frame of
/// ours took the card exactly ten seconds, for twelve minutes, until Windows
/// ended the game as not responding. The cause is not known; frame
/// generation off is the one change that leaves the player a game. The
/// relay ([`card_stalled`]) tells of each wait on the card.
static HUNG: OnceLock<u64> = OnceLock::new();

/// A wait on the card this long counts as a stall; [`STALLS_TO_STOP`] of
/// them within [`STALL_WINDOW`] while DLSS generates stop it. Normal play
/// never waits a second (the card waits warn from one).
const STALL_MS: u64 = 4_000;
const STALLS_TO_STOP: u32 = 2;
const STALL_WINDOW: Duration = Duration::from_secs(60);

/// `SUSPECT_FG_GAP_RESET_MS` (100; `0` turns it off): a present with inputs
/// that comes more than this, or three usual intervals, after the one before
/// it starts the generation's history anew, as LARP More Better does
/// (542dfac3). Without it a hitch while driving (65 ms to over a second in the
/// testers' logs) has the generator move things across the whole jump, which
/// shows as ghosting.
fn gap_reset_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| {
        let ms = bogdy_core::switches::var("SUSPECT_FG_GAP_RESET_MS").and_then(|v| v.trim().parse().ok()).unwrap_or(100);
        tracing::info!(ms, "frame generation: history starts anew after a present gap (SUSPECT_FG_GAP_RESET_MS, 0 off)");
        ms
    })
}

/// Presents whose history was started anew for a gap, by generator.
pub(crate) static GAP_RESETS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The time of the last present with inputs and the usual interval between
/// them (µs), by generator.
static LAST_INPUTS_US: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static USUAL_US: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether the present with inputs at `now_us` comes after a gap: more than
/// `floor_ms`, and more than three `usual` intervals, since `last` (both
/// updated; a gap is not learnt as usual). Never with `floor_ms` 0 or on the
/// first present.
fn history_gap(last: &AtomicU64, usual: &AtomicU64, now_us: u64, floor_ms: u64) -> bool {
    let before = last.swap(now_us, Relaxed);
    if floor_ms == 0 || before == 0 {
        return false;
    }
    let interval = now_us.saturating_sub(before);
    let typical = usual.load(Relaxed);
    if interval > (floor_ms * 1000).max(typical.saturating_mul(3)) {
        return true;
    }
    usual.store(if typical == 0 { interval } else { (typical * 7 + interval) / 8 }, Relaxed);
    false
}

/// [`history_gap`] for `generator`'s present now, counted.
fn present_gap(generator: Generator) -> bool {
    let i = generator.index();
    let gap = history_gap(&LAST_INPUTS_US[i], &USUAL_US[i], crate::host::now_us(), gap_reset_ms());
    GAP_RESETS[i].fetch_add(u64::from(gap), Relaxed);
    gap
}

/// Puts `now` in `slot`; whether it differs from what was there (not on the
/// first).
fn differs<T: PartialEq>(slot: &Mutex<Option<T>>, now: T) -> bool {
    let mut held = held(slot);
    let was = held.replace(now);
    was.is_some() && was.as_ref() != held.as_ref()
}

/// The host skipped a present after the frame was drawn (its swap chain
/// could not be resized, or a back buffer not had): the next frame's history
/// must not reach back over it, as LARP More Better (1d24bd6c) and LMB do.
pub(crate) fn present_skipped() {
    *held(&SL_EARLIER) = None;
    if let Some(p) = held(&PRESENTING).as_mut() {
        p.anew = true;
    }
}

fn hang_fallback_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !bogdy_core::switches::var("SUSPECT_FG_HANG_FALLBACK")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

/// Whether a stall at `now` is the one that stops frame generation, given
/// the earlier stalls kept in `stalls` (oldest first; kept to the window).
fn stall_stops(stalls: &mut VecDeque<Instant>, now: Instant) -> bool {
    while stalls.front().is_some_and(|&t| now.saturating_duration_since(t) > STALL_WINDOW) {
        stalls.pop_front();
    }
    stalls.push_back(now);
    stalls.len() >= STALLS_TO_STOP as usize
}

/// A wait of the layer's on the card took `ms` (the relay, `crate::host`).
pub(crate) fn card_stalled(ms: u64) {
    if ms < STALL_MS || HUNG.get().is_some() || running() != Some(Generator::Dlss) || !hang_fallback_on() {
        return;
    }
    static STALLS: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());
    let stop = stall_stops(&mut held(&STALLS), Instant::now());
    tracing::warn!(ms, stop, "DLSS frame generation: the card did not answer for {ms} ms while it generated");
    if stop && HUNG.set(ms).is_ok() {
        tracing::error!(
            ms,
            "DLSS frame generation: off for the rest of the run, the card stopped answering while it generated \
             (SUSPECT_FG_HANG_FALLBACK=0 keeps it on)"
        );
    }
}
/// Frame generation does without [`prepare`] only where the layer does not
/// answer the title's upscaler.
const NO_UPSCALER: &str =
    "the layer does not answer the title's upscaler, and the frame's depth and motion vectors come from its dispatch";

const NO_CAMERA_HOOK: &str = "no hook for this build (the title's viewport records): no camera";

/// `generator` can generate in this run.
fn can(generator: Generator) -> bool {
    GAVE_UP[generator.index()].get().is_none() && matches!(OFFERED[generator.index()].get(), Some(Ok(_)))
}

/// The most frames `generator` can generate to one of the title's, or why
/// it cannot in this run.
fn offered_by(generator: Generator) -> Result<u32, String> {
    if let Some(why) = GAVE_UP[generator.index()].get() {
        return Err(format!("given up for the rest of the run: {why}"));
    }
    OFFERED[generator.index()]
        .get()
        .map_or_else(|| Err(NO_UPSCALER.to_owned()), |found| found.clone().map_err(|refusal| refusal.why))
        .map(|most| most_now(generator, most))
}

/// The most frames DLSS generates to one of the title's, the highest
/// Streamline has said with its frame generation on (0: not said yet).
/// [`prepare`] asks before the swap chain is made, when Streamline may not
/// know. Only ever raised ([`raise_most`]), while an explicit driver step-down
/// cap (`streamline::stepped_down_max`) acts as a hard ceiling.
static DLSS_MOST: AtomicU32 = AtomicU32::new(0);

/// [`DLSS_MOST`] was said with frames generated, so it is the card's answer
/// and not the 1 Streamline can say before it has started.
static DLSS_MOST_SETTLED: AtomicBool = AtomicBool::new(false);

/// Takes `most`, a count Streamline just said, into `known` only where it
/// is more: a transient 1 (or 0) on resume or on a first poll never lowers
/// a 4x it said before.
fn raise_most(known: &AtomicU32, most: u32) {
    known.fetch_max(most, Relaxed);
}

/// `offered`, what [`prepare`] found for `generator`, or for DLSS what
/// Streamline has said since (capped only if Streamline explicitly stepped down).
fn most_now(generator: Generator, offered: u32) -> u32 {
    let base = most_for(generator, offered, DLSS_MOST.load(Relaxed));
    match (generator, crate::streamline::stepped_down_max()) {
        (Generator::Dlss, Some(cap)) => base.min(cap),
        _ => base,
    }
}

/// For DLSS the more of `offered` and `said` (what Streamline has said,
/// 0 not yet), held to [`MOST_GENERATED_NVIDIA`]: a later lower report never takes
/// back an offered multiplier. For FSR `offered`.
fn most_for(generator: Generator, offered: u32, said: u32) -> u32 {
    match generator {
        Generator::Dlss => offered.max(said).min(MOST_GENERATED_NVIDIA),
        Generator::Fsr => offered,
    }
}

/// The generator that generates on this PC ([`pick`]).
fn chosen() -> Generator {
    pick(ASKED_GENERATOR.load(Relaxed), can(Generator::Dlss), can(Generator::Fsr), crate::xefg::failed())
}

/// The generator Auto would choose, even while a specific one is requested.
pub fn default_generator() -> Generator {
    pick(0, can(Generator::Dlss), can(Generator::Fsr), crate::xefg::failed())
}

/// The generator for this PC: the one named (`asked`: 1 DLSS, 2 FSR) where
/// it can generate; else (none named, XeSS named but not presenting, or the
/// named one not there) DLSS where it can, else FSR where it can. After
/// XeSS's swap chain could not be made (`xess_failed`) it is FSR: Streamline
/// was then left off the swap chain. Where neither can, the named one, for
/// [`offered`] to say why.
fn pick(asked: u32, dlss: bool, fsr: bool, xess_failed: bool) -> Generator {
    if xess_failed {
        return Generator::Fsr;
    }
    match asked {
        1 if dlss || !fsr => Generator::Dlss,
        2 if fsr || !dlss => Generator::Fsr,
        _ if !dlss && fsr => Generator::Fsr,
        _ => Generator::Dlss,
    }
}

/// The generator that generates when frames are asked for, and the most
/// frames it can generate to one of the title's (DLSS 1 to 3, FSR 1); or
/// why there is no frame generation in this run (no upscaler of the
/// layer's, no camera hook, no Streamline, no AMD runtime, given up after
/// failures, ...).
pub fn offered() -> Result<(Generator, u32), String> {
    let generator = chosen();
    offered_by(generator).map(|most| (generator, most)).map_err(|why| {
        if ASKED_GENERATOR.load(Relaxed) == 0 {
            let fsr = offered_by(Generator::Fsr).err().unwrap_or_default();
            format!("DLSS: {why}; FSR: {fsr}")
        } else {
            format!("{}: {why}", generator.name())
        }
    })
}

/// Asks for `count` frames generated to each of the title's (0: off), from
/// any thread at any time; taken at the title's next present. What will be
/// generated: `count` within what [`offered`] says, 0 where it offers none.
pub fn ask(count: u32) -> u32 {
    ASKED.store(count.min(most_generated(crate::vendor::is_nvidia())), Relaxed);
    TOLD.store(true, Relaxed);
    wanted().1
}

/// The count asked for so far, for the host device's making: whether this
/// start loads Streamline (`crate::host`, `SUSPECT_STREAMLINE_LAZY`). `None`
/// while nothing has asked (a host made before the settings are read, or
/// by a tool): Streamline is then loaded, as in 1.0.0.
pub(crate) fn asked_at_start() -> Option<u32> {
    TOLD.load(Relaxed).then(|| ASKED.load(Relaxed))
}

/// For the menu: frames asked for now would be generated by DLSS only after
/// a restart, Streamline having been left out of this start
/// ([`crate::streamline::left_out`]); by the generator asked for now.
pub fn turning_on_waits_for_restart() -> bool {
    waits_for_streamline(
        crate::streamline::left_out(),
        true,
        ASKED_GENERATOR.load(Relaxed),
        can(Generator::Fsr),
        crate::xefg::failed(),
    )
}

/// For the menu: generator `which` (as [`ask_generator`] takes it) would
/// generate by DLSS only after a restart while frames are asked for.
pub fn generator_waits_for_restart(which: Option<u32>) -> bool {
    let generator = match which {
        Some(n @ (1..=3)) => n,
        _ => 0,
    };
    waits_for_streamline(crate::streamline::left_out(), asked() > 0, generator, can(Generator::Fsr), crate::xefg::failed())
}

/// Streamline left out of this start (`left_out`), frames asked for
/// (`generating`), and generator `generator` (0 the default, 3 XeSS, which
/// has a restart rule of its own and no Streamline) that would be DLSS were
/// Streamline there ([`pick`]): FSR, where it is named and there, still
/// generates at once, as it did.
fn waits_for_streamline(left_out: bool, generating: bool, generator: u32, fsr: bool, xess_failed: bool) -> bool {
    left_out && generating && generator != 3 && pick(generator, true, fsr, xess_failed) == Generator::Dlss
}

/// Asks for a generator (1 DLSS, 2 FSR, 3 XeSS; `None`: the default, DLSS
/// where it can generate, else FSR), from any thread at any time; taken at the
/// title's next present (XeSS is picked up at startup by [`crate::xefg`]).
pub fn ask_generator(which: Option<u32>) {
    ASKED_GENERATOR.store(
        match which {
            Some(n @ (1..=3)) => n,
            _ => 0,
        },
        Relaxed,
    );
}

/// Multiplier (`2..=4`) requested via `settings.ini` when `frame_generator = xess`
/// (`3`) and `frame_generation` is non-zero (XeSS takes three generated at
/// most), else `0`.
pub(crate) fn asked_xess_multiplier() -> u32 {
    if ASKED_GENERATOR.load(Relaxed) != 3 {
        return 0;
    }
    let generated = ASKED.load(Relaxed);
    if generated > 0 { generated.min(MOST_GENERATED) + 1 } else { 0 }
}

/// Intel's swap chain presents in this run: the generator and multiplier
/// were fixed when it was made.
pub fn xess_presents() -> bool {
    crate::xefg::presents()
}

/// XeSS frame generation was asked for and could not start in this run
/// (its libraries, or the card): FSR's generates in its place.
pub fn xess_failed() -> bool {
    crate::xefg::failed()
}

/// XeSS is the generator asked for, whether or not it could start.
pub fn xess_asked() -> bool {
    ASKED_GENERATOR.load(Relaxed) == 3
}

fn unavailable_status(why: &str) -> String {
    use bogdy_core::i18n::{format, known};
    // "DLSS: why; FSR: why", each reason in the menu's language if it is ours.
    let said = |part: &str| match part.split_once(": ") {
        Some((name @ ("DLSS" | "FSR"), why)) => std::format!("{name}: {}", known("status.why", why)),
        _ => known("status.why", part).to_owned(),
    };
    let mut parts = why.split("; ");
    if let Some((code, advice)) = parts
        .next()
        .and_then(|first| first.strip_prefix("DLSS: "))
        .and_then(|s| s.strip_prefix(crate::streamline::SUPPORT_RESULT))
        .and_then(|s| s.split_once(" - "))
    {
        let first = format("status.fg_dlss_error", &[&code, &known("status.why", advice)]);
        return std::iter::once(first).chain(parts.map(said)).collect::<Vec<_>>().join("; ") + ".";
    }
    let why = why.split("; ").map(said).collect::<Vec<_>>().join("; ");
    format("status.not_there", &[&why])
}

/// For the settings menu: how frame generation stands against what was
/// asked for, and which generator generates; empty while none is asked for.
pub fn status() -> String {
    use bogdy_core::i18n::{format, text};
    if crate::xefg::presents() {
        let mut said = vec![match crate::xefg::status() {
            Some((version, shown)) => format("status.fg_xess_on", &[&version, &shown]),
            None => text("status.fg_xess_waiting").to_owned(),
        }];
        if let Some((requested, cap)) = crate::xefg::capped() {
            said.push(format("status.fg_xess_cap", &[&requested, &cap]));
        }
        if ASKED_GENERATOR.load(Relaxed) != 3 {
            said.push(text("status.fg_xess_restart").to_owned());
        }
        // The player's MFG Unlocker was left out for XeSS: one generator at a time.
        if crate::streamline::mfg_unlocker_held_for_xess() {
            said.push(text("status.fg_mfg_unlocker_xess").to_owned());
        }
        return said.join(" ");
    }
    let asked = asked();
    if asked == 0 {
        return String::new();
    }
    if let Some(ms) = HUNG.get() {
        return format("status.fg_hang_off", &[&format_args!("{:.0}", *ms as f64 / 1000.0)]);
    }
    let mut said = Vec::new();
    // XeSS asked for but not presenting: another generator stands in.
    if ASKED_GENERATOR.load(Relaxed) == 3 {
        said.push(text(if crate::xefg::failed() { "status.fg_xess_failed" } else { "status.fg_xess_next" }).to_owned());
        if crate::streamline::mfg_unlocker_held_for_xess() {
            said.push(text("status.fg_mfg_unlocker_xess").to_owned());
        }
    }
    let (generator, most) = match offered() {
        Ok(found) => found,
        Err(why) => {
            said.push(unavailable_status(&why));
            return said.join(" ");
        }
    };
    // The layer's upscaler, whose dispatch gives the inputs: as the title
    // was last told, without fixing what it is told first.
    if !crate::dlss::on() {
        return text("status.fg_needs_upscaler").to_owned();
    }
    let count = asked.min(most);
    let active = (running(), generated_each()) == (Some(generator), count);
    if generator == Generator::Dlss {
        let mut said = dlss_status(asked, most, active.then(|| SL_PRESENTS.load(Relaxed)));
        // The player's own MFG Unlocker (`SUSPECT_MFG_UNLOCKER`) lifts NVIDIA's limits: said as unofficial.
        if crate::streamline::mfg_unlocker_loaded() {
            said.push(' ');
            said.push_str(text("status.fg_mfg_unlocker"));
        }
        return said;
    }
    said.push(if active {
        format("status.fg_fsr_active", &[&std::format!("FSR {}", fsr_version()), &(count + 1)])
    } else {
        format("status.fg_next_present", &[&generator.name()])
    });
    if asked > most {
        said.push(format("status.fg_most", &[&(most + 1)]));
    }
    if active && generator == Generator::Fsr && IDLE.load(Relaxed) >= IDLE_SAID {
        said.push(format("status.fg_idle", &[&text(match IDLE_WHY.load(Relaxed) {
            1 => "status.fg_idle_dispatch",
            2 => "status.fg_idle_camera",
            3 => "status.fg_idle_read_back",
            _ => "status.fg_idle_failed",
        })]));
    }
    said.join(" ")
}

/// XeSS frame generation's most on a card not Intel's: Intel holds it to
/// one generated frame (2x; [`crate::xefg::capped`]), and this edition runs
/// on NVIDIA's cards alone.
const XESS_MOST: u32 = 1;

/// The most frames `generator` (1 DLSS, 2 FSR, 3 XeSS; `None`: the default,
/// DLSS where it can generate, else FSR) can generate to one of the title's on
/// this card, as far as is known before it runs: the menu offers no
/// multiplier above it.
pub fn card_most(generator: Option<u32>) -> u32 {
    let dlss = card_most_of(
        crate::vendor::nvidia_arch(),
        can(Generator::Dlss),
        DLSS_MOST.load(Relaxed),
        crate::streamline::mfg_unlocker_loaded(),
        crate::streamline::stepped_down_max(),
    );
    match generator {
        Some(2) => FSR_MOST,
        Some(3) => XESS_MOST,
        Some(_) => dlss,
        None if dlss_possible() => dlss,
        None => FSR_MOST,
    }
}

/// DLSS's most on a card of generation `arch`: up to five (6x) on RTX 50,
/// one on RTX 40, none of the card's own before them. More where Streamline
/// has said more (`said`) or the MFG Unlocker is loaded (`unlocker`, three:
/// 4x), at least one where Streamline offers frame generation on this PC
/// (`ready`: on RTX 20 and 30, a package that adds it), and never above a
/// count Streamline stepped down to (`cap`).
fn card_most_of(arch: Option<crate::vendor::NvArch>, ready: bool, said: u32, unlocker: bool, cap: Option<u32>) -> u32 {
    let native = match arch {
        Some(a) if a.multi_frame() => MOST_GENERATED_NVIDIA,
        Some(a) if a.dlss_fg() => 1,
        _ => 0,
    };
    let mut most = native.max(said).max(if unlocker { MOST_GENERATED } else { 0 });
    if ready {
        most = most.max(1);
    }
    cap.map_or(most, |cap| most.min(cap)).min(MOST_GENERATED_NVIDIA)
}

/// DLSS frame generation can run on this PC: Streamline offers it, or,
/// before it was asked, the card has it of its own (RTX 40 and newer).
pub fn dlss_possible() -> bool {
    match OFFERED[Generator::Dlss.index()].get() {
        Some(Ok(_)) => GAVE_UP[Generator::Dlss.index()].get().is_none(),
        Some(Err(_)) => false,
        None => crate::vendor::nvidia_arch().is_some_and(crate::vendor::NvArch::dlss_fg),
    }
}

/// How frame generation stands this moment ([`crate::running`]): the
/// generator that presents its frames and the multiplier it was given (what
/// reaches the screen is counted by [`crate::metrics::generation`]).
pub(crate) fn standing() -> crate::running::State {
    use crate::running::State;
    use bogdy_core::i18n::text;
    if let Some((version, shown)) = crate::xefg::status() {
        return State::On(format!("XeSS {version}  \u{00B7}  {shown}x"));
    }
    if crate::xefg::presents() {
        return State::Held(text("running.why.starting").to_owned());
    }
    if let (Some(generator), each @ 1..) = (running(), generated_each()) {
        let mut said = format!("{}  \u{00B7}  {}x", generator.name(), each + 1);
        if generator == Generator::Dlss && crate::streamline::mfg_unlocker_loaded() {
            said.push_str("  \u{00B7}  MFG Unlocker");
        }
        return State::On(said);
    }
    if asked() == 0 {
        return State::Off;
    }
    let why = if !crate::dlss::on() {
        "running.why.needs_upscaler"
    } else {
        match offered() {
            Ok(_) => "running.why.starting",
            Err(_) if chosen() == Generator::Dlss && crate::vendor::nvidia_arch().is_some_and(|a| a.pre_ada()) => {
                "running.why.fg_needs_rtx40"
            }
            Err(_) => "running.why.fg_unavailable",
        }
    };
    State::Held(text(why).to_owned())
}

/// The version of FSR frame generation that runs: the one AMD's runtime
/// named for the last context made, else the newest it offers, which it
/// makes unless told otherwise.
fn fsr_version() -> String {
    held(&FSR_RUNS).clone().unwrap_or_else(|| {
        FSR_VERSIONS.get().and_then(|v| v.first()).map_or_else(|| "?".to_owned(), |v| format!("{v} (offered)"))
    })
}

/// What was asked for.
fn asked() -> u32 {
    ASKED.load(Relaxed)
}

/// The generator asked for, and the count asked for within what it offers.
/// 0 (FSR's, which turns the layer's generation off) while Intel's swap
/// chain (`crate::xefg`, taken at startup) presents or is still to be made:
/// one generator at a time. Where it is not there, another stands in
/// ([`pick`]).
fn wanted() -> (Generator, u32) {
    if crate::xefg::presents() || (ASKED_GENERATOR.load(Relaxed) == 3 && !crate::xefg::declined()) {
        return (Generator::Fsr, 0);
    }
    let generator = chosen();
    if HUNG.get().is_some() {
        return (generator, 0);
    }
    match OFFERED[generator.index()].get() {
        Some(Ok(most)) if can(generator) => (generator, asked().min(most_now(generator, *most))),
        _ => (generator, 0),
    }
}

/// Whether FSR frame generation shown by the layer itself is asked for now (not
/// through AMD's swap chain, `SUSPECT_FSR_FG_PROXY`): where the window's swap
/// chain may go on the presents' own queue ([`crate::show_queue`]).
pub(crate) fn fsr_shown_by_us() -> bool {
    !crate::fsrfg_proxy::proxy_asked() && matches!(wanted(), (Generator::Fsr, n) if n != 0)
}

/// Whether DLSS Frame Generation through Streamline is currently requested.
pub(crate) fn dlss_wanted() -> bool {
    dlss_wanted_count() != 0
}

/// Whether FSR frame generation is asked for and can run, also before the
/// present that starts it.
pub(crate) fn fsr_wanted() -> bool {
    selected(wanted()) == Some(Generator::Fsr)
}

/// Requested DLSS frames per real frame, limited to what the runtime offers.
pub(crate) fn dlss_wanted_count() -> u32 {
    if crate::xefg::on() {
        return 0;
    }
    match wanted() {
        (Generator::Dlss, count) => count,
        (Generator::Fsr, _) => 0,
    }
}

/// The frames generated to each of the title's as of its last present (0:
/// off), and the generator (its index and one; 0: off). A stopped side
/// can still own in-flight submissions.
static GENERATED_EACH: AtomicU32 = AtomicU32::new(0);
static RUNNING: AtomicU32 = AtomicU32::new(0);

/// The frames generated to each of the title's now (0: off).
pub fn generated_each() -> u32 {
    GENERATED_EACH.load(Relaxed)
}

/// Frames are generated now, by the layer's generator or Intel's swap chain.
pub fn generating() -> bool {
    generated_each() > 0 || crate::xefg::status().is_some()
}

/// The generator that generates now.
pub fn running() -> Option<Generator> {
    Generator::BOTH.into_iter().find(|g| g.index() as u32 + 1 == RUNNING.load(Relaxed))
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's camera for the frame it is drawing: its camera matrix (rows
/// right, up, back and position in the world; a point of the camera's
/// space times the matrix is the point in the world) and its projection's
/// near and far distance, vertical field of view in degrees and aspect.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub matrix: [[f32; 4]; 4],
    pub near: f32,
    pub far: f32,
    pub fov_degrees: f32,
    pub aspect: f32,
}

static CAMERA_SOURCE: OnceLock<fn() -> Option<Camera>> = OnceLock::new();

/// Sets what reads the title's camera on the thread that records its
/// upscaler dispatch. Without one no frame is generated.
pub fn set_camera_source(source: fn() -> Option<Camera>) {
    let _ = CAMERA_SOURCE.set(source);
}

/// Asks each generator whether it is there, and keeps the answers for
/// [`offered`]: Streamline, set up when the host device was made, and AMD's
/// runtime, once [`crate::ffx::prepare`] loaded it. The lines to print:
/// each generator's answer, and what frame generation starts with.
pub fn prepare() -> Vec<String> {
    let mut lines = Vec::new();
    for generator in Generator::BOTH {
        let found = OFFERED[generator.index()]
            .get_or_init(|| match generator {
                Generator::Dlss => available_dlss(),
                Generator::Fsr => available_fsr(),
            })
            .clone();
        let name = generator.name();
        lines.push(match found {
            Ok(most) => format!(
                "frame generation by {name} available: at most {most} generated to each frame of the title ({}x){}",
                most + 1,
                match generator {
                    Generator::Dlss => String::new(),
                    Generator::Fsr => format!("; versions {}", FSR_VERSIONS.get().map_or(String::new(), |v| v.join(", "))),
                }
            ),
            Err(refusal) => format!("frame generation by {name} not there: {}", refusal.why),
        });
    }
    let ((generator, start), asked) = (wanted(), asked());
    let name = generator.name();
    lines.push(format!(
        "frame generation {}; changed in the layer's menu, made at the first present it is on for",
        match start {
            0 => "off at the start".to_owned(),
            n if n < asked => format!("by {name} at the start, {n} generated to each frame ({}x; asked {}x)", n + 1, asked + 1),
            n => format!("by {name} at the start, {n} generated to each frame ({}x)", n + 1),
        },
    ));
    lines
}

/// The most frames DLSS generates to one of the title's, or why it is not
/// there: Streamline with its frame generation, which it loads only on a
/// card and driver that support it.
fn available_dlss() -> Result<u32, Refusal> {
    if !crate::streamline::active() {
        let why = crate::streamline::status().unwrap_or_else(|| "Streamline is not set up".to_owned());
        return Err(Refusal { blocked: live::dlss_blocked(), why });
    }
    if CAMERA_SOURCE.get().is_none() {
        return Err(Refusal { blocked: Blocked::GameBuild, why: NO_CAMERA_HOOK.to_owned() });
    }
    // The MFG Unlocker (the player's own DLL, `SUSPECT_MFG_UNLOCKER`) generates
    // past what Streamline reports for the card (#198): up to 6x on NVIDIA,
    // as its V1.7 says for RTX 40. A count the driver refuses still steps down
    // (`streamline::stepped_down_max`).
    if crate::streamline::mfg_unlocker_loaded() {
        return Ok(most_generated(crate::vendor::is_nvidia()));
    }
    // One until Streamline says more ([`DLSS_MOST`]).
    Ok(crate::streamline::dlssg_state().map_or(1, |(_, _, most)| most.clamp(1, most_generated(crate::vendor::is_nvidia()))))
}

/// The most frames FSR generates to one of the title's, or why it is not
/// there: AMD's runtime, and a version of its frame generation for the card.
fn available_fsr() -> Result<u32, Refusal> {
    crate::ffx::prepare().map_err(|why| Refusal {
        blocked: Blocked::NotInstalled,
        why: format!("AMD's FidelityFX runtime is not there: {why}"),
    })?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(Refusal { blocked: Blocked::GameBuild, why: NO_CAMERA_HOOK.to_owned() });
    }
    let versions: Vec<String> = crate::ffx::versions(crate::ffx::CREATE_FRAMEGENERATION).into_iter().map(|(_, name)| name).collect();
    if versions.is_empty() {
        return Err(Refusal {
            blocked: Blocked::Unsupported("FSR frame generation is not supported on this GPU."),
            why: "AMD's FidelityFX runtime offers no frame generation on this card".to_owned(),
        });
    }
    let _ = FSR_VERSIONS.set(versions);
    Ok(FSR_MOST)
}

/// What the layer's answer to the title's upscaler dispatch (DLSS's or
/// FSR's) knows of the frame.
pub(crate) struct Dispatched {
    /// The title's depth and motion vector textures.
    pub depth: This,
    pub vectors: This,
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// As passed to the upscaler, in render pixels.
    pub jitter: [f32; 2],
    pub reset: bool,
    /// The two plane distances of the description (the title swaps them
    /// when its depth is inverted) and its vertical field of view, radians.
    pub planes: [f32; 2],
    pub fov: f32,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub vectors_at_output: bool,
}

/// Our copies of a frame's depth and motion vectors. Whoever names them in
/// a list holds a share until the list has run.
struct InputCopies {
    depth: ID3D12Resource,
    vectors: ID3D12Resource,
    made_for: [D3D12_RESOURCE_DESC; 2],
}

/// A frame's inputs, from its dispatch to its present.
struct Inputs {
    copies: Arc<InputCopies>,
    render: [u32; 2],
    /// The part of the motion vector texture the frame uses.
    vectors_size: [u32; 2],
    vectors_scale: [f32; 2],
    jitter: [f32; 2],
    reset: bool,
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
    vectors_jittered: bool,
    vectors_at_output: bool,
    camera: Option<Camera>,
    consumed: crate::framewarp::ConsumedInput,
    // An NR activation and its dispatch. Zero means NR was inactive.
    serial: u64,
    nr_epoch: u64,
}

/// A slot with no references outside the pool is safe to write again.
/// Sized with headroom for record-ahead lists, submitted inputs, and pacer/SL holds.
const COPY_SLOTS: usize = 12;
static COPIES: Mutex<Vec<Arc<InputCopies>>> = Mutex::new(Vec::new());

#[derive(Debug, PartialEq, Eq)]
enum CopySlot {
    Reuse(usize),
    Replace(usize),
    New,
}

fn copy_slot<T>(pool: &[Arc<T>], fits: impl Fn(&T) -> bool) -> Option<CopySlot> {
    let mut idle = None;
    for (index, copies) in pool.iter().enumerate() {
        if Arc::strong_count(copies) == 1 {
            if fits(copies) {
                return Some(CopySlot::Reuse(index));
            }
            idle = Some(index);
        }
    }
    idle.map(CopySlot::Replace).or_else(|| (pool.len() < COPY_SLOTS).then_some(CopySlot::New))
}

/// Inputs by title list until submission, or `None` if the upscale or
/// the input copy failed.
static PENDING: Mutex<Vec<(usize, Option<Inputs>)>> = Mutex::new(Vec::new());
static PENDING_ANY: AtomicBool = AtomicBool::new(false);

// Deferred retirement and capture epochs adapted from @fantastic-candy, #2918.
// PENDING serializes queue changes and pose publication, in that order.
// COPIES never nests with PENDING. A recorder may outlive a generator switch.
static INPUT_EPOCH: AtomicU64 = AtomicU64::new(0);
static CAPTURE_DIRTY: AtomicBool = AtomicBool::new(false);
static TRIM: AtomicBool = AtomicBool::new(false);

fn current_inputs<'a, T>(lock: &'a Mutex<T>, epoch: &AtomicU64, captured: u64) -> Option<MutexGuard<'a, T>> {
    let guard = held(lock);
    (epoch.load(Acquire) == captured).then_some(guard)
}

/// The last submitted dispatch, until present. Some(None) is an explicit
/// miss: a recovery before that same present cannot reuse pre-miss history.
static SUBMITTED: Mutex<Option<Option<Inputs>>> = Mutex::new(None);

fn take_submitted() -> Option<Inputs> {
    let submitted = held(&SUBMITTED).take();
    if matches!(submitted, Some(None)) && crate::framewarp::active() {
        crate::framewarp::missed_present();
    }
    submitted.flatten()
}

/// `None` means no earlier dispatch. A failed copy, like an explicit cut,
/// breaks continuity even if a later dispatch supplies usable resources.
fn carry_reset<T>(
    previous: Option<&mut Option<T>>,
    next: &mut Option<T>,
    reset: impl Fn(&mut T) -> &mut bool,
) {
    if let (Some(prior), Some(input)) = (previous, next) {
        *reset(input) |= prior.as_mut().is_none_or(|earlier| *reset(earlier));
    }
}

// Since the last report.
/// By generator ([`Generator::index`]).
static GENERATED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static GENERATED_PRESENTED: AtomicU64 = AtomicU64::new(0);
static ATTEMPTS: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU64 = AtomicU64::new(0);
static ERRORS: AtomicU64 = AtomicU64::new(0);
static CANCELED: AtomicU64 = AtomicU64::new(0);
static UNDELIVERED: AtomicU64 = AtomicU64::new(0);
static PRESENTED: AtomicU64 = AtomicU64::new(0);
static TITLE_FRAMES: AtomicU64 = AtomicU64::new(0);
/// By generator.
static FAILED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static NO_INPUTS: AtomicU64 = AtomicU64::new(0);
static NO_CAMERA: AtomicU64 = AtomicU64::new(0);
/// The title's presents in a row that got no generated picture while the
/// layer's generation is on, and why the last one did not ([`idle_why`]).
static IDLE: AtomicU32 = AtomicU32::new(0);
static IDLE_WHY: AtomicU32 = AtomicU32::new(0);
/// The run of [`IDLE`] that is said (menus and loading screens are shorter).
const IDLE_SAID: u32 = 900;

/// Why frame generation generates nothing (`why` as [`IDLE_WHY`] keeps it).
fn idle_why(why: u32) -> &'static str {
    match why {
        1 => "no upscaler dispatch of the layer's reaches it (with the game's own upscaler there are no motion vectors: choose FSR, XeSS or DLSS as the upscaler)",
        2 => "the frame's camera is not known",
        3 => "each frame is read back at once",
        _ => "making its context or generating fails (see the log)",
    }
}

/// One present without a generated picture, for reason `why`; said once when
/// [`IDLE_SAID`] of them come in a row (else the log of a run that never
/// generates a picture says nothing).
fn idled(generator: Generator, why: u32) {
    IDLE_WHY.store(why, Relaxed);
    if IDLE.fetch_add(1, Relaxed) + 1 == IDLE_SAID {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                "{} frame generation is on but generated nothing for {IDLE_SAID} frames: {}",
                generator.name(),
                idle_why(why)
            );
        }
    }
}
static STEPPED_ASIDE: AtomicU64 = AtomicU64::new(0);
static RESETS: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static COPIED: AtomicU64 = AtomicU64::new(0);
static UNSUBMITTED: AtomicU64 = AtomicU64::new(0);
/// Since the start; by generator.
static FEATURES: AtomicU64 = AtomicU64::new(0);
static COPIES_MADE: AtomicU64 = AtomicU64::new(0);

fn describe(texture: &ID3D12Resource) -> (D3D12_RESOURCE_DESC, (u64, u32, i32)) {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    (desc, (desc.Width, desc.Height, desc.Format.0))
}

/// A texture of ours like `desc`, in `state`.
pub(crate) fn texture(desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    match unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) } {
        Ok(()) => made.inspect(|t| crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, t)),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    error = %e,
                    width = desc.Width,
                    height = desc.Height,
                    format = desc.Format.0,
                    "frame generation: a texture of ours could not be made (said once)"
                );
            }
            None
        }
    }
}

/// Reuses idle copies of the same shape, or makes a pair in a free slot.
/// If all slots are held by lists or presents, this frame skips generation.
fn input_copies(epoch: u64, depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Option<Arc<InputCopies>> {
    let (depth_desc, depth_key) = describe(depth);
    let (vectors_desc, vectors_key) = describe(vectors);
    // As the title's, less what only its own use needs: a copy is written
    // by copies and read by the feature.
    let like = |mut desc: D3D12_RESOURCE_DESC| {
        desc.Alignment = 0;
        desc.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        desc
    };
    let made_for = [like(depth_desc), like(vectors_desc)];
    let mut pool = current_inputs(&COPIES, &INPUT_EPOCH, epoch)?;
    if !wants_inputs() {
        return None;
    }
    // Arm before allocation, including reuse and failed or stale recordings.
    TRIM.store(true, Release);
    let replace = match copy_slot(&pool, |copies| copies.made_for == made_for)? {
        CopySlot::Reuse(index) => return Some(pool[index].clone()),
        CopySlot::Replace(index) => Some(index),
        CopySlot::New => None,
    };
    let made = Arc::new(InputCopies {
        depth: texture(&made_for[0], INPUT_REST)?,
        vectors: texture(&made_for[1], INPUT_REST)?,
        made_for,
    });
    COPIES_MADE.fetch_add(1, Relaxed);
    tracing::debug!(
        depth = format_args!("{}x{} format {}", depth_key.0, depth_key.1, depth_key.2),
        motion_vectors = format_args!("{}x{} format {}", vectors_key.0, vectors_key.1, vectors_key.2),
        "frame generation: copies of the frame's depth and motion vectors made"
    );
    if let Some(index) = replace {
        pool[index] = made.clone();
    } else {
        pool.push(made.clone());
    }
    Some(made)
}

fn wants_inputs() -> bool {
    generated_each() != 0 || shared_inputs()
}

fn shared_inputs() -> bool {
    crate::xefg::presents() || crate::framewarp::wants_inputs() || crate::dlss::nr::epoch() != 0
}

fn capture_epoch() -> Option<u64> {
    let epoch = INPUT_EPOCH.load(Acquire);
    if !wants_inputs() {
        return None;
    }
    CAPTURE_DIRTY.store(true, Release);
    Some(epoch)
}

// CopyResource reads every mip, slice and plane. The submitted layout alone
// can be stale at this dispatch, even when it covers the whole texture.
fn guide_transitions(
    [mips, slices, planes]: [u32; 3],
    mut layout_now: impl FnMut(u32) -> Option<u32>,
    mut transition: impl FnMut([u32; 6], u32),
) -> Option<()> {
    for index in 0..mips.checked_mul(slices)?.checked_mul(planes)? {
        let layout = layout_now(index)?;
        if !crate::barriers::holds(layout, crate::barriers::ACCESS_COPY_SOURCE) {
            transition([index, 0, 0, 0, 0, 0], layout);
        }
    }
    Some(())
}

/// The title's upscaler dispatch was answered on `list`, the host side of
/// `title_list`: the frame's depth and motion vectors are copied where the
/// dispatch stands, and its camera is read.
pub(crate) fn dispatched(list: &HostList, title_list: This, d: &Dispatched) {
    let Some(epoch) = capture_epoch() else { return };
    let _zone = bogdy_tracy::zone!("frame generation: copy the frame's inputs");
    let (Some(depth), Some(vectors)) = (crate::resource::host_copy(d.depth), crate::resource::host_copy(d.vectors)) else {
        missed_upscale_for(epoch, Some(title_list));
        return;
    };
    let Some(copies) = input_copies(epoch, &depth.texture, &vectors.texture) else {
        missed_upscale_for(epoch, Some(title_list));
        return;
    };
    use crate::barriers::{ACCESS_COPY_SOURCE, ACCESS_SHADER_RESOURCE, around, holds, record_textures};
    let (mut read, mut restore) = (Vec::new(), Vec::new());
    let distinct_vectors = (depth.texture != vectors.texture).then_some(&vectors);
    for source in std::iter::once(&depth).chain(distinct_vectors) {
        // HostList::uses manages legacy states for layer-owned resources.
        if source.rest().is_some() {
            continue;
        }
        let result = guide_transitions(source.shape(), |i| list.layout_of_now(source, i), |sub, layout| {
            let [mut to, mut back] = around(&source.texture, sub, layout, ACCESS_COPY_SOURCE);
            if holds(layout, ACCESS_SHADER_RESOURCE) {
                to.access[0] = ACCESS_SHADER_RESOURCE;
                back.access[1] = ACCESS_SHADER_RESOURCE;
            }
            read.push(to);
            restore.push(back);
        });
        if result.is_none() {
            missed_upscale_for(epoch, Some(title_list));
            return;
        }
    }
    list.uses(d.depth, &depth, ACCESS_COPY_SOURCE);
    list.uses(d.vectors, &vectors, ACCESS_COPY_SOURCE);
    list.flush_pending_barriers();
    record_textures(&list.list, &read);
    // SAFETY: both guides are copy-readable here. Every list returns our
    // destinations to their resting state and restores the guides below.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(&copies.depth, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(&copies.vectors, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.list.CopyResource(&copies.depth, &depth.texture);
        list.list.CopyResource(&copies.vectors, &vectors.texture);
        list.list.ResourceBarrier(&[
            transition(&copies.depth, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
            transition(&copies.vectors, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
        ]);
    }
    record_textures(&list.list, &restore);
    list.hold(Box::new(copies.clone()));
    COPIED.fetch_add(1, Relaxed);
    // COPIED resets at each diagnostics report and cannot identify a frame.
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let nr_epoch = crate::dlss::nr::epoch();
    let serial = if nr_epoch == 0 { 0 } else { SERIAL.fetch_add(1, Relaxed) + 1 };
    let inputs = Inputs {
        copies,
        render: d.render,
        vectors_size: if d.vectors_at_output { d.upscale } else { d.render },
        vectors_scale: d.vectors_scale,
        jitter: d.jitter,
        reset: d.reset,
        planes: d.planes,
        fov: d.fov,
        depth_inverted: d.depth_inverted,
        vectors_jittered: d.vectors_jittered,
        vectors_at_output: d.vectors_at_output,
        camera: CAMERA_SOURCE.get().and_then(|read| read()),
        consumed: crate::framewarp::snapshot_consumed(),
        serial,
        nr_epoch,
    };
    let warp = crate::framewarp::active().then(|| {
        let view = inputs.camera.as_ref().filter(|_| !inputs.reset).and_then(|c| View::of(c, &inputs));
        (view, inputs.consumed)
    });
    pending_input(epoch, Some(title_list), Some(inputs), warp);
}

/// A miss replaces only this recording. An abandoned list cannot erase
/// a previous submission, and a missing list publishes no queue entry.
pub(crate) fn missed_upscale(title_list: Option<This>) {
    if let Some(epoch) = capture_epoch() {
        missed_upscale_for(epoch, title_list);
    }
}

fn missed_upscale_for(epoch: u64, title_list: Option<This>) {
    let warp = crate::framewarp::active().then(|| (None, crate::framewarp::snapshot_consumed()));
    pending_input(epoch, title_list, None, warp);
}

#[derive(Debug, PartialEq, Eq)]
enum Publication {
    Stale,
    Accepted { cut: bool },
}

fn pending_input(
    epoch: u64,
    title_list: Option<This>,
    mut inputs: Option<Inputs>,
    warp: Option<(Option<View>, crate::framewarp::ConsumedInput)>,
) -> Publication {
    let key = title_list.filter(|list| !list.is_null()).map_or(0, |list| crate::list::submitted_as(list) as usize);
    publish_current(&PENDING, &INPUT_EPOCH, epoch, wants_inputs, |pending| {
        CAPTURE_DIRTY.store(true, Release);
        let cut = if key == 0 {
            true
        } else {
            let prior = pending.iter_mut().find(|(k, _)| *k == key).map(|(_, item)| item);
            carry_reset(prior, &mut inputs, |i| &mut i.reset);
            let cut = inputs.as_ref().is_none_or(|i| i.reset);
            record_pending(pending, key, inputs);
            PENDING_ANY.store(true, Relaxed);
            cut
        };
        if let Some((view, consumed)) = warp {
            crate::framewarp::publish_view(view.filter(|_| !cut), consumed);
        }
        cut
    })
}

fn publish_current<T>(
    lock: &Mutex<T>,
    epoch: &AtomicU64,
    captured: u64,
    demand: impl FnOnce() -> bool,
    publish: impl FnOnce(&mut T) -> bool,
) -> Publication {
    let Some(mut pending) = current_inputs(lock, epoch, captured) else {
        return Publication::Stale;
    };
    if !demand() {
        return Publication::Stale;
    }
    let cut = publish(&mut pending);
    Publication::Accepted { cut }
}

fn discard_pending<T>(pending: &mut Vec<(usize, Option<T>)>, key: usize) {
    pending.retain(|(k, _)| *k != key);
}

/// A discarded recording never reaches submitted(). Its pointer can be
/// reused for a list with no upscale at all, including a recycled back list.
pub(crate) fn discard_recording(list: This) {
    if PENDING_ANY.load(Relaxed) {
        let mut pending = held(&PENDING);
        let before = pending.len();
        discard_pending(&mut pending, list as usize);
        if pending.len() < before {
            UNSUBMITTED.fetch_add(1, Relaxed);
        }
        PENDING_ANY.store(!pending.is_empty(), Relaxed);
    }
}

fn record_pending<T>(pending: &mut Vec<(usize, Option<T>)>, key: usize, inputs: Option<T>) {
    // One entry per live recording, removed at submit, list reset or drop.
    // The copy pool limits the GPU resources. Misses still need their list
    // identity, since other recordings can be submitted first or abandoned.
    discard_pending(pending, key);
    pending.push((key, inputs));
}

/// The title submits `lists`, in this order, on the thread that presents:
/// on the card's queue now, or held by their queue and run by the next
/// present at the latest (`crate::queue::release_held`).
pub(crate) fn submitted(lists: &[This]) {
    if !PENDING_ANY.load(Relaxed) {
        return;
    }
    let mut pending = held(&PENDING);
    submit_pending(&mut pending, lists, |mut inputs| {
        let mut submitted = held(&SUBMITTED);
        // A dispatch no present took: its reset still counts.
        carry_reset(submitted.as_mut(), &mut inputs, |i| &mut i.reset);
        *submitted = Some(inputs);
    });
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
}

fn submit_pending<T>(pending: &mut Vec<(usize, Option<T>)>, lists: &[This], mut submit: impl FnMut(Option<T>)) {
    for &list in lists {
        if let Some(i) = pending.iter().position(|(k, _)| *k == list as usize) {
            submit(pending.remove(i).1);
        }
    }
}

/// What XeSS frame generation ([`crate::xefg`]) takes of the frame the title presents next.
pub(crate) struct XefgInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) vectors: ID3D12Resource,
    pub(crate) vectors_size: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
    pub(crate) vectors_jittered: bool,
    pub(crate) vectors_at_output: bool,
    pub(crate) camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
}

/// What neural rendering ([`crate::dlss::nr`]) reads of the frame the title
/// presents next.
pub(crate) struct NrInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) vectors: ID3D12Resource,
    /// The part of the depth texture the frame uses.
    pub(crate) render: [u32; 2],
    /// The part of the motion vector texture the frame uses.
    pub(crate) vectors_size: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
    /// Which dispatch they are of ([`Inputs::serial`]).
    pub(crate) serial: u64,
    /// The share of the copies: kept until the list that names them has
    /// run, or the pool writes them again.
    pub(crate) hold: Box<dyn std::any::Any + Send>,
}

/// The inputs of the last frame submitted, for neural rendering, which
/// runs at the present before any generator or Frame Warp: left where they
/// are, for the generator or warp that takes them at the same present, and
/// taken where none will (so a reset no present took is not counted
/// twice). Our copies rest in [`INPUT_REST`] between lists.
pub(crate) fn peek_for_nr(epoch: u64) -> Option<NrInputs> {
    let taken_later = crate::xefg::presents()
        || wanted().1 != 0
        || generated_each() != 0
        || crate::framewarp::active();
    read_nr(&mut held(&SUBMITTED), taken_later, |i| {
        if i.nr_epoch != epoch {
            return None;
        }
        Some(NrInputs {
            depth: i.copies.depth.clone(),
            vectors: i.copies.vectors.clone(),
            render: i.render,
            vectors_size: i.vectors_size,
            vectors_scale: i.vectors_scale,
            reset: i.reset,
            depth_inverted: i.depth_inverted,
            serial: i.serial,
            hold: Box::new(i.copies.clone()),
        })
    })
}

// Preserve both the input and an explicit miss for a later consumer.
// In particular take_submitted must still notify Frame Warp on a miss.
fn read_nr<T, R>(submitted: &mut Option<Option<T>>, shared: bool, read: impl FnOnce(&T) -> Option<R>) -> Option<R> {
    let result = submitted.as_ref().and_then(Option::as_ref).and_then(read);
    if !shared {
        *submitted = None;
    }
    result
}

pub(crate) fn release_nr_inputs() {
    TRIM.store(true, Release);
    clean_idle_inputs();
}

/// The inputs of the last frame submitted, taken. Our copies rest in [`INPUT_REST`] between lists.
pub(crate) fn take_for_xefg() -> Option<XefgInputs> {
    let i = take_submitted()?;
    let camera = i
        .camera
        .as_ref()
        .and_then(|c| View::of(c, &i))
        .map(|v| (single(&v.from_world), single(&v.to_clip)));
    Some(XefgInputs {
        depth: i.copies.depth.clone(),
        vectors: i.copies.vectors.clone(),
        vectors_size: i.vectors_size,
        vectors_scale: i.vectors_scale,
        jitter: i.jitter,
        reset: i.reset,
        depth_inverted: i.depth_inverted,
        vectors_jittered: i.vectors_jittered,
        vectors_at_output: i.vectors_at_output,
        camera,
    })
}

/// Takes the submitted upscaler depth + camera inputs for Reflex 2 Frame Warp
/// when frame generation is not consuming them.
pub(crate) fn take_for_framewarp() -> Option<crate::framewarp::WarpFrameInputs> {
    let i = take_submitted()?;
    let view = i.camera.as_ref().and_then(|c| View::of(c, &i))?;
    Some(crate::framewarp::WarpFrameInputs {
        depth: i.copies.depth.clone(),
        depth_size: i.render,
        depth_inverted: i.depth_inverted,
        reset: i.reset,
        view,
        consumed: i.consumed,
    })
}

/// Warped HUDless texture produced inside `streamline_frame` when Frame Warp is
/// active alongside DLSS FG / MFG-Unlocker, consumed immediately by `host::present`
/// so Streamline's `HUDLessColor` tag and the swapchain backbuffer stay identical.
static SL_WARPED: Mutex<Option<ID3D12Resource>> = Mutex::new(None);

pub(crate) fn take_streamline_warped() -> Option<ID3D12Resource> {
    held(&SL_WARPED).take()
}

/// The state our input copies rest in between lists.
pub(crate) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = INPUT_REST;

type M4 = [[f64; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn single(m: &M4) -> [[f32; 4]; 4] {
    m.map(|row| row.map(|v| v as f32))
}

/// A camera as the feature wants it. Vectors are rows and a matrix stands
/// to their right, as in the title: translation in the fourth row.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// Camera space to the world, and back.
    pub(crate) to_world: M4,
    pub(crate) from_world: M4,
    /// Camera space to clip space without jitter, and back.
    pub(crate) to_clip: M4,
    pub(crate) from_clip: M4,
    pub(crate) near: f32,
    pub(crate) far: f32,
    /// Radians.
    pub(crate) fov: f32,
    pub(crate) aspect: f32,
}

impl View {
    /// From the title's camera, if it is one: finite, its axes of length
    /// one and at right angles, and its projection the one the dispatch
    /// names.
    fn of(camera: &Camera, inputs: &Inputs) -> Option<View> {
        let m = camera.matrix;
        let axis = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
        let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let all = [right, up, back, at];
        if !all.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let unit = |a: [f64; 3]| (dot(a, a) - 1.0).abs() < 0.02;
        let square = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() < 0.02;
        if !(unit(right) && unit(up) && unit(back) && square(right, up) && square(up, back) && square(back, right)) {
            return None;
        }
        // Whichever way round the record has them (the title swaps the
        // dispatch's two when its depth is inverted).
        let (near, far) = (f64::from(camera.near.min(camera.far)), f64::from(camera.near.max(camera.far)));
        let fov = f64::from(camera.fov_degrees).to_radians();
        let aspect = f64::from(camera.aspect);
        if !(near > 0.0 && far > near && far.is_finite() && fov > 0.01 && fov < 3.1 && aspect > 0.1 && aspect < 10.0) {
            return None;
        }
        // The dispatch's planes and field of view come from this record.
        let (least, most) = (f64::from(inputs.planes[0].min(inputs.planes[1])), f64::from(inputs.planes[0].max(inputs.planes[1])));
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());
        if !(close(near, least) && close(far, most) && close(fov, f64::from(inputs.fov))) {
            return None;
        }
        let to_world = [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ];
        // The inverse of a rotation and a translation.
        let from_world = [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot(at, right), -dot(at, up), -dot(at, back), 1.0],
        ];
        // The camera looks down its negative third axis; depth runs from 0
        // at the near plane to 1 at the far one, or the other way round.
        let (sx, sy) = (1.0 / ((fov / 2.0).tan() * aspect), 1.0 / (fov / 2.0).tan());
        let (a, b) = if inputs.depth_inverted {
            (near / (far - near), near * far / (far - near))
        } else {
            (far / (near - far), near * far / (near - far))
        };
        let to_clip = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        let from_clip = [[1.0 / sx, 0.0, 0.0, 0.0], [0.0, 1.0 / sy, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, -1.0, a / b]];
        Some(View { to_world, from_world, to_clip, from_clip, near: near as f32, far: far as f32, fov: fov as f32, aspect: aspect as f32 })
    }

    /// This camera's clip space to `other`'s.
    pub(crate) fn clip_to_clip_of(&self, other: &View) -> M4 {
        mul(&mul(&mul(&self.from_clip, &self.to_world), &other.from_world), &other.to_clip)
    }

    // On a reset both transforms must use the current camera, even if a
    // previous present left a view behind (vaststudios #672, e52c97c1).
    fn set_history(&self, constants: &mut crate::streamline::Constants, earlier: Option<&View>, reset: bool) -> bool {
        let previous = earlier.filter(|_| !reset);
        let before = previous.unwrap_or(self);
        constants.clip_to_prev_clip = single(&self.clip_to_clip_of(before));
        constants.prev_clip_to_clip = single(&before.clip_to_clip_of(self));
        constants.reset = u8::from(previous.is_none());
        previous.is_none()
    }

    /// The camera in the world: its right, up and forward axes and its
    /// position.
    fn axes(&self) -> [[f32; 3]; 4] {
        let row = |i: usize, sign: f64| [0, 1, 2].map(|j| (self.to_world[i][j] * sign) as f32);
        [row(0, 1.0), row(1, 1.0), row(2, -1.0), row(3, 1.0)]
    }
}

/// A list of ours and its allocator, and our fence's value behind its
/// last run.
struct OwnList {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
}

/// The pictures of ours a frame goes through: the title's own, kept until
/// it is shown, and the generated ones; and our copies of the planes the
/// title lays over its picture, each with the format it is read in.
struct Pictures {
    kept: ID3D12Resource,
    generated: Vec<ID3D12Resource>,
    over: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    made_for: (u32, u32, i32),
    /// Width, height and format of each of the title's planes over it.
    over_for: Vec<(u64, u32, i32)>,
}

/// What FSR's context is made for: one is made again when any of it
/// changes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    /// The pictures' width, height and format.
    picture: (u32, u32, i32),
    render: [u32; 2],
    /// FSR's creation flags ([`crate::fsrfg::flags`]).
    flags: u32,
}

/// FSR's context, AMD's runtime's, and what it was made for.
struct Feature {
    context: crate::fsrfg::Context,
    made_for: Made,
}

/// One of our pictures to show.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Generated(usize),
    Kept,
}

// As in dlss/nr.rs, a removed device completes no work, even at sent zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Finished(u64);

fn completion(value: u64) -> Option<Finished> {
    (value != u64::MAX).then_some(Finished(value))
}

fn next_signal(sent: u64) -> Option<u64> {
    sent.checked_add(1).filter(|&n| n != u64::MAX)
}

fn retire_completed<T>(holds: &mut Vec<(u64, T)>, finished: Finished) {
    holds.retain(|(target, _)| *target > finished.0);
}

#[derive(Debug, PartialEq, Eq)]
enum ResizeError {
    Removed(usize),
    TimedOut([u64; 2]),
}

// Sample time before observing both owners so the boundary always gets a final poll.
fn preflight(
    sent: [u64; 2],
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut observe: impl FnMut() -> [u64; 2],
    mut sleep: impl FnMut(Duration),
) -> Result<[Finished; 2], ResizeError> {
    loop {
        let at = now();
        let values = observe();
        let done = [
            completion(values[0]).ok_or(ResizeError::Removed(0))?,
            completion(values[1]).ok_or(ResizeError::Removed(1))?,
        ];
        if done[0].0 >= sent[0] && done[1].0 >= sent[1] {
            return Ok(done);
        }
        if at >= deadline {
            return Err(ResizeError::TimedOut(values));
        }
        sleep((deadline - at).min(Duration::from_micros(200)));
    }
}

#[derive(Default)]
struct Cadence {
    arrival: Option<Instant>,
    interval: Option<Duration>,
    kept: Option<Instant>,
    paired: bool,
}

impl Cadence {
    fn arrive(&mut self, now: Instant, focused: bool) -> Option<Duration> {
        if !focused {
            *self = Self::default();
            return None;
        }
        let step = now.saturating_duration_since(self.arrival.replace(now)?);
        if step > Duration::from_millis(100) {
            *self = Self { arrival: Some(now), ..Self::default() };
            return None;
        }
        let sample = step.max(Duration::from_millis(4));
        self.interval = Some(self.interval.map_or(sample, |prev| (prev + sample) / 2));
        Some(step)
    }

    fn permit(&self, now: Instant, caught_up: bool) -> bool {
        let Some(interval) = self.interval else { return false };
        if caught_up { return false; }
        let Some(kept) = self.kept else { return true };
        let elapsed = now.saturating_duration_since(kept);
        let tolerance = interval / 4;
        // A real-only recovery breaks the pair. Its next arrival may be a
        // full interval later, so only enforce the lower bound in that case.
        elapsed >= tolerance && (!self.paired || elapsed <= interval - tolerance)
    }

    fn earliest_real(&self) -> Option<Instant> {
        self.kept?.checked_add(self.interval? / 4)
    }
}

#[derive(Clone, Copy, Debug)]
enum Show {
    NotSubmitted,
    Called { entered: Instant, returned: Instant, hr: i32 },
}

impl Show {
    fn due(self, interval: Duration) -> Option<Instant> {
        match self {
            Self::Called { entered, hr: 0, .. } => entered.checked_add(interval / 2),
            _ => None,
        }
    }
}

fn focused_window(swap_chain: &IDXGISwapChain3) -> bool {
    // SAFETY: query the live chain and compare window handles without taking focus.
    unsafe {
        swap_chain.GetHwnd().ok().is_none_or(|hwnd| {
            let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
            fg.0.is_null() || fg == hwnd
        })
    }
}

/// Everything the presenting side has, under one lock: the thread that
/// presents the title's frames and [`pacer`] take turns.
struct Presenting {
    owner: Generator,
    swap_chain: IDXGISwapChain3,
    /// The size and format of the swap chain's buffers.
    window: ([u32; 2], DXGI_FORMAT),
    fence: ID3D12Fence,
    /// The value last signalled behind a list of ours.
    sent: u64,
    lists: Vec<OwnList>,
    pictures: Option<Arc<Pictures>>,
    feature: Option<Arc<Feature>>,
    /// What a feature that could not be made was asked for: not asked again.
    refused: Option<Made>,
    warp_field: Option<crate::framewarp::field::Field>,
    field_refused: bool,
    stretched: Option<(ID3D12Resource, [u32; 2], i32)>,
    /// Things lists of ours name, each until our fence passes its value.
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    /// The title's own picture of its last frame, shown from here at its time
    /// (FSR 2x queues exactly one real picture per successful generated call).
    waiting: Option<Instant>,
    /// Fence of the first generated picture and the title's present: the
    /// steps of what waits start when the card has made it ([`pacer`],
    /// `SUSPECT_FG_PACE_MADE=1` only).
    pace_anchor: Option<(u64, Instant)>,
    /// How evenly the pictures reach the screen (a line every 5 s).
    meter: ShownMeter,
    cadence: Cadence,
    /// The last frame's camera, if the frame before this one was generated to.
    earlier: Option<View>,
    /// The next evaluation starts anew: the frame before it was not given
    /// to the feature.
    anew: bool,
    failures: u32,
    kept_failures: u32,
    /// Where the swap chain is on the presents' own queue
    /// ([`crate::show_queue`], `SUSPECT_FG_SHOW_QUEUE=1`): what is shown from
    /// there. [`Self::waiting`] and [`Self::pace_anchor`] are then not used.
    show: Option<ShowSide>,
    /// When each picture of ours was ready on the card (`SUSPECT_FG_SHOWN_METER`).
    stamps: Option<Stamps>,
}

/// The pictures of one of the title's frames, to be shown from the presents'
/// own queue once the graphics queue has made them.
struct Batch {
    pictures: Arc<Pictures>,
    window: ([u32; 2], DXGI_FORMAT),
    /// [`Presenting::fence`]'s value behind the list that makes them.
    made: u64,
    /// Those not shown yet, in order; the title's own last.
    left: VecDeque<Shown>,
}

/// The presenting side on the presents' own queue (ported code: see NOTICE.md).
struct ShowSide {
    /// Signalled on that queue behind each list of ours there.
    fence: ID3D12Fence,
    sent: u64,
    lists: Vec<OwnList>,
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    sets: Vec<PictureSet>,
    /// The frames sets were asked for, and the most sets there have been.
    asked: u64,
    most: usize,
    /// None was free for the last frame.
    full: bool,
    batches: VecDeque<Batch>,
    /// When the last picture was shown ([`crate::show_queue::shown_at`]).
    last: Option<Instant>,
}

/// A set of pictures made for the presents' own queue.
struct PictureSet {
    pictures: Arc<Pictures>,
    /// [`ShowSide::fence`]'s value behind the last list that reads it.
    read: u64,
    /// [`ShowSide::asked`] as it was last given.
    used: u64,
}

/// The picture sets a card some frames behind can have in use at once: being
/// made, made and waiting, and shown.
const PICTURE_SETS: usize = 5;

/// The card memory all sets together may take, but for the three a card one
/// frame behind needs (less than where this was ported from, for 8 GB cards).
const PICTURE_SETS_BYTES: u64 = 384 << 20;

/// A set is let go where this many frames did without it.
const PICTURE_SET_IDLE: u64 = 300;

/// The most sets of pictures of `bytes` each.
fn most_sets(bytes: u64) -> usize {
    ((PICTURE_SETS_BYTES / bytes.max(1)).min(PICTURE_SETS as u64) as usize).max(3)
}

/// What the rule of the sets knows of one: it is of the frame's sizes, its last
/// list that reads it has run, and a batch that waits has it.
#[derive(Clone, Copy, Debug)]
struct SetState {
    fits: bool,
    read: bool,
    waits: bool,
}

#[derive(Debug, PartialEq)]
enum Set {
    /// This one is written again.
    Again(usize),
    New,
    /// None is free and there are as many as may be.
    None,
}

/// The set the next frame's pictures go into: one that fits, that nothing on
/// the presents' queue reads any more and that no batch waits to show; the
/// graphics queue's own lists write them in their order.
fn set_for_frame(sets: &[SetState], most: usize) -> Set {
    match sets.iter().position(|s| s.fits && s.read && !s.waits) {
        Some(place) => Set::Again(place),
        None if sets.len() < most => Set::New,
        None => Set::None,
    }
}

/// What [`pacer`] does next, with the presents on their own queue.
#[derive(Debug, PartialEq)]
enum Next {
    /// Nothing waits: until told.
    Idle,
    Wait(Duration),
    /// Something was shown: look again.
    Again,
}

/// Of pictures of one frame that wait: the generated ones, and the title's own.
fn unshown(left: &VecDeque<Shown>) -> (u64, u64) {
    let kept = left.iter().filter(|shown| **shown == Shown::Kept).count();
    ((left.len() - kept) as u64, kept as u64)
}

/// Of batches whose lists' values are `made`, oldest first, those the card has
/// made as `finished` says.
fn made_batches(made: impl Iterator<Item = u64>, finished: u64) -> usize {
    made.take_while(|made| *made <= finished).count()
}

impl ShowSide {
    fn new(host: &Host) -> Option<ShowSide> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        Some(ShowSide {
            fence,
            sent: 0,
            lists: Vec::new(),
            retiring: Vec::new(),
            sets: Vec::new(),
            asked: 0,
            most: 0,
            full: false,
            batches: VecDeque::new(),
            last: None,
        })
    }

    fn reap(&mut self) -> u64 {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        self.retiring.retain(|(value, _)| *value > finished);
        finished
    }

    /// Waits until every list of ours there has run (bounded).
    fn wait(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < self.sent && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// Timestamps written at the end of each list that puts a picture of ours into
/// the window, right before its present: when it was ready on the card, for
/// the 5 s line ([`ShownMeter`]). The time of the Present call is the CPU's;
/// this is when the queue the swap chain is on got to it, which a present
/// waiting behind the next frame's rendering moves.
struct Stamps {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    /// The queue's ticks a second.
    hz: u64,
    next: u32,
    /// Slots written by lists not read yet, in the order the lists were sent
    /// (to one queue): the slot, whether the fence is the show side's, and its
    /// value behind the list.
    pending: VecDeque<(u32, bool, u64)>,
    last: Option<u64>,
    last_step: Option<u32>,
}

/// Slots of [`Stamps`]: far more than lists of ours not run yet.
const STAMPS: u32 = 64;

impl Stamps {
    fn new(host: &Host, hz: Option<u64>) -> Option<Stamps> {
        let hz = hz.filter(|&hz| hz > 0)?;
        let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: STAMPS, NodeMask: 0 };
        let mut heap: Option<ID3D12QueryHeap> = None;
        // SAFETY: plain object creation.
        unsafe { host.device.CreateQueryHeap(&desc, &mut heap) }.ok()?;
        Some(Stamps {
            heap: heap?,
            readback: host.read_back_buffer(crate::hostmem::Pool::FrameGen, u64::from(STAMPS) * 8)?,
            hz,
            next: 0,
            pending: VecDeque::new(),
            last: None,
            last_step: None,
        })
    }
}

/// The step from the last stamp to `ticks` (`hz` a second) in microseconds,
/// and how much it differs from the step before; none across a stop (a step
/// of over a second, or a clock that went back), which starts anew.
fn stamp_step(last: &mut Option<u64>, last_step: &mut Option<u32>, ticks: u64, hz: u64) -> Option<(u32, Option<u32>)> {
    let before = last.replace(ticks);
    let step = before
        .and_then(|before| ticks.checked_sub(before))
        .map(|d| (u128::from(d) * 1_000_000 / u128::from(hz.max(1))).min(u128::from(u32::MAX)) as u32)
        .filter(|&us| us <= 1_000_000);
    let Some(step) = step else {
        *last_step = None;
        return None;
    };
    let change = last_step.replace(step).map(|was| was.abs_diff(step));
    Some((step, change))
}

// SAFETY: host objects that are free-threaded (a swap chain, a fence, lists
// used by whoever holds the lock) and plain values.
unsafe impl Send for Presenting {}

static PRESENTING: Mutex<Option<Presenting>> = Mutex::new(None);

/// Told when [`Presenting::waiting`] gains a picture.
static WAITING: Condvar = Condvar::new();

impl Presenting {
    fn new(owner: Generator, host: &Host, swap_chain: &IDXGISwapChain3, window: ([u32; 2], DXGI_FORMAT)) -> Option<Presenting> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        let show = if crate::show_queue::presents() { Some(ShowSide::new(host)?) } else { None };
        let mut meter = ShownMeter::new();
        meter.own_queue = show.is_some();
        let stamps = shown_meter_on()
            .then(|| {
                Stamps::new(
                    host,
                    if show.is_some() { crate::show_queue::timestamp_frequency() } else { host.graphics_timestamp_frequency() },
                )
            })
            .flatten();
        Some(Presenting {
            owner,
            swap_chain: swap_chain.clone(),
            window,
            fence,
            sent: 0,
            lists: Vec::new(),
            pictures: None,
            feature: None,
            refused: None,
            warp_field: None,
            field_refused: false,
            stretched: None,
            retiring: Vec::new(),
            waiting: None,
            pace_anchor: None,
            meter,
            cadence: Cadence::default(),
            earlier: None,
            anew: true,
            failures: 0,
            kept_failures: 0,
            show,
            stamps,
        })
    }

    fn observe(&self) -> u64 {
        // SAFETY: a live fence belonging to this owner.
        unsafe { self.fence.GetCompletedValue() }
    }

    fn reap(&mut self) -> u64 {
        let value = self.observe();
        let Some(done) = completion(value) else {
            crate::host::fail_hr(DXGI_ERROR_DEVICE_REMOVED, format_args!(
                "{:?} reap: device removed, sent {}, observed {value}", self.owner, self.sent
            ));
        };
        if self.owner == Generator::Dlss {
            crate::framewarp::finish_private(&self.fence, done.0);
        }
        retire_completed(&mut self.retiring, done);
        if self.owner == Generator::Dlss {
            crate::framewarp::trim_disabled();
            if !crate::framewarp::active() {
                self.warp_field = None;
            }
        }
        done.0
    }

    fn release_images(&mut self) {
        self.pictures = None;
        self.warp_field = None;
        self.stretched = None;
    }

    fn resize_ready(&mut self, done: Finished) {
        retire_completed(&mut self.retiring, done);
        if self.waiting.take().is_some() {
            CANCELED.fetch_add(1, Relaxed);
        }
        self.reset_cadence();
        self.release_images();
        self.field_refused = false;
        self.feature = None;
        self.refused = None;
    }

    /// Records with `record` into a list of ours whose last run has
    /// finished (a new one if none has), runs it on the graphics queue and
    /// signals our fence behind it. False if there was no list or it did
    /// not run.
    fn run(&mut self, host: &Host, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> bool {
        self.run_if(host, record, |_| true)
    }

    fn run_if(
        &mut self,
        host: &Host,
        record: impl FnOnce(&ID3D12GraphicsCommandList),
        submit: impl FnOnce(&Cadence) -> bool,
    ) -> bool {
        let finished = self.reap();
        let fence = &self.fence;
        let cadence = &self.cadence;
        let owner = self.owner;
        run_on(
            host,
            &mut self.lists,
            &mut self.sent,
            finished,
            owner,
            record,
            || submit(cadence),
            |list, value| host.run_own(list, fence, value),
        )
    }

    /// As [`Self::run`], on the presents' own queue, once the graphics queue
    /// has reached `made` on our fence there.
    fn run_shown(
        &mut self,
        host: &Host,
        turn: &crate::show_queue::Turn,
        made: u64,
        record: impl FnOnce(&ID3D12GraphicsCommandList),
    ) -> bool {
        let owner = self.owner;
        let Some(side) = self.show.as_mut() else { return false };
        let finished = side.reap();
        let (fence, shown) = (&self.fence, &side.fence);
        run_on(host, &mut side.lists, &mut side.sent, finished, owner, record, || true, |list, value| {
            turn.run(list, (fence, made), shown, value)
        })
    }

    /// Keeps `thing` until the list of ours run last has finished.
    fn retire(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.retiring.push((self.sent, thing));
    }

    /// Shows one of our pictures: put into the swap chain's buffer on a
    /// list of ours, with the planes over it, then presented.
    fn show(&mut self, host: &Host, shown: Shown, mark_reflex: bool) -> Show {
        self.show_with(host, shown, mark_reflex, None)
    }

    /// As [`Presenting::show`]; with `amd_ui` (AMD's swap chain) the planes over
    /// the picture are left to its present callback (`crate::fsrfg::set_interface`).
    fn show_with(&mut self, host: &Host, shown: Shown, mark_reflex: bool, proxy_ui: Option<crate::fsrfg::PresentUi>) -> Show {
        let Some(pictures) = self.pictures.clone() else { return Show::NotSubmitted };
        self.show_of(host, &pictures, self.window, shown, mark_reflex, proxy_ui, None)
    }

    /// Shows `shown` of `pictures` in a window of size and format `window`:
    /// with `made`, from the presents' own queue once the graphics queue has
    /// reached that value on our fence; else from the graphics queue.
    fn show_of(
        &mut self,
        host: &Host,
        pictures: &Arc<Pictures>,
        window: ([u32; 2], DXGI_FORMAT),
        shown: Shown,
        mark_reflex: bool,
        proxy_ui: Option<crate::fsrfg::PresentUi>,
        made: Option<u64>,
    ) -> Show {
        let amd_ui = proxy_ui.is_some();
        self.land_stamps();
        let source = match shown {
            Shown::Kept => &pictures.kept,
            Shown::Generated(i) => &pictures.generated[i],
        };
        // On the presents' own queue: from the buffer's index to its present
        // no other thread's present comes between.
        let turn = match made {
            Some(_) => match crate::show_queue::turn() {
                Some(turn) => Some(turn),
                None => return Show::NotSubmitted,
            },
            None => None,
        };
        // SAFETY: our swap chain.
        let back = unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex();
            self.swap_chain.GetBuffer::<ID3D12Resource>(index)
        };
        let Ok(back) = back else { return Show::NotSubmitted };
        let (size, format) = window;
        // Copied where it has the window's size, drawn stretched where not.
        // (An exposure offset, `SUSPECT_EXPOSURE`: drawn, the offset applied.)
        let whole = [pictures.made_for.0, pictures.made_for.1] == size && !crate::planes::exposure_active();
        // The layer's panel over the picture, if one shows: its buffer.
        let mut panel = None;
        // A timestamp at the end of the list, for the 5 s line. (None while
        // the next slot waits to be read: none is written again before.)
        let stamp = self
            .stamps
            .as_mut()
            .filter(|stamps| !amd_ui && !stamps.pending.iter().any(|&(slot, ..)| slot == stamps.next))
            .map(|stamps| {
                let slot = stamps.next;
                stamps.next = (slot + 1) % STAMPS;
                (stamps.heap.clone(), stamps.readback.clone(), slot)
            });
        let record = |list: &ID3D12GraphicsCommandList| {
            let mut state = D3D12_RESOURCE_STATE_PRESENT;
            let to = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
                if *state != next {
                    // SAFETY: an open list of ours and the swap chain's
                    // current buffer, in the state the list left it in.
                    unsafe { list.ResourceBarrier(&[transition(&back, *state, next)]) };
                    *state = next;
                }
            };
            // SAFETY: an open list of ours, the swap chain's current buffer
            // and textures of ours in their states of rest.
            unsafe {
                if whole {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    list.CopyResource(&back, source);
                }
                if !whole || (!amd_ui && !pictures.over.is_empty()) {
                    to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    if !whole {
                        crate::planes::record(host, list, &back, size, format, source, DXGI_FORMAT(pictures.made_for.2), false);
                    }
                    for (plane, viewed) in pictures.over.iter().filter(|_| !amd_ui) {
                        crate::planes::record(host, list, &back, size, format, plane, *viewed, true);
                    }
                }
                if crate::overlay::shown() {
                    to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    panel = crate::overlay::record(host, list, &back, format, size[0], size[1]);
                }
                to(&mut state, D3D12_RESOURCE_STATE_PRESENT);
                if let Some((heap, readback, slot)) = &stamp {
                    list.EndQuery(heap, D3D12_QUERY_TYPE_TIMESTAMP, *slot);
                    list.ResolveQueryData(heap, D3D12_QUERY_TYPE_TIMESTAMP, *slot, 1, readback, u64::from(*slot) * 8);
                }
            }
        };
        let on_own = made.is_some() && self.show.is_some();
        let ran = match (made, &turn) {
            (Some(made), Some(turn)) => self.run_shown(host, turn, made, record),
            // On the graphics queue a generated picture is shown only where
            // the spacing since the title's own allows it.
            _ => self.run_if(host, record, |cadence| shown == Shown::Kept || cadence.permit(Instant::now(), false)),
        };
        if let Some(panel) = panel {
            // A list that did not run leaves the batch unsubmitted, so its
            // uploads are tried again; one that ran has them done.
            // The classic overlay returns the resources directly. Keep them to the same fence.
            // Until that list has run (or at once, if it did not).
            match self.show.as_mut().filter(|_| on_own) {
                Some(side) => side.retiring.push((side.sent, Box::new(panel))),
                None => self.retire(Box::new(panel)),
            }
        }
        if ran && amd_ui {
            // AMD's present callback draws them over every picture it shows.
            crate::fsrfg::set_interface(proxy_ui);
        }
        if !ran {
            return Show::NotSubmitted;
        }
        let sent = match self.show.as_ref().filter(|_| on_own) {
            Some(side) => side.sent,
            None => self.sent,
        };
        if let (Some(stamps), Some((_, _, slot))) = (self.stamps.as_mut(), stamp) {
            stamps.pending.push_back((slot, on_own, sent));
        }
        let called = self.present(turn, shown, mark_reflex);
        if matches!(called, Show::Called { hr: 0, .. })
            && !amd_ui
            && !(shown == Shown::Generated(0) && self.pace_anchor.is_some())
        {
            // The first generated picture is counted when the card has
            // made it (`ShownMeter::anchored`), where the pacer waits.
            self.meter.shown(shown, 0, Instant::now());
        }
        called
    }

    /// The timestamps of lists of ours that have run go to the 5 s line.
    fn land_stamps(&mut self) {
        let Some(stamps) = self.stamps.as_mut() else { return };
        if stamps.pending.is_empty() {
            return;
        }
        // SAFETY: our fences. (A removed device reads every value as reached.)
        let finished = unsafe { self.fence.GetCompletedValue() };
        let shown = self.show.as_ref().map_or(0, |side| unsafe { side.fence.GetCompletedValue() });
        if finished == u64::MAX || shown == u64::MAX {
            return;
        }
        let mut slots = Vec::new();
        while let Some(&(slot, own, value)) = stamps.pending.front() {
            if value > if own { shown } else { finished } {
                break;
            }
            stamps.pending.pop_front();
            slots.push(slot);
        }
        if slots.is_empty() {
            return;
        }
        let range = D3D12_RANGE { Begin: 0, End: STAMPS as usize * 8 };
        let mut data = std::ptr::null_mut();
        // SAFETY: the lists that resolved into these slots have run; the
        // buffer holds `STAMPS` u64s; nothing is written back.
        let ticks: Vec<u64> = unsafe {
            if stamps.readback.Map(0, Some(&range), Some(&mut data)).is_err() || data.is_null() {
                return;
            }
            let all = data.cast::<u64>();
            let ticks = slots.iter().map(|&slot| all.add(slot as usize).read_unaligned()).collect();
            stamps.readback.Unmap(0, Some(&D3D12_RANGE::default()));
            ticks
        };
        for ticks in ticks {
            if let Some((step, change)) = stamp_step(&mut stamps.last, &mut stamps.last_step, ticks, stamps.hz) {
                self.meter.ready.push(step);
                if let Some(change) = change {
                    self.meter.changes.push(change);
                }
            }
        }
    }

    /// Under AMD's swap chain: its generation stops until the next frame
    /// given to the FSR context.
    fn pause_fsr_proxy(&self) {
        if let Some(feature) = &self.feature {
            feature.context.pause_proxy();
        }
    }

    /// Presents the buffer the list wrote. (`turn`: it was written on the
    /// presents' own queue.)
    fn present(&self, turn: Option<crate::show_queue::Turn>, shown: Shown, mark_reflex: bool) -> Show {
        let _zone = bogdy_tracy::zone!("frame generation: swap chain Present");
        let (sync_interval, flags) = crate::host::present_params();
        let reflex_frame = reflex_present_frame(mark_reflex, crate::reflex::presenting_frame());
        crate::reflex::present_call_begin(reflex_frame);
        let entered = Instant::now();
        // Reflex: the present's markers go around this call (none on the pacer's
        // thread, whose `mark_reflex` is off).
        let hr = match turn {
            Some(turn) => turn.present(&self.swap_chain, sync_interval, flags),
            // SAFETY: our swap chain, whose current buffer a list on the queue writes.
            None => unsafe { self.swap_chain.Present(sync_interval, flags) },
        };
        let returned = Instant::now();
        crate::reflex::present_call_end(reflex_frame);
        crate::host::presented(hr);
        ATTEMPTS.fetch_add(1, Relaxed);
        if hr.0 == 0 && matches!(shown, Shown::Generated(_)) {
            GENERATED_PRESENTED.fetch_add(1, Relaxed);
        }
        match hr.0 {
            0 => &PRESENTED,
            n if n > 0 => &STATUS,
            _ => &ERRORS,
        }
        .fetch_add(1, Relaxed);
        tracing::trace!(?entered, ?returned, kept = shown == Shown::Kept, hr = hr.0, "FSR Present");
        Show::Called { entered, returned, hr: hr.0 }
    }

    /// The next frame has none before it to generate from.
    fn cut(&mut self) {
        OBSERVED.clear();
        self.earlier = None;
        self.anew = true;
    }

    fn reset_cadence(&mut self) {
        self.cut();
        self.cadence = Cadence::default();
        self.kept_failures = 0;
    }

    fn real_only(&mut self, host: &Host, reason: &'static str) -> bool {
        tracing::trace!(reason, "FSR real frame only");
        self.cut();
        if let Some(at) = self.cadence.earliest_real() {
            wait_for_picture(at);
        }
        self.kept(host, false)
    }

    fn kept(&mut self, host: &Host, paired: bool) -> bool {
        // Paired pictures belong to an earlier frame, whether the pacer
        // delivers them or the title catches up during its next present.
        match deliver_kept(paired, || self.show(host, Shown::Kept, !paired)) {
            Show::Called { entered, hr, .. } => {
                self.cadence.kept = Some(entered);
                self.cadence.paired = paired && hr == 0;
                self.kept_failures = if hr < 0 { self.kept_failures.saturating_add(1) } else { 0 };
                if self.kept_failures >= FAILURES_TO_GIVE_UP {
                    give_up(Generator::Fsr, format_args!("repeated real Present failures ({hr})"));
                }
                if hr != 0 {
                    self.cut();
                    UNDELIVERED.fetch_add(1, Relaxed);
                    tracing::warn!(hr, "FSR real Present did not succeed, suppressing replay");
                }
                true
            }
            Show::NotSubmitted => {
                self.cut();
                if paired {
                    UNDELIVERED.fetch_add(1, Relaxed);
                    give_up(Generator::Fsr, format_args!("kept picture undelivered after retry"));
                }
                false
            }
        }
    }

    /// What waits on the presents' own queue is not shown (the swap chain's
    /// buffers are made again): the next evaluation starts anew.
    fn drop_waiting(&mut self) {
        let mut dropped = 0;
        if let Some(side) = self.show.as_mut() {
            dropped += side.batches.drain(..).map(|batch| batch.left.len() as u64).sum::<u64>();
            side.last = None;
        }
        DROPPED.fetch_add(dropped, Relaxed);
        self.pace_anchor = None;
        self.cut();
    }

    /// Of the oldest frame whose pictures wait for the presents' own queue,
    /// the generated ones are let go and the title's own is shown.
    fn catch_up_one(&mut self, host: &Host) {
        let Some(batch) = self.show.as_mut().and_then(|side| side.batches.pop_front()) else { return };
        let (generated, kept) = unshown(&batch.left);
        DROPPED.fetch_add(generated, Relaxed);
        if kept != 0 {
            LATE.fetch_add(1, Relaxed);
            self.show_of_batch(host, &batch, Shown::Kept);
        }
    }

    /// Shows `shown` of `batch` from the presents' own queue.
    fn show_of_batch(&mut self, host: &Host, batch: &Batch, shown: Shown) {
        // The pacer's thread: its pictures carry no markers of the title's frame.
        self.show_of(host, &batch.pictures, batch.window, shown, false, None, Some(batch.made));
        if let Some(side) = self.show.as_mut() {
            let sent = side.sent;
            if let Some(set) = side.sets.iter_mut().find(|set| Arc::ptr_eq(&set.pictures, &batch.pictures)) {
                set.read = sent;
            }
            // Until that list has run, wherever the set goes.
            side.retiring.push((sent, Box::new(batch.pictures.clone())));
            side.last = Some(Instant::now());
        }
    }

    /// The pictures of the title's last frame wait to be shown from the
    /// presents' own queue: `left` of them, made by our list sent last.
    fn to_show(&mut self, left: VecDeque<Shown>) {
        let (made, window) = (self.sent, self.window);
        let Some(pictures) = self.pictures.clone() else { return };
        if let Some(side) = self.show.as_mut() {
            side.batches.push_back(Batch { pictures, window, made, left });
        }
    }

    /// [`pacer`]'s step with the presents on their own queue: the oldest
    /// frame's next picture, once the card has made it and its time has come.
    fn show_next(&mut self, host: &Host) -> Next {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        let interval = self.cadence.interval.unwrap_or(Duration::from_micros(33_333));
        let Some(side) = self.show.as_mut() else { return Next::Idle };
        if side.batches.is_empty() {
            return Next::Idle;
        }
        let made = made_batches(side.batches.iter().map(|b| b.made), finished);
        if made == 0 {
            return Next::Wait(Duration::from_micros(500));
        }
        if made > 2 {
            // Too far behind: this frame's generated pictures are let go.
            self.catch_up_one(host);
            return Next::Again;
        }
        let batch = &side.batches[0];
        let count = batch.pictures.generated.len() as u32 + 1;
        let gap = interval / count;
        let now = Instant::now();
        let due = crate::show_queue::due(now, side.last, gap, made > 1);
        if due > now {
            return Next::Wait(due - now);
        }
        let last = side.last;
        let Some(mut batch) = side.batches.pop_front() else { return Next::Idle };
        let Some(shown) = batch.left.pop_front() else { return Next::Again };
        let _zone = bogdy_tracy::zone!("frame generation: show a waiting picture");
        self.show_of_batch(host, &batch, shown);
        if let Some(side) = self.show.as_mut() {
            side.last = Some(crate::show_queue::shown_at(due, now, last, gap));
            if !batch.left.is_empty() {
                side.batches.push_front(batch);
            }
        }
        Next::Again
    }

    // Both claimants hold PRESENTING through the deadline and DXGI call.
    // (On the presents' own queue the frames that wait there are caught up
    // with first: the generated pictures are let go, the title's own shown.)
    fn catch_up(&mut self, host: &Host) -> bool {
        let mut caught_up = false;
        while self.show.as_ref().is_some_and(|side| !side.batches.is_empty()) {
            self.catch_up_one(host);
            caught_up = true;
        }
        self.pace_anchor = None;
        let Some(due) = self.waiting else { return caught_up };
        self.reap();
        self.waiting = None;
        wait_for_picture(due);
        LATE.fetch_add(1, Relaxed);
        tracing::trace!(?due, wake = ?Instant::now(), "FSR kept picture claimed by title");
        self.kept(host, true);
        true
    }

    /// Our pictures for a frame of this size and format, with `count`
    /// generated ones, and our copies for the planes `over` it.
    fn pictures_for(&mut self, size: [u32; 2], format: DXGI_FORMAT, count: usize, over: &[Over]) -> Option<Arc<Pictures>> {
        let key = (size[0], size[1], format.0);
        let (over_descs, over_for): (Vec<_>, Vec<_>) = over.iter().map(|plane| describe(&plane.0.texture)).unzip();
        if let Some(side) = self.show.as_mut() {
            // Not the last frame's, which may wait yet: one nothing reads.
            let finished = side.reap();
            let fits = |p: &Pictures| p.made_for == key && p.generated.len() == count && p.over_for == over_for;
            side.asked += 1;
            // Those of another size, and those this many frames did without.
            // (Lists that still name one hold it: [`Self::retiring`] and
            // [`ShowSide::retiring`]; so does a batch.)
            let asked = side.asked;
            side.sets.retain(|set| fits(&set.pictures) && asked - set.used <= PICTURE_SET_IDLE);
            let batches = &side.batches;
            let states: Vec<SetState> = side
                .sets
                .iter()
                .map(|set| SetState {
                    fits: fits(&set.pictures),
                    read: set.read <= finished,
                    waits: batches.iter().any(|b| Arc::ptr_eq(&b.pictures, &set.pictures)),
                })
                .collect();
            let pixel = if format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 };
            let bytes = u64::from(size[0]) * u64::from(size[1]) * pixel * (count + 1 + over_for.len()) as u64;
            match set_for_frame(&states, most_sets(bytes)) {
                Set::Again(place) => {
                    side.sets[place].used = asked;
                    self.pictures = Some(side.sets[place].pictures.clone());
                    return self.pictures.clone();
                }
                Set::None => {
                    side.full = true;
                    return None;
                }
                Set::New => self.pictures = None,
            }
        }
        if let Some(p) =
            self.pictures.as_ref().filter(|p| p.made_for == key && p.generated.len() == count && p.over_for == over_for)
        {
            return Some(p.clone());
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let kept = texture(&desc, PICTURE_REST)?;
        let generated = (0..count).map(|_| texture(&desc, PICTURE_REST)).collect::<Option<Vec<_>>>()?;
        // As the title's, less what only its own use needs: a copy is
        // written by copies and read by the draw.
        let over = over_descs
            .into_iter()
            .zip(over)
            .map(|(mut desc, plane)| {
                desc.Alignment = 0;
                desc.Flags = D3D12_RESOURCE_FLAG_NONE;
                Some((texture(&desc, OVER_REST)?, plane.1))
            })
            .collect::<Option<Vec<_>>>()?;
        let made = Arc::new(Pictures { kept, generated, over, made_for: key, over_for });
        if let Some(old) = self.pictures.replace(made.clone()) {
            self.retire(Box::new(old));
        }
        if let Some(side) = self.show.as_mut() {
            side.sets.push(PictureSet { pictures: made.clone(), read: 0, used: side.asked });
            if side.sets.len() > side.most {
                side.most = side.sets.len();
                tracing::info!(sets = side.most, "frame generation: one more set of pictures for the presents' own queue");
            }
        }
        Some(made)
    }
}

/// Records with `record` into a list of `lists` whose last run has `finished`
/// (a new one if none has) and sends it with `send`, behind which a fence has
/// the value given, one more than the last `sent`. False if there was no list
/// or it did not run, or `submit` (asked once the list is recorded) says it is
/// not to be sent.
fn run_on(
    host: &Host,
    lists: &mut Vec<OwnList>,
    sent: &mut u64,
    finished: u64,
    owner: Generator,
    record: impl FnOnce(&ID3D12GraphicsCommandList),
    submit: impl FnOnce() -> bool,
    send: impl FnOnce(&ID3D12GraphicsCommandList, u64) -> windows::core::Result<()>,
) -> bool {
    let index = match lists.iter().position(|l| l.sent <= finished) {
        Some(i) => i,
        None => {
            // SAFETY: plain object creation.
            let made = unsafe {
                (|| -> windows::core::Result<OwnList> {
                    let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                    let list: ID3D12GraphicsCommandList =
                        host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                    list.Close()?;
                    Ok(OwnList { allocator, list, sent: 0 })
                })()
            };
            match made {
                Ok(list) => {
                    lists.push(list);
                    lists.len() - 1
                }
                Err(e) => {
                    tracing::warn!(error = %e, "frame generation: no host list");
                    return false;
                }
            }
        }
    };
    let own = &mut lists[index];
    // SAFETY: the list's last run has finished and `record` records into an open list.
    let recorded = unsafe {
        (|| -> windows::core::Result<()> {
            own.allocator.Reset()?;
            own.list.Reset(&own.allocator, None)?;
            record(&own.list);
            own.list.Close()
        })()
    };
    if let Err(error) = recorded {
        tracing::warn!(%error, "frame generation: a list of ours did not record");
        return false;
    }
    // Recording the back-buffer copy may itself have missed the spacing window.
    if !submit() {
        return false;
    }
    // The queue may have accepted the list before signaling failed.
    // Its resources cannot be reclaimed without a completion fence.
    let Some(next) = next_signal(*sent) else {
        crate::host::fail(format_args!("{owner:?} signal exhausted at {}", *sent));
    };
    if let Err(error) = send(&own.list, next) {
        crate::host::fail_hr(error.code(), format_args!("frame generation: a submitted list could not be tracked ({error})"));
    }
    *sent = next;
    own.sent = *sent;
    true
}

/// Makes FSR's context for `made`.
fn make_feature(made: Made) -> Option<Feature> {
    let _zone = bogdy_tracy::zone!("frame generation: make the feature");
    let (picture, render) = (made.picture, made.render);
    // (What the context takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the frame generation feature is made");
    let context = crate::fsrfg::Context::make([picture.0, picture.1], DXGI_FORMAT(picture.2), render, made.flags);
    memory("right after the frame generation feature is made");
    let context = match context {
        Ok(context) => context,
        Err(why) => {
            tracing::error!(
                picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                render = format_args!("{}x{}", render[0], render[1]),
                flags = format_args!("{:#x}", made.flags),
                "FSR frame generation: {why}; the title's frames are presented as they are"
            );
            return None;
        }
    };
    FEATURES.fetch_add(1, Relaxed);
    *held(&FSR_RUNS) = Some(context.provider.clone());
    tracing::info!(
        picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
        render = format_args!("{}x{}", render[0], render[1]),
        flags = format_args!("{:#x}", made.flags),
        version = %context.provider,
        card_memory_mb = context.memory / (1 << 20),
        "FSR frame generation: context made"
    );
    Some(Feature { context, made_for: made })
}

/// A plane the title lays over its picture (a title texture's host copy)
/// and the format it is read in.
pub(crate) type Over<'a> = (&'a crate::resource::HostTexture, DXGI_FORMAT);

/// `generator` goes off at the title's next present ([`switch`]) and stays
/// off: what failed would fail again.
fn give_up(generator: Generator, why: std::fmt::Arguments) {
    if GAVE_UP[generator.index()].set(why.to_string()).is_ok() {
        tracing::error!(
            "{} frame generation is off for the rest of the run: {why}; the other generator takes over where it can",
            generator.name()
        );
    }
}

fn keep_inputs(boundary: bool, active: u32, shared: bool, requested: u32) -> bool {
    active != 0 || shared || (!boundary && requested != 0)
}

// A generator boundary invalidates unshared history even when another
// generator is requested. Idle cleanup must also respect a pending start.
fn invalidate_inputs(boundary: bool) {
    let mut pending = held(&PENDING);
    if keep_inputs(boundary, generated_each(), shared_inputs(), wanted().1) {
        return;
    }
    if !CAPTURE_DIRTY.swap(false, Acquire) && !boundary {
        return;
    }
    INPUT_EPOCH.fetch_add(1, Release);
    let old = std::mem::take(&mut *pending);
    PENDING_ANY.store(false, Relaxed);
    let submitted = held(&SUBMITTED).take();
    crate::framewarp::clear_view();
    TRIM.store(true, Release);
    drop(pending);
    drop((old, submitted));
}

fn trim_copies<T>(pool: &Mutex<Vec<Arc<T>>>, retry: &AtomicBool, idle: impl FnOnce() -> bool) {
    let mut pool = match pool.try_lock() {
        Ok(pool) => pool,
        Err(std::sync::TryLockError::WouldBlock) => return,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
    };
    if !idle() {
        return;
    }
    let detached: smallvec::SmallVec<[Arc<T>; COPY_SLOTS]> =
        pool.extract_if(.., |pair| Arc::strong_count(pair) == 1).collect();
    retry.store(!pool.is_empty(), Release);
    drop(pool);
    drop(detached);
}

fn clean_idle_inputs() {
    if generated_each() != 0 || shared_inputs() || wanted().1 != 0 {
        return;
    }
    if CAPTURE_DIRTY.load(Acquire) {
        invalidate_inputs(false);
    }
    if TRIM.load(Acquire) {
        let epoch = INPUT_EPOCH.load(Acquire);
        trim_copies(&COPIES, &TRIM, || {
            INPUT_EPOCH.load(Acquire) == epoch && !wants_inputs() && wanted().1 == 0
        });
    }
}

/// Releases stopped FSR state only after its last submitted list finishes.
fn drop_finished(presenting: &mut Option<Presenting>) {
    if presenting
        .as_mut()
        .is_some_and(|p| p.reap() >= p.sent && p.show.as_mut().is_none_or(|side| side.reap() >= side.sent))
    {
        *presenting = None;
    }
}

fn wait_for_picture(at: Instant) {
    let remaining = at.saturating_duration_since(Instant::now());
    if !remaining.is_zero() {
        std::thread::sleep(remaining);
    }
}

fn deliver_kept(paired: bool, mut show: impl FnMut() -> Show) -> Show {
    let first = show();
    if paired && matches!(first, Show::NotSubmitted) { show() } else { first }
}

fn start_worker(
    slot: &OnceLock<Result<(), String>>,
    spawn: impl FnOnce() -> Result<(), String>,
) -> Result<(), &str> {
    slot.get_or_init(spawn).as_ref().map(|_| ()).map_err(String::as_str)
}

/// Takes up `wanted`, the generator and count asked for, at this present
/// of the title's where they are not the ones in use (the module's comment
/// says what each change does); the count in use after.
fn switch(
    presenting: &mut Option<Presenting>,
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    window: ([u32; 2], DXGI_FORMAT),
    (generator, wanted): (Generator, u32),
) -> u32 {
    let current = generated_each();
    if wanted == current && (wanted == 0 || running() == Some(generator)) {
        return current;
    }
    if wanted == 0 {
        if let Some(p) = presenting.as_mut() {
            // Show the last frame's own picture before the caller presents this one.
            p.catch_up(host);
            p.pause_fsr_proxy();
        }
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
        OBSERVED.clear();
        invalidate_inputs(true);
        tracing::info!("frame generation: off; the title's frames are presented as they are");
        return 0;
    }
    match presenting {
        Some(p) => {
            p.reset_cadence();
            p.failures = 0;
        }
        None => {
            let Some(made) = Presenting::new(Generator::Fsr, host, swap_chain, window) else {
                give_up(generator, format_args!("no fence"));
                return 0;
            };
            static PACER: OnceLock<Result<(), String>> = OnceLock::new();
            if let Err(reason) = start_worker(&PACER, || {
                let host = crate::host::host().ok_or("no gameplay host")?;
                std::thread::Builder::new().name("bogdy-frame-pacer".into())
                    .spawn(move || pacer(host)).map(|_| ()).map_err(|e| e.to_string())
            }) {
                give_up(generator, format_args!("pacer startup failed: {reason}"));
                return 0;
            }
            *presenting = Some(made);
        }
    }
    invalidate_inputs(true);
    GENERATED_EACH.store(wanted, Relaxed);
    RUNNING.store(generator.index() as u32 + 1, Relaxed);
    IDLE.store(0, Relaxed);
    tracing::info!(
        generated_each = wanted,
        "{} frame generation: on, {wanted} generated to each frame of the title ({}x)",
        generator.name(),
        wanted + 1
    );
    wanted
}

fn selected((generator, count): (Generator, u32)) -> Option<Generator> {
    (count != 0).then_some(generator)
}

/// The title presents `shown` (a title texture's host copy of `size`)
/// with the planes `over` it, in a window of `window`; `format` is the
/// swap chain's, which fits `shown`. True: its picture is shown by us,
/// after the frames generated before it. False: the caller presents it as
/// it always did (`plain`: it has to, the frame is read back at once), and
/// nothing of ours waits to be shown.
pub(crate) fn present(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    shown: &crate::resource::HostTexture,
    over: &[Over],
    size: [u32; 2],
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
) -> bool {
    let arrival = Instant::now();
    // The frame's colour without the interface (`crate::hudless`,
    // `SUSPECT_FSR_HUDLESS`, AMD's FSR only): this present's texture joins the
    // ring of textures the title presents, and the first copy submitted for
    // it since its last present, if any, is it. Consumed at every present, so
    // a copy of an earlier frame's composite is never taken for a later one's.
    let hudless = crate::hudless::presented(&shown.texture);
    crate::framewarp::finish_direct(host);
    *held(&SL_WARPED) = None;
    if crate::xefg::presents() {
        return false;
    }
    let target = wanted();
    let next = selected(target);
    // Resolve the old owner before starting another. Both inactive sides
    // keep draining even on the selected generator's zero-count route.
    if next != Some(Generator::Dlss) && running() == Some(Generator::Dlss) {
        streamline_off();
    }
    if next != Some(Generator::Fsr) {
        let mut fsr = held(&PRESENTING);
        if running() == Some(Generator::Fsr) {
            switch(&mut fsr, host, swap_chain, (window, format), (Generator::Fsr, 0));
        }
        drop_finished(&mut fsr);
    }
    if next != Some(Generator::Dlss)
        && let Some(side) = held(&SL_SIDE).as_mut()
        && (!side.retiring.is_empty() || side.pictures.is_some() || side.stretched.is_some() || side.warp_field.is_some())
        && side.reap() >= side.sent
    {
        side.release_images();
    }
    if next.is_none() {
        clean_idle_inputs();
        return false;
    }
    if target.0 == Generator::Dlss {
        return streamline_frame(host, swap_chain, shown, over, size, window, format, plain, target.1);
    }
    let mut presenting = held(&PRESENTING);
    tracing::trace!(?arrival, acquired = ?Instant::now(), "FSR title presenter lock");
    let _zone = bogdy_tracy::zone!("frame generation: present");
    let each = switch(&mut presenting, host, swap_chain, (window, format), target);
    if each == 0 {
        return false;
    }
    let generator = target.0;
    // AMD's swap chain (`crate::fsrfg::proxy`, `SUSPECT_FSR_FG_PROXY`) generates,
    // shows and paces FSR's frames itself.
    let amd_path = generator == Generator::Fsr && crate::fsrfg::proxy();
    if crate::framewarp::active() {
        // FSR FG takes no distortion field, and this path records no warp.
        crate::framewarp::note(crate::framewarp::WarpState::BlockedByFg);
    }
    let Some(p) = presenting.as_mut() else { return false };
    // (On the presents' own queue what waits is shown at its time, beside
    // this frame: the card has often not made it yet.)
    let caught_up = p.show.is_none() && p.catch_up(host);
    if !caught_up {
        p.reap();
    }
    if GAVE_UP[Generator::Fsr.index()].get().is_some() {
        return false;
    }
    if p.swap_chain != *swap_chain {
        p.swap_chain = swap_chain.clone();
        p.reset_cadence();
    }
    p.window = (window, format);
    TITLE_FRAMES.fetch_add(1, Relaxed);
    let step = p.cadence.arrive(arrival, focused_window(swap_chain));
    let inputs = take_submitted();
    // Why this frame is presented as it is, if it is.
    let aside = |p: &mut Presenting, counter: &AtomicU64| {
        counter.fetch_add(1, Relaxed);
        let why = if std::ptr::eq(counter, &NO_INPUTS) {
            1
        } else if std::ptr::eq(counter, &NO_CAMERA) {
            2
        } else if std::ptr::eq(counter, &STEPPED_ASIDE) {
            3
        } else {
            4
        };
        idled(generator, why);
        p.cut();
        // AMD's swap chain presents it as it is, generating nothing before it.
        if amd_path {
            p.pause_fsr_proxy();
        }
        // The caller presents it on the presents' own queue: behind what waits.
        if p.show.is_some() {
            p.catch_up(host);
        }
        if let Some(at) = p.cadence.earliest_real() {
            wait_for_picture(at);
        }
        p.cadence.paired = false;
        false
    };
    if plain {
        return aside(p, &STEPPED_ASIDE);
    }
    let Some(step) = step else {
        tracing::trace!("FSR warm-up or discontinuity, presenting real frame");
        p.cut();
        if amd_path {
            p.pause_fsr_proxy();
        }
        if p.show.is_some() {
            p.catch_up(host);
        }
        return false;
    };
    let Some(inputs) = inputs else { return aside(p, &NO_INPUTS) };
    let Some(view) = inputs.camera.as_ref().and_then(|camera| View::of(camera, &inputs)) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                camera = ?inputs.camera,
                planes = ?inputs.planes,
                fov = inputs.fov,
                "frame generation: the title's viewport record is not the camera of its upscaler dispatch (no \
                 record, axes not of length one and at right angles, or other planes or field of view); such frames \
                 are presented as they are (said once; counted)"
            );
        }
        return aside(p, &NO_CAMERA);
    };
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!(
                camera = ?inputs.camera,
                render = format_args!("{}x{}", inputs.render[0], inputs.render[1]),
                motion_vectors = format_args!("{}x{} scale {} {}", inputs.vectors_size[0], inputs.vectors_size[1], inputs.vectors_scale[0], inputs.vectors_scale[1]),
                jitter = format_args!("{} {}", inputs.jitter[0], inputs.jitter[1]),
                depth_inverted = inputs.depth_inverted,
                picture = format_args!("{}x{} format {}", size[0], size[1], format.0),
                window = format_args!("{}x{}", window[0], window[1]),
                planes_over = over.len(),
                "frame generation: the first frame with inputs"
            );
        }
    }
    let failed = &FAILED[generator.index()];
    // Under AMD's swap chain FSR reads the back buffer our picture is drawn
    // into (stretched to the window): its context is made for the window.
    let display = if amd_path { window } else { size };
    let rect = [0, 0, display[0] as i32, display[1] as i32];
    let picture = (display[0], display[1], format.0);
    let wanted = Made {
        picture,
        render: inputs.render,
        flags: crate::fsrfg::flags(inputs.depth_inverted, inputs.vectors_jittered, inputs.vectors_at_output, format),
    };
    if p.refused == Some(wanted) {
        return aside(p, failed);
    }
    // Before our copies of the title's planes are written again, AMD's
    // presents that still draw the last ones have been made.
    if amd_path && let Err(result) = crate::fsrfg::finish_interface() {
        give_up(generator, format_args!("AMD's swap chain's presents could not be waited for (FidelityFX {result})"));
        return aside(p, failed);
    }
    // AMD's swap chain has its own pictures for the generated frames.
    let count = if amd_path { 0 } else { each as usize };
    let Some(pictures) = p.pictures_for(size, format, count, over) else {
        if p.show.as_mut().is_some_and(|side| std::mem::take(&mut side.full)) {
            // Every set of the presents' own queue waits or is read: this
            // frame is presented as it is.
            return aside(p, &STEPPED_ASIDE);
        }
        give_up(generator, format_args!("no textures for the generated frames"));
        return aside(p, failed);
    };
    let fresh_proxy = amd_path && !p.feature.as_ref().is_some_and(|f| f.made_for == wanted);
    if fresh_proxy {
        // The context before is configured off the swap chain first.
        p.pause_fsr_proxy();
    }
    let reset = present_gap(generator) | p.anew || inputs.reset || p.earlier.is_none() || fresh_proxy;
    let mut feature = p.feature.clone().filter(|f| f.made_for == wanted);
    let mut made = None;
    // Why the generation failed, if it did.
    let mut failure: Option<String> = None;
    let swap_chain = p.swap_chain.as_raw();
    let frame_ms = step.as_secs_f32() * 1000.0;
    // Only where the interface is no plane of the present and FSR generates.
    // (Never under AMD's swap chain, whose input is the back buffer.)
    let hudless = if over.is_empty() && generator == Generator::Fsr && !amd_path { hudless } else { None };
    let ran = p.run(host, |list| {
        if feature.is_none() {
            made = Some(make_feature(wanted).map(Arc::new));
            feature = made.clone().flatten();
        }
        // SAFETY: an open list of ours; the title's textures, read where
        // the layouts they have hold a copy's read or bracketed to where
        // one does (`crate::barriers::bracket`); our pictures and copies in
        // their states of rest, which they are left in.
        unsafe {
            let (mut read, mut unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_SOURCE);
            for plane in over {
                let (there, from) = crate::barriers::bracket(plane.0, crate::barriers::ACCESS_COPY_SOURCE);
                read.extend(there);
                unread.extend(from);
            }
            crate::barriers::record_textures(list, &read);
            list.ResourceBarrier(&[transition(&pictures.kept, PICTURE_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&pictures.kept, &shown.texture);
            for ((ours, _), plane) in pictures.over.iter().zip(over) {
                list.ResourceBarrier(&[transition(ours, OVER_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyResource(ours, &plane.0.texture);
                list.ResourceBarrier(&[transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, OVER_REST)]);
            }
            crate::barriers::record_textures(list, &unread);
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            if let Some(feature) = &feature {
                let to_write: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, PICTURE_REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS))
                    .collect();
                if !to_write.is_empty() {
                    list.ResourceBarrier(&to_write);
                }
                // The colour without the interface, read by the configuration
                // (ours, a copy's destination at rest).
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    )]);
                }
                let [right, up, forward, position] = view.axes();
                let frame = crate::fsrfg::Frame {
                    swap_chain,
                    depth: &inputs.copies.depth,
                    vectors: &inputs.copies.vectors,
                    picture: &pictures.kept,
                    output: pictures.generated.first(),
                    size: display,
                    rect,
                    format,
                    render: inputs.render,
                    jitter: inputs.jitter,
                    vectors_scale: inputs.vectors_scale,
                    planes: inputs.planes,
                    fov: inputs.fov,
                    frame_ms,
                    reset,
                    position,
                    up,
                    right,
                    forward,
                    hudless: hudless.as_ref(),
                };
                failure = feature.context.generate(list, &frame).err();
                let to_show: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, PICTURE_REST))
                    .collect();
                if !to_show.is_empty() {
                    list.ResourceBarrier(&to_show);
                }
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
            }
            list.ResourceBarrier(&[transition(&pictures.kept, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, PICTURE_REST)]);
        }
    });
    // What the list names, until it has run.
    // (`SUSPECT_FSR_HUDLESS`: the copy and its ring lease too, so the ring does
    // not write over it before the list has run.)
    let hudless_lease = hudless.as_ref().and_then(crate::hudless::hold);
    p.retire(Box::new((pictures.clone(), inputs.copies.clone(), feature.clone(), hudless.clone(), hudless_lease)));
    // NR can release its output on the very next present. Its own fence
    // covers evaluation, while this list has a later, independent fence.
    if shown.rest().is_some() {
        p.retire(Box::new(shown.texture.clone()));
    }
    match made {
        Some(Some(new)) => {
            if let Some(old) = p.feature.replace(new) {
                p.retire(Box::new(old));
            }
        }
        Some(None) => p.refused = Some(wanted),
        None => {}
    }
    if !ran {
        // Nothing of ours ran: the caller's copy shows the frame.
        give_up(generator, format_args!("a list of ours did not run"));
        return aside(p, failed);
    }
    if feature.is_none() || failure.is_some() {
        failed.fetch_add(1, Relaxed);
        if let Some(why) = failure {
            static SAID: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
            if !SAID[generator.index()].swap(true, Relaxed) {
                tracing::error!(
                    "{} frame generation: {why}; the frame is presented as it is (said once; counted)",
                    generator.name()
                );
            }
            p.failures += 1;
            if p.failures >= FAILURES_TO_GIVE_UP {
                give_up(generator, format_args!("{FAILURES_TO_GIVE_UP} generations failed in a row, the last: {why}"));
            }
        }
        if amd_path {
            // AMD's swap chain is told to stop and the caller presents it.
            return aside(p, failed);
        }
        // The title's picture is in ours: shown from there, once.
        if p.show.is_some() {
            p.cut();
            p.to_show(VecDeque::from([Shown::Kept]));
            drop(presenting);
            WAITING.notify_one();
            return true;
        }
        return p.real_only(host, "generation failed");
    }
    p.failures = 0;
    IDLE.store(0, Relaxed);
    p.anew = false;
    p.earlier = Some(view);
    RESETS.fetch_add(u64::from(reset), Relaxed);
    GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
    if amd_path {
        // The title's own picture is put into AMD's buffer and presented here,
        // on the thread that configured and prepared the frame, so its
        // callbacks see this frame's inputs; it generates and shows the
        // frame before it, paced by its own thread.
        // With our own panel up (F10, F9) the planes go into the picture first,
        // under the panel: AMD's present callback would draw them over it.
        let ui = (!crate::overlay::shown()).then(|| crate::fsrfg::PresentUi { planes: pictures.over.clone(), size: window, format });
        if matches!(p.show_with(host, Shown::Kept, true, ui), Show::NotSubmitted) {
            return aside(p, failed);
        }
        return true;
    }
    if p.show.is_some() {
        // Each at its step behind the last one shown, once the card has made
        // them ([`Presenting::show_next`]).
        p.to_show((0..each as usize).map(Shown::Generated).chain([Shown::Kept]).collect());
        drop(presenting);
        WAITING.notify_one();
        return true;
    }
    debug_assert_eq!(each, 1);
    if !p.cadence.permit(Instant::now(), caught_up) {
        DROPPED.fetch_add(1, Relaxed);
        return p.real_only(host, if caught_up { "catch-up" } else { "spacing" });
    }
    let before = p.sent;
    let first = p.show(host, Shown::Generated(0), true);
    // With `SUSPECT_FG_PACE_MADE=1` the title's own picture is due when the card
    // has made that one (`pacer`), not at the CPU's present.
    p.pace_anchor = (pace_from_made() && p.sent != before).then_some((p.sent, arrival));
    let Some(due) = p.cadence.interval.and_then(|interval| first.due(interval)) else {
        DROPPED.fetch_add(1, Relaxed);
        p.pace_anchor = None;
        p.cut();
        return match first {
            Show::Called { hr, .. } if hr > 0 => {
                // Occlusion and other statuses are ambiguous. Do not replay.
                UNDELIVERED.fetch_add(1, Relaxed);
                true
            }
            _ => p.real_only(host, "generated picture rejected or unavailable"),
        };
    };
    if let Show::Called { returned, .. } = first {
        tracing::trace!(?due, ?returned, already_due = returned >= due, "FSR kept deadline");
    }
    p.waiting = Some(due);
    // Before the pacer can take the kept picture and find its present failed.
    OBSERVED.shown(Backend::Fsr, each + 1);
    drop(presenting);
    WAITING.notify_one();
    true
}

/// DLSS, through Streamline: the frames generated to each of the title's
/// as last given to it (0: off); the camera of the last frame given to
/// DLSS-G; our lists (and the HUD-less picture) for the tags, which are not
/// shown by us and start no pacer.
static SL_EACH: AtomicU32 = AtomicU32::new(0);
static SL_EARLIER: Mutex<Option<View>> = Mutex::new(None);
static SL_SIDE: Mutex<Option<Presenting>> = Mutex::new(None);

// The presentation thread keeps the last eight valid Streamline counts, one
// per byte. F10 can read a single snapshot without another SDK call or lock.
static SL_PRESENTS: AtomicU64 = AtomicU64::new(0);

// Streamline reports the preceding present. Clear the old history on a
// reset and discard the reset present itself when its count arrives.
fn continuous_interval(skip_previous: &AtomicBool, reset: bool) -> bool {
    !skip_previous.swap(reset, Relaxed) && !reset
}

fn recent_presents(previous: u64, continuous: bool, state: Option<(u32, u32, u32)>) -> u64 {
    match state {
        Some((0, n @ 1..=255, _)) if continuous => (previous << 8) | u64::from(n),
        _ => 0,
    }
}

/// Takes in `state`, what Streamline says of the preceding present, with
/// `active` frames asked for to each of the title's. Only a `continuous`
/// reading that shows generated frames counts as generating.
fn note_streamline(active: u32, continuous: bool, state: Option<(u32, u32, u32)>) {
    let history = recent_presents(SL_PRESENTS.load(Relaxed), continuous, state);
    SL_PRESENTS.store(history, Relaxed);
    let presented = (history & 0xff) as u32;
    OBSERVED.shown(Backend::Dlss, presented.min(active + 1));
}

/// Streamline shows no generated frames from here: off, paused, failed,
/// set anew or resized.
fn forget_streamline() {
    SL_PRESENTS.store(0, Relaxed);
    OBSERVED.clear();
}

/// Counts are generated frames. Streamline's observations include the real
/// frame too. None means the requested mode hasn't taken effect yet.
fn dlss_status(asked: u32, most: u32, recent: Option<u64>) -> String {
    use bogdy_core::i18n::{format, text};
    let configured = asked.min(most) + 1;
    let mut said = match recent {
        None => text("status.fg_dlss_next").to_owned(),
        Some(0) => format("status.fg_dlss_waiting", &[&configured]),
        Some(history) => {
            let counts = history.to_ne_bytes();
            let samples = counts.iter().filter(|&&n| n != 0).count();
            let shown: u32 = counts.into_iter().map(u32::from).sum();
            let average = f64::from(shown) / samples as f64;
            format("status.fg_dlss_average", &[&configured, &format_args!("{average:.1}")])
        }
    };
    if asked > most {
        said.push(' ');
        said.push_str(&format("status.fg_dlss_cap", &[&(asked + 1), &(most + 1)]));
    }
    said
}

/// Streamline's frame generation off, its resources kept.
fn streamline_off() {
    crate::streamline::dlssg(false, 1);
    forget_streamline();
    SL_EACH.store(0, Relaxed);
    GENERATED_EACH.store(0, Relaxed);
    RUNNING.store(0, Relaxed);
    invalidate_inputs(true);
    *held(&SL_EARLIER) = None;
    tracing::info!("DLSS frame generation: off; the title's frames are presented as they are");
}

/// The HUD-less picture for Streamline where the title's picture is
/// stretched to the window: a render target of the window's size and
/// format, in [`PICTURE_REST`] between uses, made again when either changes.
fn sl_stretched(side: &mut Presenting, window: [u32; 2], format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let made = &mut side.stretched;
    if let Some((t, w, f)) = made.as_ref()
        && *w == window
        && *f == format.0
    {
        return Some(t.clone());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(window[0]),
        Height: window[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let t = texture(&desc, PICTURE_REST)?;
    // The one made before may still be read by lists in flight.
    if let Some((old, _, _)) = made.replace((t.clone(), window, format.0)) {
        side.retire(Box::new(old));
    }
    Some(t)
}

// A field describes this frame's warp only. An unsuccessful warp can still
// have recorded GPU work, but its output must never reach either picture.
fn use_warped_picture(path: Option<crate::framewarp::WarpPath>, warped: bool, recorded: bool) -> bool {
    use crate::framewarp::WarpPath;
    warped && match path {
        Some(WarpPath::FrameGeneration) => true,
        Some(WarpPath::RotationField) => recorded,
        _ => false,
    }
}

/// The title presents a frame with DLSS chosen, `count` frames to be
/// generated to each. Its camera and inputs are given to Streamline
/// for the present the caller then makes as it always does (false: the
/// caller presents), which Streamline turns into the generated frames and
/// this one, each shown at its time. A frame without inputs (a menu, the
/// loading screen, one read back at once) has DLSS-G off for its present.
#[allow(clippy::too_many_arguments)]
fn streamline_frame(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    shown: &crate::resource::HostTexture,
    _over: &[Over],
    size: [u32; 2],
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
    count: u32,
) -> bool {
    let _zone = bogdy_tracy::zone!("frame generation: Streamline's inputs");
    if running() != Some(Generator::Dlss) {
        invalidate_inputs(true);
    }
    debug_assert_ne!(count, 0);
    let changed = count != SL_EACH.load(Relaxed);
    if changed {
        forget_streamline();
        SL_EACH.store(count, Relaxed);
        GENERATED_EACH.store(count, Relaxed);
        RUNNING.store(Generator::Dlss.index() as u32 + 1, Relaxed);
        tracing::info!(
            generated_each = count,
            "DLSS frame generation: on, {count} generated to each frame of the title ({}x); Streamline presents \
             and paces",
            count + 1
        );
    }
    TITLE_FRAMES.fetch_add(1, Relaxed);
    let inputs = take_submitted();
    let frame = crate::reflex::presenting_frame();
    let mut earlier = held(&SL_EARLIER);
    let mut side = held(&SL_SIDE);
    if let Some(p) = side.as_mut() {
        p.reap();
    }
    static SL_WAS_ON: AtomicBool = AtomicBool::new(false);
    let off = |earlier: &mut Option<View>, counter: &AtomicU64, reason: &'static str| {
        counter.fetch_add(1, Relaxed);
        forget_streamline();
        *earlier = None;
        if SL_WAS_ON.swap(false, Relaxed) {
            tracing::info!(reason, "DLSS frame generation: paused for frame");
        }
        crate::streamline::dlssg(false, count);
        false
    };
    if plain {
        return off(&mut earlier, &STEPPED_ASIDE, "plain");
    }
    let Some(inputs) = inputs else { return off(&mut earlier, &NO_INPUTS, "no_inputs") };
    let Some(view) = inputs.camera.as_ref().and_then(|camera| View::of(camera, &inputs)) else {
        return off(&mut earlier, &NO_CAMERA, "no_camera");
    };
    if frame == 0 {
        // No Reflex marker carries this present: its constants would
        // match none.
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!("DLSS frame generation: a present without a Reflex frame; such frames are not generated to (said once)");
        }
        return off(&mut earlier, &FAILED[Generator::Dlss.index()], "no_reflex");
    }
    // Track window focus so Alt-Tabbing never permanently exhausts SL_STUCK_TRIES
    // and regaining focus immediately re-arms Streamline DLSS-G.
    let focused = focused_window(swap_chain);
    static WAS_FOCUSED: AtomicBool = AtomicBool::new(true);
    let focus_regained = focused && !WAS_FOCUSED.swap(true, Relaxed);
    if !focused {
        WAS_FOCUSED.store(false, Relaxed);
    }
    // A new render, vector or window size or format (F10, the ultrawide
    // switch) starts the history anew too, as LARP More Better (6b3e6c00)
    // and LMB do: the previous frame's picture no longer lines up.
    static SHAPE: Mutex<Option<([u32; 2], [u32; 2], [u32; 2], i32)>> = Mutex::new(None);
    let reshaped = differs(&SHAPE, (inputs.render, inputs.vectors_size, window, format.0));
    if focus_regained | present_gap(Generator::Dlss) | reshaped {
        *earlier = None;
    }
    // For 21:9 and 32:9: DLSS-G's aspect comes from the title's viewport
    // record, Ray Reconstruction's from the render size. Said once if they
    // part, which would put DLSS-G's matrices off the picture.
    let render_aspect = inputs.render[0] as f32 / inputs.render[1].max(1) as f32;
    if (view.aspect - render_aspect).abs() > 0.01 * render_aspect {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                camera = view.aspect,
                render = render_aspect,
                "DLSS frame generation: the camera's aspect is not the render size's (said once)"
            );
        }
    }
    let [right, up, forward, position] = view.axes();
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    let mut constants = crate::streamline::Constants::default();
    constants.view_to_clip = single(&view.to_clip);
    constants.clip_to_view = single(&view.from_clip);
    let reset = view.set_history(&mut constants, earlier.as_ref(), inputs.reset);
    constants.jitter = inputs.jitter;
    // Streamline wants the vectors normalised (a screen's width is 1): the
    // upscaler's scale (to pixels of the vectors' texture) over that size,
    // as the ported code gives it.
    constants.mvec_scale = [
        scale(inputs.vectors_scale[0]) / inputs.vectors_size[0].max(1) as f32,
        scale(inputs.vectors_scale[1]) / inputs.vectors_size[1].max(1) as f32,
    ];
    constants.position = position;
    constants.up = up;
    constants.right = right;
    constants.forward = forward;
    constants.near = view.near;
    constants.far = view.far;
    constants.fov = view.fov;
    constants.aspect = view.aspect;
    constants.depth_inverted = u8::from(inputs.depth_inverted);
    constants.camera_motion_included = 1;
    constants.motion_vectors_3d = 0;
    constants.motion_vectors_jittered = u8::from(inputs.vectors_jittered);
    if !crate::streamline::set_constants(frame, &constants) {
        return off(&mut earlier, &FAILED[Generator::Dlss.index()], "set_constants");
    }
    if side.is_none() {
        *side = Presenting::new(Generator::Dlss, host, swap_chain, (window, format));
    }
    let Some(p) = side.as_mut() else { return off(&mut earlier, &FAILED[Generator::Dlss.index()], "presenting_new") };
    // The HUD-less colour, at the back buffer's size: the title's picture
    // before its interface planes and our panel go over it (a copy where it
    // has the window's size, drawn stretched where not). With it DLSS-G
    // leaves the interface and the panel out of what it moves.
    // With an exposure offset the back buffer is drawn through `planes`
    // (`host.rs`, `exposed`; not with Frame Warp): the HUD-less picture is
    // drawn the same way, or every pixel would differ from the back buffer
    // and pass for interface, which DLSS-G holds still.
    let exposed = crate::planes::exposure_active() && !crate::framewarp::active();
    let stretch = size != window || exposed;
    let hudless: Option<ID3D12Resource> = if !stretch {
        p.pictures_for(size, format, 0, &[]).map(|pictures| pictures.kept.clone())
    } else {
        sl_stretched(p, window, format)
    };
    let mut tagged = false;
    let mut warped_for_present: Option<ID3D12Resource> = None;
    let path = crate::framewarp::generation_path(p.field_refused);
    if crate::framewarp::active() {
        // Say why no warp is recorded under DLSS-G; a recorded one says its own.
        use crate::framewarp::{WarpState, fg_blocker, note};
        if hudless.is_some() && stretch {
            note(WarpState::Stretched);
        } else if path.is_none() {
            note(fg_blocker(p.field_refused));
        }
    }
    let mut work = crate::framewarp::WarpWork::default();
    let mut field = p.warp_field.take();
    let mut field_recorded = false;
    let mut field_failed = false;
    let ran = p.run(host, |list| {
        // SAFETY: an open list of ours; the title's picture read where its
        // layout holds a copy's read or bracketed to where one does; our
        // picture and input copies in their states of rest, left in them.
        unsafe {
            if let Some(kept) = &hudless {
                if stretch {
                    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
                    crate::barriers::record_textures(list, &read);
                    list.ResourceBarrier(&[transition(kept, PICTURE_REST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                    crate::planes::record(host, list, kept, window, format, &shown.texture, format, false);
                    list.ResourceBarrier(&[transition(kept, D3D12_RESOURCE_STATE_RENDER_TARGET, PICTURE_REST)]);
                    crate::barriers::record_textures(list, &unread);
                } else {
                    let target = path.and_then(|path| {
                        let fw_in = crate::framewarp::WarpFrameInputs {
                            depth: inputs.copies.depth.clone(),
                            depth_size: inputs.render,
                            depth_inverted: inputs.depth_inverted,
                            reset,
                            view,
                            consumed: inputs.consumed,
                        };
                        crate::framewarp::record_warp(
                            host,
                            list,
                            shown,
                            window,
                            format,
                            &fw_in,
                            path,
                            &mut work,
                        )
                    });
                    // After the first warp explicitly write a zero field on
                    // still frames. Never recycle the preceding rotation.
                    if path == Some(crate::framewarp::WarpPath::RotationField) && (target.is_some() || field.is_some()) {
                        // Keep the old identity alive across replacement so its
                        // address cannot be recycled by the new allocation.
                        let old = field.as_ref().map(|f| f.texture.clone());
                        match crate::framewarp::field::Field::ensure(&mut field, &host.device, window) {
                            Ok(()) => {
                                crate::framewarp::tag_new(old.as_ref(), field.as_ref().map(|f| &f.texture), |texture| {
                                    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                                    crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, texture);
                                });
                                drop(old);
                                field_recorded = field.as_ref().is_some_and(|f| {
                                    f.record(list, &view, &target.unwrap_or(view), constants.mvec_scale)
                                });
                                field_failed = !field_recorded;
                            }
                            Err(error) => {
                                tracing::warn!(%error, "frame warp: could not create the DLSS-G distortion field");
                                field_failed = true;
                            }
                        }
                    }
                    let fw_src = work.output.as_ref().filter(|_| use_warped_picture(path, target.is_some(), field_recorded));
                    let (read, unread) = if fw_src.is_none() {
                        crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_SOURCE)
                    } else {
                        Default::default()
                    };
                    crate::barriers::record_textures(list, &read);
                    list.ResourceBarrier(&[transition(kept, PICTURE_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
                    list.CopyResource(kept, fw_src.unwrap_or(&shown.texture));
                    list.ResourceBarrier(&[transition(kept, D3D12_RESOURCE_STATE_COPY_DEST, PICTURE_REST)]);
                    crate::barriers::record_textures(list, &unread);
                    if fw_src.is_some() {
                        warped_for_present = Some(kept.clone());
                    }
                }
            }
        }
        let extent = |w: u32, h: u32| crate::streamline::Extent { top: 0, left: 0, width: w, height: h };
        tagged = crate::streamline::tag(
            frame,
            list,
            crate::streamline::Tag {
                texture: &inputs.copies.depth,
                state: INPUT_REST.0 as u32,
                extent: extent(inputs.render[0], inputs.render[1]),
            },
            crate::streamline::Tag {
                texture: &inputs.copies.vectors,
                state: INPUT_REST.0 as u32,
                extent: extent(inputs.vectors_size[0], inputs.vectors_size[1]),
            },
            hudless.as_ref().map(|kept| crate::streamline::Tag {
                texture: kept,
                state: PICTURE_REST.0 as u32,
                extent: extent(window[0], window[1]),
            }),
            field.as_ref().filter(|_| field_recorded).map(|f| crate::streamline::Tag {
                texture: &f.texture,
                state: crate::framewarp::field::REST.0 as u32,
                extent: extent(f.size[0], f.size[1]),
            }),
        );
    });
    work.bind_private(&p.fence, p.sent, ran);
    let has_hudless = hudless.is_some();
    p.retire(Box::new((hudless, inputs.copies.clone())));
    // NR can release its output on the very next present. Its own fence
    // covers evaluation, while this list has a later, independent fence.
    if shown.rest().is_some() {
        p.retire(Box::new(shown.texture.clone()));
    }
    if work.output.is_some() || field_recorded {
        p.retire(Box::new((work, field.as_ref().filter(|_| field_recorded).cloned())));
    }
    if field_failed || (field_recorded && !tagged) {
        p.field_refused = true;
        crate::framewarp::note(crate::framewarp::WarpState::FieldRefused);
        tracing::warn!("frame warp: distortion field unavailable, leaving DLSS-G unwarped until resize");
    } else if crate::framewarp::active() {
        p.warp_field = field;
    }
    if !ran || !tagged {
        *held(&SL_WARPED) = None;
        return off(&mut earlier, &FAILED[Generator::Dlss.index()], "tag_failed");
    }
    *held(&SL_WARPED) = warped_for_present;
    static REARM_GRACE: AtomicU32 = AtomicU32::new(0);
    const POST_REARM_GRACE: u32 = 5;
    static SKIP_PREVIOUS: AtomicBool = AtomicBool::new(false);
    let continuous = continuous_interval(&SKIP_PREVIOUS, reset);
    let rearm = |requested, grace| {
        forget_streamline();
        SKIP_PREVIOUS.store(true, Relaxed);
        let result = crate::streamline::dlssg_rearm(requested);
        if let Some(actual) = result {
            SL_EACH.store(actual, Relaxed);
            GENERATED_EACH.store(actual, Relaxed);
        }
        // Only allow estimated presentations after a successful off call.
        REARM_GRACE.store(if result.is_some() { grace } else { 0 }, Relaxed);
        result
    };
    let active_count = if focus_regained {
        let Some(rearmed) = rearm(count, POST_REARM_GRACE) else {
            // Focus recovery already cleared the previous view and tried Off.
            // Do not send a second slDLSSGSetOptions on this frame (#227).
            FAILED[Generator::Dlss.index()].fetch_add(1, Relaxed);
            SL_WAS_ON.store(false, Relaxed);
            tracing::warn!(
                requested = count,
                "DLSS frame generation: window focus regained; re-arm failed, will retry on the next eligible present"
            );
            return false;
        };
        tracing::info!(
            generated_each = rearmed,
            "DLSS frame generation: window focus regained; DLSS-G re-enable scheduled"
        );
        rearmed
    } else {
        let Some(active) = crate::streamline::dlssg(true, count) else {
            return off(&mut earlier, &FAILED[Generator::Dlss.index()], "dlssg_on_failed");
        };
        active
    };
    SL_WAS_ON.store(true, Relaxed);
    if active_count != count {
        SL_EACH.store(active_count, Relaxed);
        GENERATED_EACH.store(active_count, Relaxed);
    }
    let continuous = continuous && focused && !changed && active_count == count;
    *earlier = Some(view);
    RESETS.fetch_add(u64::from(reset), Relaxed);
    GENERATED[Generator::Dlss.index()].fetch_add(u64::from(active_count), Relaxed);
    // How DLSS-G stands (as of the last present), each frame: a change of
    // status is said at once, the rest every ten seconds or so. As the ported code
    // does: on, asked for 2 or more, yet showing one frame a present for
    // SL_STUCK_AFTER presents in a row, it is switched off (on again at the
    // next frame), at most SL_STUCK_TRIES times until it shows more again.
    let state = crate::streamline::dlssg_state();
    // This reading covers the preceding interval. Exclude transitions and
    // record it before F9 applies its post-rearm grace estimate.
    note_streamline(active_count, continuous, state);
    let (status, presented) = if let Some((status, presented, most)) = state {
        // The panel's shown rate (F9) counts only the frames Streamline actually
        // generated. Allow a brief post-rearm grace window (5 presents) so
        // Alt-Tab recovery does not flicker to 1x, but never fabricate generated
        // frames when DLSS-G has genuinely stopped (#157).
        let grace = REARM_GRACE.fetch_update(Relaxed, Relaxed, |n| Some(n.saturating_sub(1))).unwrap_or(0);
        let extra = if presented >= 2 {
            REARM_GRACE.store(0, Relaxed);
            presented - 1
        } else if status == 0 && focused && grace > 0 {
            active_count
        } else {
            0
        };
        crate::metrics::presented(u64::from(extra));
        // What the menu offers and a count asked for is held to (monotonic: a
        // transient 1 on resume never downgrades an offered 4x).
        raise_most(&DLSS_MOST, most);
        if presented >= 2 {
            DLSS_MOST_SETTLED.store(true, Relaxed);
        }
        static STATUS: AtomicU32 = AtomicU32::new(0);
        if STATUS.swap(status, Relaxed) != status {
            tracing::warn!(
                status = format_args!("{status:#x}"),
                "DLSS frame generation: DLSS-G status changed (0 fine; bits: 1 resolution too low, \
                 2 Reflex not seen, 4 HDR format, 8 constants invalid, 16 GetCurrentBackBufferIndex not called)"
            );
        }
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let mut last = held(&LAST);
        if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            *last = Some(Instant::now());
            tracing::info!(
                status = format_args!("{status:#x}"),
                presented_each = presented,
                most_generated = most,
                hudless = has_hudless,
                "DLSS frame generation: running"
            );
        }
        (status, presented)
    } else {
        // Issue #205: persistent slDLSSGGetState failures must still feed stuck-FG recovery
        // rather than silently bypassing it.
        (u32::MAX, 1)
    };
    static STUCK: AtomicU32 = AtomicU32::new(0);
    static TRIES: AtomicU32 = AtomicU32::new(0);
    static LAST_RETRY: Mutex<Option<Instant>> = Mutex::new(None);
    const SL_STUCK_AFTER: u32 = 90;
    const SL_STUCK_TRIES: u32 = 3;
    const SL_RETRY_COOLDOWN: Duration = Duration::from_secs(15);
    if focus_regained || presented >= 2 {
        STUCK.store(0, Relaxed);
        TRIES.store(0, Relaxed);
        *held(&LAST_RETRY) = None;
    } else if !focused {
        // While Alt-Tabbed / unfocused, DWM pauses DLSS-G frame pacing;
        // never burn retry attempts while unfocused.
        STUCK.store(0, Relaxed);
    } else if TRIES.load(Relaxed) < SL_STUCK_TRIES {
        let stuck = STUCK.fetch_add(1, Relaxed) + 1;
        if stuck >= SL_STUCK_AFTER {
            STUCK.store(0, Relaxed);
            let tries = TRIES.fetch_add(1, Relaxed) + 1;
            *held(&LAST_RETRY) = Some(Instant::now());
            // During stuck retries keep reporting only observed presentations.
            let outcome = if rearm(active_count, 0).is_some() {
                "DLSS-G re-enable scheduled"
            } else {
                "DLSS-G re-arm failed"
            };
            tracing::warn!(
                presents = SL_STUCK_AFTER,
                tries,
                state_ok = state.is_some(),
                status = format_args!("{status:#x}"),
                "DLSS frame generation: showed one frame per present; {outcome}"
            );
        }
    } else {
        // Issue #67 / #205: 30-fps pause/map screens or transient SDK errors can exhaust
        // SL_STUCK_TRIES while the window stays focused. After a cooldown, re-arm automatically
        // so gameplay recovers FG without needing an Alt-Tab cycle.
        let ready_to_rearm = held(&LAST_RETRY).is_some_and(|t| t.elapsed() >= SL_RETRY_COOLDOWN);
        if ready_to_rearm {
            STUCK.store(0, Relaxed);
            TRIES.store(0, Relaxed);
            *held(&LAST_RETRY) = Some(Instant::now());
            *earlier = None;
            match rearm(active_count, POST_REARM_GRACE) {
                Some(rearmed) => tracing::info!(
                    generated_each = rearmed,
                    state_ok = state.is_some(),
                    status = format_args!("{status:#x}"),
                    "DLSS frame generation: cooldown elapsed after stuck retries; DLSS-G re-enable scheduled"
                ),
                None => tracing::warn!(
                    requested = active_count,
                    state_ok = state.is_some(),
                    status = format_args!("{status:#x}"),
                    "DLSS frame generation: cooldown re-arm failed; Streamline unavailable or refused slDLSSGSetOptions"
                ),
            }
        }
    }
    false
}

/// The swap chain's buffers are about to be made again: nothing of ours
/// waits to be shown, and no list of ours that names a buffer still runs.
pub(crate) fn before_resize() {
    // Host presenter -> PRESENTING (exclude pacer) -> SL_SIDE. Neither
    // sent value may move until the two-owner transaction is committed.
    {
        let mut fsr = held(&PRESENTING);
        let mut dlss = held(&SL_SIDE);
        // What waits on the presents' own queue is let go and the lists there
        // have run (bounded) before the buffers are made again; AMD's swap
        // chain stops generating.
        if let Some(p) = fsr.as_mut() {
            p.drop_waiting();
            p.pause_fsr_proxy();
            if let Some(side) = &p.show {
                side.wait();
            }
        }
        let owners = [fsr.as_ref(), dlss.as_ref()];
        let sent = owners.map(|p| p.map_or(0, |p| p.sent));
        let start = Instant::now();
        let deadline = start.checked_add(Duration::from_secs(2)).unwrap_or(start);
        let done = match preflight(sent, deadline, Instant::now,
            || owners.map(|p| p.map_or(0, Presenting::observe)), std::thread::sleep) {
            Ok(done) => done,
            Err(ResizeError::Removed(i)) => crate::host::fail_hr(DXGI_ERROR_DEVICE_REMOVED, format_args!(
                "{} resize: device removed, sent {}, observed {}", ["FSR", "DLSS"][i], sent[i], u64::MAX)),
            Err(ResizeError::TimedOut(values)) => crate::host::fail(format_args!(
                "frame generation resize timed out after 2 s: FSR/DLSS sent {sent:?}, observed {values:?}")),
        };
        // The host settled its own copy lists before entering this hook.
        crate::framewarp::discard_timing();
        if let Some(p) = fsr.as_mut() { p.resize_ready(done[0]); }
        if let Some(p) = dlss.as_mut() { p.resize_ready(done[1]); }
    }
    *held(&SL_WARPED) = None;
    *held(&SL_EARLIER) = None;
    // Every generator's, XeSS included: none has shown a frame at this size.
    forget_streamline();
    crate::framewarp::clear_field_refused();
    if crate::streamline::active() && SL_EACH.load(Relaxed) != 0 {
        crate::streamline::resizing();
    }
}

/// What AMD's swap chain showed (its present callback, `generated` or the
/// title's own), for the same 5 s "frame generation shown" line as ours.
/// (The time is when AMD's thread records the picture, ahead of its paced
/// Present by about the same amount each time.)
pub(crate) fn amd_shown(generated: bool) {
    // The host counts the original Present once. The AMD proxy inserts
    // generated pictures internally, without another host Present.
    if generated {
        crate::metrics::presented(1);
    }
    static METER: Mutex<Option<ShownMeter>> = Mutex::new(None);
    let mut meter = held(&METER);
    let meter = meter.get_or_insert_with(ShownMeter::new);
    meter.shown(if generated { Shown::Generated(0) } else { Shown::Kept }, 0, Instant::now());
}

// Frame generation pacing helpers adapted from a GPL-3.0 project (credited
// in NOTICE.md): pacing from the card's completion, the late pacer's
// skip of superseded pictures and the shown-pictures meter.

/// Whether the steps between shown pictures start when the card has made
/// the first generated one (`SUSPECT_FG_PACE_MADE=1`) or at the title's
/// present (default). Off by default: measured elsewhere with FSR FG 2x on
/// an RX 7900 XTX, waiting for it held the title at ~43 fps where without
/// it the title ran at its 60 fps cap with 120 even pictures a second.
fn pace_from_made() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("SUSPECT_FG_PACE_MADE").is_some_and(|v| v.trim() == "1"))
}

/// Whether the 5 s "frame generation shown" line is written
/// (`SUSPECT_FG_SHOWN_METER=0` turns it off).
fn shown_meter_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("SUSPECT_FG_SHOWN_METER").is_none_or(|v| v.trim() != "0"))
}

/// [`shown_meter_on`], for the frame pacing line (`crate::show_queue::swap_chain_made`).
pub(crate) fn shown_meter_said() -> bool {
    shown_meter_on()
}

/// Most the pacer waits for (and shifts what waits by) the first generated
/// picture: one step less a small margin, so the title's own picture stays
/// ahead of its next present at 2x, 3x and 4x.
fn anchor_wait_cap(interval: Duration, each: u32) -> Duration {
    let slot = interval / (each.max(1) + 1);
    let margin = Duration::from_millis(1).min(slot / 4);
    slot.saturating_sub(margin)
}

/// What frame generation showed ([`Presenting::show`]), for a line every
/// 5 s: how evenly the pictures reach the screen with frame generation on.
/// Kept in [`Presenting`], under its lock.
struct ShownMeter {
    since: Instant,
    last: Option<Instant>,
    /// Microseconds from the picture shown before, ending on a generated
    /// picture / on the title's own (kept apart: short steps into one kind
    /// and long into the other are the uneven pacing players see).
    into_generated: Vec<u32>,
    into_kept: Vec<u32>,
    skipped: u64,
    /// Microseconds from the title's present until the card had made the
    /// first generated picture ([`pacer`]'s anchor), and waits ended at the cap.
    made_after: Vec<u32>,
    capped: u32,
    /// Microseconds between the times the card had each picture ready, right
    /// before its present ([`Stamps`]), and how much each such step differs
    /// from the one before; and whether the presents are on their own queue.
    ready: Vec<u32>,
    changes: Vec<u32>,
    own_queue: bool,
}

impl ShownMeter {
    const EVERY: Duration = Duration::from_secs(5);

    fn new() -> Self {
        ShownMeter {
            since: Instant::now(),
            last: None,
            into_generated: Vec::new(),
            into_kept: Vec::new(),
            skipped: 0,
            made_after: Vec::new(),
            capped: 0,
            ready: Vec::new(),
            changes: Vec::new(),
            own_queue: false,
        }
    }

    /// [`pacer`]'s wait for the first generated picture, from the title's
    /// present at `since`, ended after `took` (made, or at the cap): the
    /// picture is counted as shown then, not at its Present call.
    fn anchored(&mut self, made: bool, since: Instant, took: Duration) {
        if made {
            self.made_after.push(took.as_micros().min(u128::from(u32::MAX)) as u32);
        } else {
            self.capped += 1;
        }
        self.shown(Shown::Generated(0), 0, since + took);
    }

    /// One picture shown at `now`, after `skipped` that were late and left out.
    fn shown(&mut self, shown: Shown, skipped: u64, now: Instant) {
        self.skipped += skipped;
        if let Some(before) = self.last.replace(now) {
            let us = now.saturating_duration_since(before).as_micros().min(u128::from(u32::MAX)) as u32;
            match shown {
                Shown::Generated(_) => self.into_generated.push(us),
                Shown::Kept => self.into_kept.push(us),
            }
        }
        if now.saturating_duration_since(self.since) >= Self::EVERY {
            if shown_meter_on()
                && let Some(line) = self.summary(now.saturating_duration_since(self.since))
            {
                tracing::info!("{line}");
            }
            self.since = now;
            self.into_generated.clear();
            self.into_kept.clear();
            self.skipped = 0;
            self.made_after.clear();
            self.capped = 0;
            self.ready.clear();
            self.changes.clear();
        }
    }

    /// The line for what was counted over `over`; none when nothing generated was shown.
    fn summary(&mut self, over: Duration) -> Option<String> {
        if self.into_generated.is_empty() {
            return None;
        }
        let (g, k) = (self.into_generated.len(), self.into_kept.len());
        let shown = (g + k) as f64 / over.as_secs_f64().max(1e-3);
        let gen_median = percentile(&mut self.into_generated, 0.5);
        let kept_median = percentile(&mut self.into_kept, 0.5);
        let mut all: Vec<u32> = self.into_generated.iter().chain(&self.into_kept).copied().collect();
        let (median, p95, p99, longest) =
            (percentile(&mut all, 0.5), percentile(&mut all, 0.95), percentile(&mut all, 0.99), percentile(&mut all, 1.0));
        let waits = self.made_after.len() as u32 + self.capped;
        let made = if waits == 0 {
            String::new()
        } else {
            format!(
                "; the first generated picture made {:.1} ms after the title's present (median), {} of {waits} waits for it \
                 ended at the cap",
                percentile(&mut self.made_after, 0.5),
                self.capped
            )
        };
        let ready = self.ready_said();
        Some(format!(
            "frame generation shown: {shown:.1} pictures/s ({g} generated, {k} the title's, {} late and left out); \
             between shown pictures median {median:.1} ms, 95th percentile {p95:.1}, 99th {p99:.1}, longest {longest:.1}; \
             median into a generated one {gen_median:.1} ms, into the title's {kept_median:.1} ms{made}{ready}",
            self.skipped
        ))
    }

    /// The part of the line the card's timestamps say ([`Stamps`]); none without them.
    fn ready_said(&mut self) -> String {
        if self.ready.is_empty() {
            return String::new();
        }
        let n = self.ready.len();
        let (median, p95, p99, longest) = (
            percentile(&mut self.ready, 0.5),
            percentile(&mut self.ready, 0.95),
            percentile(&mut self.ready, 0.99),
            percentile(&mut self.ready, 1.0),
        );
        let mean_change = if self.changes.is_empty() {
            0.0
        } else {
            self.changes.iter().map(|&us| f64::from(us)).sum::<f64>() / self.changes.len() as f64 / 1e3
        };
        let p95_change = percentile(&mut self.changes, 0.95);
        format!(
            "; ready on the card ({n} timestamps before the presents, on {}): between pictures median {median:.1} ms, \
             95th percentile {p95:.1}, 99th {p99:.1}, longest {longest:.1}; change from one step to the next mean \
             {mean_change:.2} ms, 95th percentile {p95_change:.1}",
            if self.own_queue { "the presents' own queue" } else { "the graphics queue" }
        )
    }
}

/// The `share` (0..=1) percentile of `v` in ms (`select_nth_unstable`, no
/// sort; reorders `v`). 0 for none.
fn percentile(v: &mut [u32], share: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let at = ((v.len() - 1) as f64 * share.clamp(0.0, 1.0)).round() as usize;
    f64::from(*v.select_nth_unstable(at).1) / 1e3
}

#[cfg(test)]
mod pacing_tests {
    use super::*;

    #[test]
    fn should_pick_the_named_generator_where_it_can_and_fall_back_where_not() {
        use Generator::{Dlss, Fsr};
        // Auto: DLSS where the card has it (GeForce 40/50), else FSR.
        assert_eq!(pick(0, true, true, false), Dlss);
        assert_eq!(pick(0, false, true, false), Fsr);
        assert_eq!(pick(1, true, true, false), Dlss);
        assert_eq!(pick(1, false, true, false), Fsr);
        assert_eq!(pick(2, true, true, false), Fsr);
        assert_eq!(pick(2, true, false, false), Dlss);
        // XeSS named but not presenting yet.
        assert_eq!(pick(3, false, true, false), Fsr);
        assert_eq!(pick(3, true, true, false), Dlss);
        // XeSS's swap chain failed: FSR, never Streamline without its proxy.
        assert_eq!(pick(3, true, true, true), Fsr);
        assert_eq!(pick(0, true, false, true), Fsr);
        // Neither: the named one says why.
        assert_eq!(pick(1, false, false, false), Dlss);
        assert_eq!(pick(2, false, false, false), Fsr);
    }

    #[test]
    fn frames_turned_on_after_a_start_without_streamline_wait_only_where_dlss_would_make_them() {
        // Default or DLSS named: DLSS would generate, so a restart.
        assert!(waits_for_streamline(true, true, 0, true, false));
        assert!(waits_for_streamline(true, true, 1, true, false));
        assert!(waits_for_streamline(true, true, 1, false, false));
        // FSR named and there: at once, as before; named and missing, DLSS stood in.
        assert!(!waits_for_streamline(true, true, 2, true, false));
        assert!(waits_for_streamline(true, true, 2, false, false));
        // XeSS has its own rule; after XeSS's swap chain failed it is FSR.
        assert!(!waits_for_streamline(true, true, 3, true, false));
        assert!(!waits_for_streamline(true, true, 0, true, true));
        // Streamline loaded at the start, or no frames asked for: nothing waits.
        assert!(!waits_for_streamline(false, true, 0, true, false));
        assert!(!waits_for_streamline(true, false, 1, true, false));
    }

    #[test]
    fn should_keep_the_kept_picture_before_the_next_present_when_capped() {
        for interval in [16_667u64, 33_333, 66_667, 160_000].map(Duration::from_micros) {
            for each in 1..=3 {
                let cap = anchor_wait_cap(interval, each);
                assert!(interval / (each + 1) * each + cap < interval);
                assert!(cap > Duration::ZERO);
            }
        }
        assert_eq!(anchor_wait_cap(Duration::from_millis(66), 1), Duration::from_millis(32));
        assert_eq!(anchor_wait_cap(Duration::from_millis(64), 3), Duration::from_millis(15));
    }

    #[test]
    fn should_tell_uneven_pacing_from_even_when_metering() {
        let t = Instant::now();
        let ms = |n: u64| Duration::from_millis(n);
        let mut even = ShownMeter::new();
        even.since = t;
        let mut at = t;
        for i in 0..40 {
            at += Duration::from_micros(12_500);
            even.shown(if i % 2 == 0 { Shown::Generated(0) } else { Shown::Kept }, 0, at);
        }
        let line = even.summary(ms(500)).unwrap();
        assert!(line.contains("median into a generated one 12.5 ms, into the title's 12.5 ms"), "{line}");
        let mut uneven = ShownMeter::new();
        uneven.since = t;
        let mut at = t;
        for _ in 0..20 {
            at += ms(23);
            uneven.shown(Shown::Kept, 0, at);
            at += ms(2);
            uneven.shown(Shown::Generated(0), 0, at);
        }
        let line = uneven.summary(ms(500)).unwrap();
        assert!(line.contains("median into a generated one 2.0 ms, into the title's 23.0 ms"), "{line}");
        let mut made = ShownMeter::new();
        made.since = t;
        let mut present = t;
        for _ in 0..20 {
            made.anchored(true, present, ms(14));
            made.shown(Shown::Kept, 0, present + ms(29));
            present += ms(30);
        }
        let line = made.summary(ms(600)).unwrap();
        assert!(line.contains("median into a generated one 15.0 ms, into the title's 15.0 ms"), "{line}");
        let mut off = ShownMeter::new();
        off.shown(Shown::Kept, 0, t + ms(16));
        off.shown(Shown::Kept, 0, t + ms(33));
        assert!(off.summary(ms(33)).is_none());
        let mut v = vec![5000, 1000, 3000, 2000, 4000];
        assert_eq!(percentile(&mut v, 0.5), 3.0);
        assert_eq!(percentile(&mut v, 1.0), 5.0);
    }

    #[test]
    fn a_set_is_written_again_only_when_nothing_reads_it_or_waits_to_show_it() {
        let free = SetState { fits: true, read: true, waits: false };
        for (state, want) in [
            (free, Set::Again(0)),
            (SetState { fits: false, ..free }, Set::New),
            (SetState { read: false, ..free }, Set::New),
            (SetState { waits: true, ..free }, Set::New),
        ] {
            assert_eq!(set_for_frame(&[state], 3), want, "{state:?}");
        }
        let busy = SetState { read: false, ..free };
        assert_eq!(set_for_frame(&[busy, busy, free], 3), Set::Again(2));
        assert_eq!(set_for_frame(&[busy, busy, busy], 3), Set::None);
        assert_eq!(set_for_frame(&[], 3), Set::New);
    }

    #[test]
    fn the_sets_are_bounded_by_what_they_take() {
        assert_eq!(most_sets(30 << 20), PICTURE_SETS);
        assert_eq!(most_sets(90 << 20), 4);
        // 4K in half floats, FSR 2x and one plane over it: three, as few as may be.
        assert_eq!(most_sets(3840 * 2160 * 8 * 3), 3);
        assert_eq!(most_sets(0), PICTURE_SETS);
    }

    #[test]
    fn the_card_has_made_the_batches_up_to_its_fence() {
        assert_eq!(made_batches([3, 5, 8].into_iter(), 2), 0);
        assert_eq!(made_batches([3, 5, 8].into_iter(), 5), 2);
        assert_eq!(made_batches([3, 5, 8].into_iter(), 9), 3);
        assert_eq!(unshown(&VecDeque::from([Shown::Generated(0), Shown::Generated(1), Shown::Kept])), (2, 1));
        assert_eq!(unshown(&VecDeque::from([Shown::Kept])), (0, 1));
        assert_eq!(unshown(&VecDeque::new()), (0, 0));
    }

    #[test]
    fn steps_between_timestamps_and_their_changes() {
        let (mut last, mut step) = (None, None);
        let hz = 10_000_000;
        assert_eq!(stamp_step(&mut last, &mut step, 1_000_000, hz), None, "the first one");
        assert_eq!(stamp_step(&mut last, &mut step, 1_083_330, hz), Some((8_333, None)));
        assert_eq!(stamp_step(&mut last, &mut step, 1_133_330, hz), Some((5_000, Some(3_333))));
        assert_eq!(stamp_step(&mut last, &mut step, 1_250_000, hz), Some((11_667, Some(6_667))));
        // A stop of over a second, or a clock that went back: anew.
        assert_eq!(stamp_step(&mut last, &mut step, 30_000_000, hz), None);
        assert_eq!(stamp_step(&mut last, &mut step, 30_083_330, hz), Some((8_333, None)));
        assert_eq!(stamp_step(&mut last, &mut step, 10, hz), None);
        let mut meter = ShownMeter::new();
        meter.shown(Shown::Kept, 0, meter.since);
        meter.shown(Shown::Generated(0), 0, meter.since + Duration::from_millis(8));
        meter.ready = vec![8_000, 8_500, 7_500];
        meter.changes = vec![500, 1_000];
        meter.own_queue = true;
        let line = meter.summary(Duration::from_secs(5)).unwrap();
        assert!(
            line.contains(
                "; ready on the card (3 timestamps before the presents, on the presents' own queue): between \
                 pictures median 8.0 ms"
            ) && line.contains("change from one step to the next mean 0.75 ms"),
            "{line}"
        );
    }
}

/// The thread that shows the pictures that wait, each at its time.
fn pacer(host: &'static Host) {
    crate::host::frame_thread();
    let mut presenting = held(&PRESENTING);
    loop {
        // On the presents' own queue (`SUSPECT_FG_SHOW_QUEUE=1`): each picture
        // once the card has made it, a step behind the last one shown.
        if let Some(p) = presenting.as_mut()
            && p.show.is_some()
        {
            p.land_stamps();
            presenting = match p.show_next(host) {
                Next::Again => presenting,
                Next::Idle => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
                Next::Wait(time) => WAITING.wait_timeout(presenting, time).unwrap_or_else(|e| e.into_inner()).0,
            };
            continue;
        }
        // `SUSPECT_FG_PACE_MADE=1`: the title's own picture is due when the card
        // has made the first generated one, at most [`anchor_wait_cap`] late.
        if let Some(p) = presenting.as_mut()
            && let Some((value, start)) = p.pace_anchor
        {
            // SAFETY: our live fence, while PRESENTING is held.
            let made = unsafe { p.fence.GetCompletedValue() } >= value;
            let took = start.elapsed();
            let most = anchor_wait_cap(p.cadence.interval.unwrap_or(Duration::from_micros(33_333)), generated_each().max(1));
            if made || took >= most {
                p.pace_anchor = None;
                p.meter.anchored(made, start, took);
                let shift = took.min(most);
                if let Some(at) = p.waiting.as_mut() {
                    *at += shift;
                }
            } else {
                presenting =
                    WAITING.wait_timeout(presenting, Duration::from_micros(500)).unwrap_or_else(|e| e.into_inner()).0;
                continue;
            }
        }
        let due = presenting.as_ref().and_then(|p| p.waiting);
        presenting = match due {
            None => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                let now = Instant::now();
                if at > now {
                    let guard = WAITING.wait_timeout(presenting, at - now).unwrap_or_else(|e| e.into_inner()).0;
                    tracing::trace!(due = ?at, wake_and_reacquire = ?Instant::now(), "FSR pacer");
                    guard
                } else {
                    if let Some(p) = presenting.as_mut()
                        && p.waiting.is_some()
                    {
                        let _zone = bogdy_tracy::zone!("frame generation: show a waiting picture");
                        p.reap();
                        p.waiting = None;
                        tracing::trace!(due = ?at, late_us = (now - at).as_micros() as u64, "FSR worker kept picture");
                        p.kept(host, true);
                    }
                    presenting
                }
            }
        };
    }
}

/// The report's line (diagnostics builds): what was counted since the last;
/// inactive owners remain visible until their outstanding work drains.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let seconds = held(&LAST).replace(Instant::now()).map_or(0.0, |last| last.elapsed().as_secs_f64());
    // Telemetry observes only. Never poll fences or wait behind a presenter.
    let outstanding = |side: &Mutex<Option<Presenting>>| {
        side.try_lock().ok().map(|p| p.as_ref().map_or(0, |p| p.retiring.len()))
    };
    let fsr_holds = outstanding(&PRESENTING);
    let dlss_holds = outstanding(&SL_SIDE);
    if generated_each() == 0 && TITLE_FRAMES.load(Relaxed) == 0
        && fsr_holds == Some(0) && dlss_holds == Some(0)
        && [&ATTEMPTS, &CANCELED, &UNDELIVERED].iter().all(|n| n.load(Relaxed) == 0)
    {
        return;
    }
    let take = |v: &AtomicU64| v.swap(0, Relaxed) as f64;
    let per_second = |v: f64| if seconds > 0.0 { v / seconds } else { 0.0 };
    let [dlss, fsr] = [Generator::Dlss, Generator::Fsr].map(|g| g.index());
    let (presented, title) = (take(&PRESENTED), take(&TITLE_FRAMES));
    tracing::debug!(?fsr_holds, ?dlss_holds, attempts = take(&ATTEMPTS), successes = presented,
        generated_successes = take(&GENERATED_PRESENTED), statuses = take(&STATUS),
        errors = take(&ERRORS), resize_canceled = take(&CANCELED), undelivered = take(&UNDELIVERED),
        "FSR presentation outcomes");
    tracing::debug!(
        "  frame generation {}: per second {:.1} frames generated by DLSS and {:.1} by FSR, {:.1} presented by \
         it, {:.1} of the title's frames; per frame of the title {:.2} input copies, {:.2} presented as they are \
         for no submitted dispatch, {:.2} for no camera, {:.2} read back at once, {:.2} failed with DLSS and \
         {:.2} with FSR (generation, feature or list), {:.2} resets, {:.2} of its own pictures shown late (the \
         next frame was there), {:.2} generated pictures let go; {} inputs of lists never submitted; since the \
         start {} FSR contexts made, {} input copy pairs",
        match (running(), generated_each()) {
            (Some(generator), n) if n != 0 => format!("{} {}x", generator.name(), n + 1),
            _ => "off".to_owned(),
        },
        per_second(take(&GENERATED[dlss])),
        per_second(take(&GENERATED[fsr])),
        per_second(presented),
        per_second(title),
        take(&COPIED) / frames,
        take(&NO_INPUTS) / frames,
        take(&NO_CAMERA) / frames,
        take(&STEPPED_ASIDE) / frames,
        take(&FAILED[dlss]) / frames,
        take(&FAILED[fsr]) / frames,
        take(&RESETS) / frames,
        take(&LATE) / frames,
        take(&DROPPED) / frames,
        UNSUBMITTED.swap(0, Relaxed),
        FEATURES.load(Relaxed),
        COPIES_MADE.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::{Arc, AtomicBool, COPY_SLOTS, CopySlot, continuous_interval, copy_slot, dlss_status, recent_presents};

    #[test]
    fn resize_requires_both_owners_before_any_commit() {
        use super::{Finished, ResizeError, preflight, retire_completed};
        use std::time::{Instant, Duration};
        let now = Instant::now();
        for (sent, seen, error) in [
            ([7, 7], [7, 6], ResizeError::TimedOut([7, 6])),
            ([7, 7], [6, 7], ResizeError::TimedOut([6, 7])),
            ([7, 7], [u64::MAX, 6], ResizeError::Removed(0)),
            ([7, 7], [7, u64::MAX], ResizeError::Removed(1)),
            ([0, 0], [u64::MAX, 0], ResizeError::Removed(0)),
            ([0, 7], [0, 6], ResizeError::TimedOut([0, 6])),
            ([7, 0], [6, 0], ResizeError::TimedOut([6, 0])),
        ] {
            let mut holds = vec![(7, Arc::new(7))];
            let weak = Arc::downgrade(&holds[0].1);
            let mut commit = |done: [Finished; 2]| retire_completed(&mut holds, done[0]);
            let first = preflight(sent, now, || now, || seen, |_| panic!()).map(&mut commit);
            assert_eq!(first, Err(error));
            assert!(weak.upgrade().is_some());
            preflight(sent, now, || now, || [7, 8], |_| panic!()).map(commit).unwrap();
            assert!(weak.upgrade().is_none());
        }
        for sent in [[0, 0], [0, 7], [7, 0], [7, 7]] {
            assert_eq!(preflight(sent, now, || now, || sent, |_| panic!()), Ok(sent.map(Finished)));
        }
        let t = std::cell::Cell::new(now);
        let deadline = now + Duration::from_micros(250);
        let mut sleeps = Vec::new();
        let done = preflight([7, 7], deadline, || t.get(),
            || [7, if t.get() == deadline { 7 } else { 6 }],
            |d| { sleeps.push(d.as_micros()); t.set(t.get() + d); });
        assert_eq!(sleeps, [200, 50]);
        assert_eq!(done, Ok([Finished(7); 2]));
    }

    #[test]
    fn stopped_lists_drain_once_before_nonblocking_pool_trim() {
        use super::{completion, next_signal, retire_completed, trim_copies, Relaxed};
        use std::sync::Mutex;
        let retry = AtomicBool::new(true);
        let pair = Arc::new(7);
        let pool = Mutex::new(vec![pair.clone()]);
        let mut retiring = vec![(7, pair.clone())];
        let weak = Arc::downgrade(&pair);
        for value in [6, 6, u64::MAX, 7, 7, 8] {
            if let Some(done) = completion(value) {
                retire_completed(&mut retiring, done);
                assert_eq!(done.0 >= 7, retiring.is_empty());
            } else {
                assert_eq!(retiring.len(), 1);
            }
            trim_copies(&pool, &retry, || true);
            assert!(retry.load(Relaxed));
        }
        drop(pair);
        let guard = pool.lock().unwrap();
        trim_copies(&pool, &retry, || panic!());
        assert!(retry.load(Relaxed));
        drop(guard);
        trim_copies(&pool, &retry, || false);
        assert!(weak.upgrade().is_some());
        trim_copies(&pool, &retry, || true);
        assert!(weak.upgrade().is_none());
        assert!(!retry.load(Relaxed));
        assert_eq!(next_signal(6), Some(7));
        assert_eq!(next_signal(u64::MAX - 1), None);
        assert_eq!(next_signal(u64::MAX), None);
    }

    #[test]
    fn transitions_and_shared_only_capture_preserve_live_readers() {
        use super::{Generator, keep_inputs, selected};
        for generator in Generator::BOTH {
            assert_eq!(selected((generator, 0)), None);
            assert_eq!(selected((generator, 1)), Some(generator));
            for requested in [0, 1] {
                assert!(keep_inputs(true, 0, true, requested));
                assert!(!keep_inputs(true, 0, false, requested));
                assert!(keep_inputs(false, 1, false, requested));
                assert_eq!(keep_inputs(false, 0, false, requested), requested > 0);
            }
        }
    }

    #[test]
    fn stale_success_or_miss_cannot_overwrite_a_new_pose() {
        use super::{AtomicU64, Publication, Release, current_inputs, publish_current};
        use std::sync::Mutex;
        let epoch = AtomicU64::new(7);
        let pending = Mutex::new((None, None));
        let pool = Mutex::new(Vec::<u8>::new());
        let publish = |captured, key, pose| publish_current(&pending, &epoch, captured, || true, |state| {
            if key != 0 { state.0 = pose; }
            state.1 = pose;
            pose.is_none()
        });
        assert_eq!(publish(7, 1, Some(1)), Publication::Accepted { cut: false });
        {
            let mut queue = pending.lock().unwrap();
            epoch.fetch_add(1, Release);
            *queue = (None, None);
        }
        assert_eq!(publish(8, 2, Some(2)), Publication::Accepted { cut: false });
        assert!(current_inputs(&pool, &epoch, 7).is_none());
        for (key, pose) in [(1, Some(1)), (1, None), (0, None)] {
            assert_eq!(publish(7, key, pose), Publication::Stale);
            assert_eq!(*pending.lock().unwrap(), (Some(2), Some(2)));
        }
        assert_eq!(publish(8, 0, None), Publication::Accepted { cut: true });
        assert_eq!(*pending.lock().unwrap(), (Some(2), None));
    }

    #[test]
    fn pacer_startup_is_cached_including_failure() {
        for result in [Ok(()), Err("no gameplay host"), Err("OS spawn error")] {
            let slot = std::sync::OnceLock::new();
            assert_eq!(super::start_worker(&slot, || result.map_err(str::to_owned)), result);
            assert_eq!(super::start_worker(&slot, || panic!()), result);
        }
    }

    #[test]
    fn pair_deadline_is_relative_to_actual_entry_even_when_present_blocks() {
        use super::{Cadence, Duration, Instant, Show};
        let us = Duration::from_micros;
        let t = Instant::now();
        for period in [33334, 25000, 16668] {
            for prep in [0, 6000, 9000] {
                let mut cadence = Cadence::default();
                assert_eq!(cadence.arrive(t, true), None);
                assert!(!cadence.permit(t, false));
                let entry = t + us(period + prep);
                assert_eq!(cadence.arrive(t + us(period), true), Some(us(period)));
                assert!(cadence.permit(entry, false));
                for block in [0, period / 2, period / 2 + 2000] {
                    let show = Show::Called { entered: entry, returned: entry + us(block), hr: 0 };
                    let due = show.due(us(period)).unwrap();
                    assert_eq!(due - entry, us(period / 2));
                    if period == 16668 && prep == 9000 { assert_eq!(due - (t + us(period)), us(17334)); }
                    assert_eq!(due.saturating_duration_since(entry + us(block)), us((period / 2).saturating_sub(block)));
                    cadence.kept = Some(due);
                    cadence.paired = true;
                    assert!(!cadence.permit(due, false));
                    assert!(!cadence.permit(due + us(period / 2), true));
                    assert!(cadence.permit(entry + us(period), false));
                    assert!(!cadence.permit(due + us(period), false));
                }
            }
        }
    }

    #[test]
    fn pause_focus_and_recovery_reseed_the_estimate() {
        use super::{Cadence, Duration, Instant};
        let mut c = Cadence::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(c.arrive(t, true), None);
        assert_eq!(c.arrive(t + ms(20), true), Some(ms(20)));
        assert_eq!(c.arrive(t + ms(50), true), Some(ms(30)));
        assert_eq!(c.interval, Some(ms(25)));
        assert_eq!(c.arrive(t + ms(151), true), None);
        assert_eq!(c.interval, None);
        assert_eq!(c.arrive(t + ms(152), true), Some(ms(1)));
        assert_eq!(c.interval, Some(ms(4)));
        assert_eq!(c.arrive(t + ms(153), false), None);
        assert_eq!(c.arrive(t + ms(200), true), None);
        assert_eq!(c.arrive(t + ms(216), true), Some(ms(16)));
        assert_eq!(c.interval, Some(ms(16)));
    }

    #[test]
    fn kept_retries_only_before_a_call_and_never_creates_a_failed_pair() {
        use super::{Duration, Instant, Show, deliver_kept};
        let t = Instant::now();
        for hr in [-1, 0, 1] {
            let mut calls = 0;
            let show = deliver_kept(true, || {
                calls += 1;
                Show::Called { entered: t, returned: t, hr }
            });
            assert_eq!(calls, 1);
            assert_eq!(show.due(Duration::from_millis(20)).is_some(), hr == 0);
        }
        for paired in [true, false] {
            let mut calls = 0;
            let show = deliver_kept(paired, || { calls += 1; Show::NotSubmitted });
            assert_eq!(calls, if paired { 2 } else { 1 });
            assert!(show.due(Duration::from_millis(20)).is_none());
        }
    }

    #[test]
    fn guide_copy_brackets_queue_specific_srvs_on_the_recording_list() {
        use crate::barriers::{ACCESS_SHADER_RESOURCE, holds, resolve_subresource_layout};
        let shape = [2, 2, 2];
        let entries = [([1, 0, 0, 0, 0, 0], 21), ([7, 0, 0, 0, 0, 0], 27)];
        let mut changes = Vec::new();
        super::guide_transitions(
            shape,
            |i| resolve_subresource_layout(shape, if i < 4 { 19 } else { 25 }, entries, i),
            |sub, layout| changes.push((sub[0], layout)),
        ).unwrap();
        assert_eq!(changes, [(1, 21), (7, 27)]);
        assert!(changes.iter().all(|&(_, layout)| holds(layout, ACCESS_SHADER_RESOURCE)));
    }

    #[test]
    fn frame_history_ignores_the_old_camera_on_reset_then_resumes_motion() {
        use super::View;
        let translation = |x| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        let camera = |x: f64| View {
            to_world: translation(x),
            from_world: translation(-x),
            to_clip: translation(0.0),
            from_clip: translation(0.0),
            near: 0.1,
            far: 100.0,
            fov: 1.0,
            aspect: 1.0,
        };
        let mut constants = crate::streamline::Constants::default();
        let mut earlier = None;
        for (x, requested, expected_reset, motion) in [
            (2.0, false, true, 0.0),
            (5.0, false, false, 3.0),
            (90.0, true, true, 0.0),
            (91.0, false, false, 1.0),
        ] {
            let current = camera(x);
            assert_eq!(current.set_history(&mut constants, earlier.as_ref(), requested), expected_reset);
            assert_eq!(constants.reset, u8::from(expected_reset));
            assert_eq!(constants.clip_to_prev_clip, super::single(&translation(motion)));
            assert_eq!(constants.prev_clip_to_clip, super::single(&translation(-motion)));
            earlier = Some(current);
        }
    }

    #[test]
    fn nr_preserves_warp_only_inputs_and_explicit_misses() {
        for value in [Some(7), None] {
            let mut slot = Some(value);
            assert_eq!(super::read_nr(&mut slot, true, |i| Some(*i)), value);
            assert_eq!(slot, Some(value));
            assert_eq!(super::read_nr(&mut slot, false, |i| Some(*i)), value);
            assert_eq!(slot, None);
            assert_eq!(super::read_nr(&mut slot, false, |i| Some(*i)), None);
        }
    }

    #[test]
    fn distortion_field_and_warped_picture_are_paired() {
        use crate::framewarp::WarpPath::{FrameGeneration, RotationField};
        for recorded in [false, true] {
            assert!(!super::use_warped_picture(None, true, recorded));
            assert!(!super::use_warped_picture(Some(RotationField), false, recorded));
            assert!(!super::use_warped_picture(Some(FrameGeneration), false, recorded));
            assert!(super::use_warped_picture(Some(FrameGeneration), true, recorded));
            assert_eq!(super::use_warped_picture(Some(RotationField), true, recorded), recorded);
        }
    }

    #[test]
    fn dlss_support_status_fits_f10_and_preserves_other_failures() {
        // settings/menu.rs reserves one column at each edge of its 76-column panel.
        for code in [2, 3, 4, 6, 7, 42, i32::MIN, i32::MAX] {
            let why = format!("DLSS: {}", crate::streamline::support_error(code));
            let text = super::unavailable_status(&why);
            assert!(text.starts_with(&format!("DLSS error {code} - ")));
            assert!(text.chars().count() <= 74, "{text}");
            assert!(super::unavailable_status(&format!("{why}; FSR: missing")).ends_with("; FSR: missing."));
        }
        for why in ["FSR: missing", "DLSS: no camera", "DLSS: no camera; FSR: missing"] {
            assert_eq!(super::unavailable_status(why), format!("Not available: {why}."));
        }
    }

    #[test]
    fn abandoned_recording_cannot_clear_or_replay_inputs_after_pointer_reuse() {
        use super::{This, discard_pending, record_pending, submit_pending};
        let ids = [0u32; 2];
        let [a, b]: [This; 2] = ids.each_ref().map(|id| std::ptr::from_ref(id).cast());
        for stale in [None, Some("discarded")] {
            let mut pending = Vec::new();
            record_pending(&mut pending, a as usize, stale);
            record_pending(&mut pending, b as usize, Some("valid"));
            discard_pending(&mut pending, a as usize);
            let mut seen = Vec::new();
            submit_pending(&mut pending, &[b, a], |input| seen.push(input));
            assert_eq!(seen, [Some("valid")]);
        }
    }

    #[test]
    fn frame_history_recovers_after_a_missed_copy_with_one_reset() {
        use super::{This, carry_reset, discard_pending, record_pending, submit_pending};

        let ids = [0u32; 2];
        let [a, b]: [This; 2] = ids.each_ref().map(|id| std::ptr::from_ref(id).cast());
        // The bool represents the input's reset flag, without GPU resources.
        let mut pending = Vec::new();
        let record = |p: &mut Vec<(usize, Option<bool>)>, list: This, mut next: Option<bool>| {
            let key = list as usize;
            let prior = p.iter_mut().find(|(k, _)| *k == key).map(|(_, input)| input);
            carry_reset(prior, &mut next, |flag| flag);
            record_pending(p, key, next);
        };
        let present = |p: &mut Vec<(usize, Option<bool>)>, lists: &[This]| {
            let mut submitted: Option<Option<bool>> = None;
            for list in lists {
                submit_pending(p, std::slice::from_ref(list), |mut input| {
                    carry_reset(submitted.as_mut(), &mut input, |flag| flag);
                    submitted = Some(input);
                });
            }
            submitted.flatten()
        };
        for previous in [None, Some(true), Some(false)] {
            for same in [true, false] {
                record(&mut pending, a, previous);
                record(&mut pending, if same { a } else { b }, Some(false));
                assert_eq!(present(&mut pending, &[a, b]), Some(previous.unwrap_or(true)));
                record(&mut pending, b, Some(false));
                assert_eq!(present(&mut pending, &[b]), Some(false));
            }
        }
        record(&mut pending, a, None);
        discard_pending(&mut pending, a as usize);
        record(&mut pending, a, Some(false));
        assert_eq!(present(&mut pending, &[a]), Some(false));
        record(&mut pending, a, Some(true));
        record(&mut pending, b, None);
        assert_eq!(present(&mut pending, &[a, b]), None);
        let others = [0u32; COPY_SLOTS];
        record(&mut pending, a, None);
        for id in &others {
            record(&mut pending, std::ptr::from_ref(id).cast(), Some(false));
        }
        record(&mut pending, b, Some(false));
        assert_eq!(present(&mut pending, &[a, b]), Some(true));
        assert_eq!(pending.len(), COPY_SLOTS);
        record(&mut pending, a, None);
        record(&mut pending, b, Some(false));
        assert_eq!(present(&mut pending, &[b, a]), None);
    }

    #[test]
    fn missed_upscale_invalidates_only_the_matching_submission() {
        use super::{This, record_pending, submit_pending};

        // Only addresses are compared. No command list or GPU resources are needed.
        let ids = [0u32; 3];
        let [a, b, unrelated]: [This; 3] = ids.each_ref().map(|id| std::ptr::from_ref(id).cast());
        let mut pending = Vec::new();
        let mut submitted = Some("previous");
        record_pending(&mut pending, a as usize, Some("stale"));
        record_pending(&mut pending, b as usize, Some("other"));
        record_pending(&mut pending, a as usize, None);
        submit_pending(&mut pending, &[unrelated], |input| submitted = input);
        assert_eq!(submitted, Some("previous"));
        submit_pending(&mut pending, &[b], |input| submitted = input);
        assert_eq!(submitted, Some("other"));
        submit_pending(&mut pending, &[a], |input| submitted = input);
        assert_eq!(submitted, None);
        assert!(pending.is_empty());

        // A later success on the same list supersedes a miss. Submission order wins.
        record_pending(&mut pending, a as usize, None);
        record_pending(&mut pending, a as usize, Some("recovered"));
        record_pending(&mut pending, b as usize, None);
        let mut events = Vec::new();
        submit_pending(&mut pending, &[b, a, b], |input| events.push(input));
        assert_eq!(events, [None, Some("recovered")]);
        assert!(pending.is_empty());
    }

    /// The menu offers each generation of card what it does of its own, and
    /// what Streamline or the MFG Unlocker add.
    #[test]
    fn should_offer_each_card_its_own_multipliers() {
        use super::{MOST_GENERATED, MOST_GENERATED_NVIDIA, card_most_of};
        use crate::vendor::NvArch;
        let most = |arch, ready, said, unlocker, cap| card_most_of(Some(arch), ready, said, unlocker, cap);
        assert_eq!(most(NvArch::Ampere, false, 0, false, None), 0, "no DLSS frame generation of an RTX 30's own");
        assert_eq!(most(NvArch::Ampere, true, 0, false, None), 1, "a package that adds it");
        assert_eq!(most(NvArch::Ampere, true, 0, true, None), MOST_GENERATED, "the MFG Unlocker");
        assert_eq!(most(NvArch::Ada, true, 0, false, None), 1);
        assert_eq!(most(NvArch::Ada, true, 3, false, None), 3, "what Streamline says");
        assert_eq!(most(NvArch::Blackwell, false, 0, false, None), MOST_GENERATED_NVIDIA);
        assert_eq!(most(NvArch::Blackwell, true, 0, false, Some(3)), 3, "a count Streamline stepped down to");
        assert_eq!(card_most_of(None, false, 0, false, None), 0);
    }

    #[test]
    fn dlss_status_separates_configured_and_reported_frames() {
        assert_eq!(dlss_status(3, 1, None), "DLSS: taken at the title's next present. 4x requested, cap 2x.");
        let mut seen = 0;
        assert!(dlss_status(1, 3, Some(seen)).contains("waiting for samples"));
        // A reported 1 stays 1 even during F9's five-present grace period.
        for _ in 0..5 {
            seen = recent_presents(seen, true, Some((0, 1, 1)));
        }
        assert_eq!(dlss_status(1, 3, Some(seen)), "DLSS 2x configured, recent average 1.0x.");
        assert_eq!(
            dlss_status(3, 1, Some(seen)),
            "DLSS 2x configured, recent average 1.0x. 4x requested, cap 2x."
        );
        for _ in 0..4 {
            seen = recent_presents(seen, true, Some((0, 2, 1)));
        }
        assert!(dlss_status(1, 3, Some(seen)).ends_with("1.5x."));
        for _ in 0..4 {
            seen = recent_presents(seen, true, Some((0, 2, 1)));
        }
        assert!(dlss_status(1, 3, Some(seen)).ends_with("2.0x."));
    }

    #[test]
    fn reset_present_is_discarded_when_its_count_arrives() {
        let skip = AtomicBool::new(false);
        let mut history = 0;
        for (reset, count, expected) in [(false, 3, 3), (true, 3, 0), (false, 1, 0), (false, 3, 3)] {
            history = recent_presents(history, continuous_interval(&skip, reset), Some((0, count, 3)));
            assert_eq!(history, expected);
        }
    }

    #[test]
    fn dlss_status_discards_stale_and_unavailable_counts() {
        let prior = recent_presents(0, true, Some((0, 4, 3)));
        assert!(dlss_status(3, 3, Some(prior)).ends_with("4.0x."));
        assert_eq!(recent_presents(prior, false, Some((0, 4, 3))), 0);
        for invalid in [None, Some((1, 2, 1)), Some((0, 0, 1)), Some((0, u32::MAX, 1))] {
            assert_eq!(recent_presents(prior, true, invalid), 0);
        }
    }

    /// The only test here that writes the shared observation.
    #[test]
    fn f10_sees_generation_only_while_streamline_shows_generated_frames() {
        use super::{Backend, GENERATED_EACH, OBSERVED, Relaxed, before_resize, forget_streamline, note_streamline};
        let running = || super::live().running;
        let generate = || note_streamline(3, true, Some((0, 4, 3)));
        // 4x is asked for throughout, as it is during a pause.
        GENERATED_EACH.store(3, Relaxed);
        assert_eq!(running(), None, "asked for is not generating");
        generate();
        assert_eq!(running(), Some((Backend::Dlss, 4)));
        // A late count never passes the rate asked for.
        note_streamline(1, true, Some((0, 4, 3)));
        assert_eq!(running(), Some((Backend::Dlss, 2)));

        // A failed or single present, an error, no reading, and a reading
        // across a pause or a camera cut.
        for (continuous, state) in [
            (true, Some((0, 1, 3))), (true, Some((0, 0, 3))), (true, Some((2, 4, 3))), (true, None), (false, Some((0, 4, 3))),
        ] {
            generate();
            note_streamline(3, continuous, state);
            assert_eq!(running(), None, "{continuous} {state:?}");
        }
        generate();
        forget_streamline();
        assert_eq!(running(), None, "paused for a frame without inputs");
        for backend in Backend::ALL {
            OBSERVED.shown(backend, 2);
            before_resize();
            assert_eq!(running(), None, "{backend:?} across a resize");
        }
        GENERATED_EACH.store(0, Relaxed);
    }

    #[test]
    fn input_copy_pool_uses_only_idle_slots() {
        let pool: Vec<_> = (0..COPY_SLOTS).map(Arc::new).collect();
        let mut in_flight = pool.clone();
        assert_eq!(copy_slot(&pool[..COPY_SLOTS - 1], |_| true), Some(CopySlot::New));
        assert_eq!(copy_slot(&pool, |_| true), None);

        let last = COPY_SLOTS - 1;
        in_flight.pop();
        assert_eq!(copy_slot(&pool, |&key| key == last), Some(CopySlot::Reuse(last)));
        assert_eq!(copy_slot(&pool, |&key| key == 0), Some(CopySlot::Replace(last)));
    }

    #[test]
    fn reflex_present_frame_marks_title_presents_and_skips_pacer() {
        // Title-thread Generated(0) and real_only Kept both pass mark_reflex=true;
        // background pacer and catch-up pass mark_reflex=false.
        assert_eq!(super::reflex_present_frame(true, 42), 42);
        assert_eq!(super::reflex_present_frame(false, 42), 0);
        assert_eq!(super::reflex_present_frame(true, 0), 0);
    }
}

fn reflex_present_frame(mark_reflex: bool, presenting: u64) -> u64 {
    if mark_reflex { presenting } else { 0 }
}

#[cfg(test)]
#[test]
fn a_present_gap_over_the_floor_and_three_usual_intervals_starts_history_anew() {
    let (last, usual) = (AtomicU64::new(0), AtomicU64::new(0));
    assert!(!history_gap(&last, &usual, 1_000_000, 100), "the first present");
    let mut now = 1_000_000;
    for _ in 0..20 {
        now += 40_000;
        assert!(!history_gap(&last, &usual, now, 100), "25 fps is no gap");
    }
    now += 110_000;
    assert!(!history_gap(&last, &usual, now, 100), "110 ms is under three usual 40 ms intervals");
    now += 400_000;
    assert!(history_gap(&last, &usual, now, 100), "a 400 ms hitch");
    now += 40_000;
    assert!(!history_gap(&last, &usual, now, 100), "the gap was not learnt as usual");
    now += 900_000;
    assert!(!history_gap(&last, &usual, now, 0), "0 turns it off");
}

#[cfg(test)]
#[test]
fn a_new_shape_is_a_change_the_first_and_the_same_are_not() {
    let slot = Mutex::new(None);
    assert!(!differs(&slot, ([1920, 1080], 0)));
    assert!(!differs(&slot, ([1920, 1080], 0)));
    assert!(differs(&slot, ([2560, 1080], 0)));
    assert!(differs(&slot, ([2560, 1080], 1)));
}

#[cfg(test)]
#[test]
fn two_long_stalls_within_a_minute_stop_frame_generation_one_does_not() {
    let mut stalls = VecDeque::new();
    let t0 = Instant::now();
    assert!(!stall_stops(&mut stalls, t0));
    assert!(!stall_stops(&mut stalls, t0 + Duration::from_secs(90)), "the first one is out of the window");
    assert!(stall_stops(&mut stalls, t0 + Duration::from_secs(100)));
}

#[cfg(test)]
#[test]
fn amd_proxy_counts_only_extra_pictures_on_top_of_host_presents() {
    use crate::metrics::{presented, presents};
    let before = presents();
    for generated in [false, true, true, false] {
        presented(1);
        amd_shown(false);
        if generated {
            amd_shown(true);
        }
    }
    assert_eq!(presents() - before, 6);
}
