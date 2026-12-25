//! Frame generation between the title's presented frames, by AMD's FSR
//! frame generation ([`crate::fsrfg`]); Intel's XeSS frame generation
//! ([`crate::xefg`]) is picked at startup and presents through its own swap
//! chain. How many frames are generated to each of the title's (none, or
//! one to three: 2x to 4x) and by which generator are asked for at any
//! time ([`ask`], [`ask_generator`], from the layer's settings: at the start
//! and from its menu), within what the generator offers ([`offered`]: FSR
//! one); off until asked. VIctory Bogdy is AMD only (V2.8): NVIDIA's DLSS
//! frame generation is gone, its [`Generator::Dlss`] is kept only so the
//! settings' numbers stay the same, and it is never offered, so a choice of
//! it falls back to FSR as it always did on an AMD card. The generator works
//! with either of the layer's upscalers: both answer the title's upscaler
//! dispatch, which gives frame generation its inputs.
//!
//! With FSR the layer shows the frames: the context is made and driven
//! through AMD's runtime ([`crate::ffx`]), it writes into pictures of ours,
//! and a thread of ours shows them (below). It needs three things of each of
//! the title's frames:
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
//! The title's present call never waits for any of it.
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
//!   waited for, and the presenting side, the context, our pictures and
//!   input copies are released; the title's presents go the plain way, as
//!   in a run that never had frame generation.
//!
//! FSR given up after failures ([`give_up`]) goes off at the next
//! present and stays off: a count asked of it later is not taken, and
//! [`offered`] says why. A context AMD's runtime refuses to make is not
//! asked of it again for the same picture, render size and flags; FSR
//! steps aside meanwhile.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATES, ID3D12CommandAllocator, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;
use windows::core::Interface;

use crate::host::{Host, HostList, transition};
use crate::object::This;

mod prewarm;
/// V2.8: FSR frame generation held after the start and each loading screen (`BOGDY_FSR_FG_HOLD_FRAMES`).
mod hold;
/// V3.0 (T2): the line of jobs of `bogdy-fg-worker` (`BOGDY_FG_WORKER`).
mod worker;

/// The most frames ever asked for, generated to one of the title's (a 4x
/// rate).
const MOST_GENERATED: u32 = 3;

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
    /// NVIDIA's DLSS frame generation: never offered (VIctory Bogdy is AMD
    /// only); kept so the generators' numbers and indices stay the same.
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

/// The generator last given to [`ask_generator`]: 1 DLSS, 2 FSR, 3 XeSS,
/// 0 the default.
static ASKED_GENERATOR: AtomicU32 = AtomicU32::new(0);

/// [`prepare`]'s findings by generator: the most frames it generates to one
/// of the title's, or why it is not there.
static OFFERED: [OnceLock<Result<u32, String>>; 2] = [OnceLock::new(), OnceLock::new()];

/// The versions of FSR frame generation AMD's runtime offers on the card,
/// newest first; and the one it runs for the last context made.
static FSR_VERSIONS: OnceLock<Vec<String>> = OnceLock::new();
static FSR_RUNS: Mutex<Option<String>> = Mutex::new(None);

/// Why a generator was given up for the run, once it was.
static GAVE_UP: [OnceLock<String>; 2] = [OnceLock::new(), OnceLock::new()];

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
        .cloned()
        .unwrap_or_else(|| Err(NO_UPSCALER.to_owned()))
}

/// The generator that generates on this PC ([`pick`]).
fn chosen() -> Generator {
    pick(ASKED_GENERATOR.load(Relaxed), can(Generator::Dlss), can(Generator::Fsr), crate::xefg::failed())
}

/// The generator for this PC: the one named (`asked`: 1 DLSS, 2 FSR) where
/// it can generate; else (none named, XeSS named but not presenting, or the
/// named one not there) DLSS where it can, else FSR where it can. After
/// XeSS's swap chain could not be made (`xess_failed`) it is FSR. Where
/// neither can, the named one, for [`offered`] to say why. (DLSS never can
/// since V2.8, AMD only: `dlss` is always false in a run, so this is FSR
/// wherever FSR can generate, as it always was on an AMD card.)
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
/// frames it can generate to one of the title's (FSR 1); or why there is
/// no frame generation in this run (no upscaler of the layer's, no camera
/// hook, no AMD runtime, given up after failures, ...).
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
    ASKED.store(count.min(MOST_GENERATED), Relaxed);
    wanted().1
}

/// Asks for a generator (1 DLSS, never offered: FSR stands in; 2 FSR, 3 XeSS;
/// `None`: the default, FSR), from any thread at any time; taken at the
/// title's next present (XeSS is picked up at startup by [`crate::xefg`]).
///
/// V3.1 C: 4 is the "Bogdy" generator (experimental): FSR's frame plus the
/// engine's own 3x/4x (`crate::fgmulti`), with the layer's own pacer (AMD's
/// swap chain is not made for it, `crate::fsrfg_proxy::proxy_asked`). For
/// everything else it is FSR ([`pick`]).
pub fn ask_generator(which: Option<u32>) {
    let n = match which {
        Some(n @ (1..=4)) => n,
        _ => 0,
    };
    let was = ASKED_GENERATOR.swap(n, Relaxed);
    bogdy_core::fgmulti::set_bogdy_chosen(n == 4);
    if (was == 4) != (n == 4) {
        tracing::info!(bogdy = n == 4, "frame generator: Bogdy (experimental) {}", if n == 4 { "chosen" } else { "not chosen" });
    }
}

/// V3.1 C: the "Bogdy" generator is chosen and can run in this run: FSR's
/// frames come through the layer's own pacer (not AMD's swap chain, made at
/// the start for a run that did not choose Bogdy).
pub(crate) fn bogdy_runs() -> bool {
    ASKED_GENERATOR.load(Relaxed) == 4 && !crate::fsrfg::proxy()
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

/// The catalog's text of `key` with its places filled.
fn say(key: &str, args: &[&dyn std::fmt::Display]) -> String {
    bogdy_core::i18n::format(key, args)
}

fn unavailable_status(why: &str) -> String {
    say("status.not_there", &[&why])
}

/// For the settings menu: how frame generation stands against what was
/// asked for, and which generator generates; empty while none is asked for.
pub fn status() -> String {
    if crate::xefg::presents() {
        let cap_note = match crate::xefg::capped() {
            Some((req, cap)) => format!(" {}", say("status.fg_xess_cap", &[&req, &cap])),
            None => String::new(),
        };
        let mut said = match crate::xefg::status() {
            Some((version, shown)) => say("status.fg_xess_generates", &[&version, &shown, &cap_note]),
            None => say("status.fg_xess_waiting", &[&cap_note]),
        };
        if ASKED_GENERATOR.load(Relaxed) != 3 {
            said.push(' ');
            said.push_str(&say("status.fg_restart_to_change", &[]));
        }
        return said;
    }
    let asked = asked();
    if asked == 0 {
        return String::new();
    }
    // XeSS asked for but not presenting: another generator stands in.
    let instead = match match ASKED_GENERATOR.load(Relaxed) {
        3 if crate::xefg::failed() => "status.fg_xess_failed",
        3 if std::env::var_os("BOGDY_FRAME_GENERATOR_START").is_some() => "status.fg_launcher_fsr",
        3 => "status.fg_xess_next_start",
        4 if crate::fsrfg::proxy() => "status.fg_bogdy_next_start",
        _ => "",
    } {
        "" => String::new(),
        key => format!("{} ", say(key, &[])),
    };
    let (generator, most) = match offered() {
        Ok(found) => found,
        Err(why) => return format!("{instead}{}", unavailable_status(&why)),
    };
    // The layer's upscaler, whose dispatch gives the inputs: as the title
    // was last told, without fixing what it is told first.
    if !crate::dlss::on() {
        return say("status.fg_needs_fsr_xess", &[]);
    }
    let count = asked.min(if generator == Generator::Fsr { crate::fgmulti::live_most(most) } else { most });
    let active = (running(), generated_each()) == (Some(generator), count);
    let mut said = if active && bogdy_runs() {
        format!("{instead}{}", say("status.fg_bogdy_active", &[&crate::fgmulti::shown_label(), &fsr_version()]))
    } else if active {
        format!("{instead}{}", say("status.fg_fsr_active", &[&count, &(count + 1), &fsr_version()]))
    } else {
        format!("{instead}{}", say("status.fg_next_present", &[&generator.name()]))
    };
    if asked > most {
        said.push_str(&format!(" {}", say("status.fg_most", &[&(most + 1)])));
    }
    // V3.0 C: past 2x, how it stands and the warning.
    said.push_str(&crate::fgmulti::status_note(count));
    if active && generator == Generator::Fsr && IDLE.load(Relaxed) >= IDLE_SAID {
        said.push_str(&format!(" {}", say("status.fg_idle", &[&bogdy_core::i18n::text(idle_key(IDLE_WHY.load(Relaxed)))])));
    }
    said
}

/// The version of FSR frame generation that runs: the one AMD's runtime
/// named for the last context made, else the newest it offers, which it
/// makes unless told otherwise.
fn fsr_version() -> String {
    held(&FSR_RUNS).clone().unwrap_or_else(|| {
        FSR_VERSIONS.get().and_then(|v| v.first()).map_or_else(|| "?".to_owned(), |v| say("status.fg_offered", &[v]))
    })
}

/// What was asked for.
fn asked() -> u32 {
    ASKED.load(Relaxed)
}

/// V3.0 (T1, FidelityFX #197): frame generation is asked for and not
/// generating yet, and nothing says it cannot (not given up, not refused by
/// its runtime, no other swap chain presenting): its memory is still to come
/// on the card (`crate::cardmem`'s reserve for it). Atomics and two cells.
pub(crate) fn generation_pending() -> bool {
    if asked() == 0 || generated_each() > 0 || crate::xefg::presents() {
        return false;
    }
    let g = chosen();
    GAVE_UP[g.index()].get().is_none() && !matches!(OFFERED[g.index()].get(), Some(Err(_)))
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
    match OFFERED[generator.index()].get() {
        // (V3.0 C: back to one once FSR's runtime does not honour more, `crate::fgmulti`.)
        Some(Ok(most)) if can(generator) => (generator, asked().min(crate::fgmulti::live_most(*most))),
        _ => (generator, 0),
    }
}

/// The frames generated to each of the title's as of its last present (0:
/// off), and the generator (its index and one; 0: off); changed only by
/// [`switch`], under the lock of [`PRESENTING`], which holds a presenting
/// side exactly while they are not 0.
static GENERATED_EACH: AtomicU32 = AtomicU32::new(0);
static RUNNING: AtomicU32 = AtomicU32::new(0);

/// The frames generated to each of the title's now (0: off).
pub fn generated_each() -> u32 {
    GENERATED_EACH.load(Relaxed)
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
/// [`offered`]: DLSS never (AMD only), and AMD's runtime, once
/// [`crate::ffx::prepare`] loaded it. The lines to print:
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
            Err(why) => format!("frame generation by {name} not there: {why}"),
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

/// Why DLSS frame generation is not there: never, VIctory Bogdy is AMD only
/// (V2.8). [`pick`] then falls back to FSR, as it always did on an AMD card.
fn available_dlss() -> Result<u32, String> {
    Err(crate::vendor::AMD_ONLY_REASON.to_owned())
}

/// The most frames FSR generates to one of the title's, or why it is not
/// there: AMD's runtime, and a version of its frame generation for the card.
fn available_fsr() -> Result<u32, String> {
    crate::ffx::prepare().map_err(|why| format!("AMD's FidelityFX runtime is not there: {why}"))?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let versions: Vec<String> = crate::ffx::versions(crate::ffx::CREATE_FRAMEGENERATION).into_iter().map(|(_, name)| name).collect();
    if versions.is_empty() {
        return Err("AMD's FidelityFX runtime offers no frame generation on this card".to_owned());
    }
    let _ = FSR_VERSIONS.set(versions);
    // V3.0 C (`crate::fgmulti`, off by default): more where a switch asks.
    Ok(FSR_MOST.max(crate::fgmulti::fsr_offer()))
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
    /// V2.8 (`BOGDY_FG_POOL_TRIM`): when the pair was last handed out (`crate::host::now_ms`).
    used_ms: AtomicU64,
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

/// V2.8 (`BOGDY_FG_POOL_TRIM=1`, off by default): idle slots over
/// [`COPY_KEEP`] (none while frame generation is off) that have not been
/// handed out for [`COPY_IDLE_MS`] are let go. A slot with no references
/// outside the pool is idle: the reuse above writes such a slot again at
/// once, so letting it go is as safe. Each pair is two textures at the
/// render size (depth and motion vectors): 10-30 MB at 1080p-4K.
const COPY_KEEP: usize = 4;
const COPY_IDLE_MS: u64 = 10_000;

fn pool_trim() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = bogdy_core::switches::var("BOGDY_FG_POOL_TRIM").is_some_and(|v| matches!(v.trim(), "1" | "on" | "true" | "yes"));
        if on {
            tracing::info!(
                "frame generation: idle input copies and colour-without-interface textures are let go (BOGDY_FG_POOL_TRIM=1)"
            );
        }
        on
    })
}

/// The idle slots of `pool` past the first `keep` that were last used
/// `idle_ms` or longer before `now`, taken out (to be dropped outside the lock).
fn trim_idle<T>(pool: &mut Vec<Arc<T>>, used: impl Fn(&T) -> u64, now: u64, keep: usize, idle_ms: u64) -> Vec<Arc<T>> {
    let mut out = Vec::new();
    let mut i = pool.len();
    while i > 0 && pool.len() > keep {
        i -= 1;
        if Arc::strong_count(&pool[i]) == 1 && now.saturating_sub(used(&pool[i])) >= idle_ms {
            out.push(pool.remove(i));
        }
    }
    out
}

/// Let go of idle input copies (`BOGDY_FG_POOL_TRIM`), at most once a second.
fn trim_copies() {
    if !pool_trim() {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    if now.saturating_sub(LAST.load(Relaxed)) < 1000 {
        return;
    }
    LAST.store(now, Relaxed);
    let keep = if generated_each() != 0 { COPY_KEEP } else { 0 };
    let gone = trim_idle(&mut held(&COPIES), |c| c.used_ms.load(Relaxed), now, keep, COPY_IDLE_MS);
    if !gone.is_empty() {
        COPIES_TRIMMED.fetch_add(gone.len() as u64, Relaxed);
        tracing::debug!(slots = gone.len(), keep, "frame generation: idle input copy pairs let go (BOGDY_FG_POOL_TRIM)");
    }
}

/// Input copy pairs let go since the start (`BOGDY_FG_POOL_TRIM`).
static COPIES_TRIMMED: AtomicU64 = AtomicU64::new(0);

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

/// The last submitted dispatch, until present. Some(None) is an explicit
/// miss: a recovery before that same present cannot reuse pre-miss history.
static SUBMITTED: Mutex<Option<Option<Inputs>>> = Mutex::new(None);

fn take_submitted() -> Option<Inputs> {
    held(&SUBMITTED).take().flatten()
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

/// [`idle_why`] for the menu: the catalog's key.
fn idle_key(why: u32) -> &'static str {
    match why {
        1 => "status.fg_idle_upscaler",
        2 => "status.fg_idle_camera",
        3 => "status.fg_idle_read_back",
        5 => "status.fg_idle_speed",
        6 => "status.fg_idle_hold",
        7 => "status.fg_idle_adapt",
        _ => "status.fg_idle_failed",
    }
}

/// Why frame generation generates nothing (`why` as [`IDLE_WHY`] keeps it).
fn idle_why(why: u32) -> &'static str {
    match why {
        1 => "no upscaler dispatch of the layer's reaches it (with the game's own upscaler there are no motion vectors: choose FSR, XeSS or DLSS as the upscaler)",
        2 => "the frame's camera is not known",
        3 => "each frame is read back at once",
        5 => "the camera moves faster than BOGDY_FG_PAUSE_SPEED",
        6 => "it is held after the start or a loading screen (BOGDY_FSR_FG_HOLD_FRAMES)",
        7 => "the base frame rate is out of BOGDY_FG_ADAPT's range",
        _ => "making its context or generating fails (see the log)",
    }
}

/// Whether a run of [`IDLE_SAID`] presents without a generated picture is
/// only the start: no frame generated yet in this run and no upscaler
/// dispatch reached it, as on the start screen and the first loading
/// screen, where the title draws with no upscaler at all (V2.7: the
/// warning came there in every run, before the world).
fn idle_is_start(why: u32, ever_generated: bool) -> bool {
    // (V2.8: a frame held by `BOGDY_FSR_FG_HOLD_FRAMES` is part of the start too.)
    matches!(why, 1 | 6) && !ever_generated
}

/// One present without a generated picture, for reason `why`; said once when
/// [`IDLE_SAID`] of them come in a row (else the log of a run that never
/// generates a picture says nothing).
fn idled(generator: Generator, why: u32, amd: bool) {
    IDLE_WHY.store(why, Relaxed);
    if IDLE.fetch_add(1, Relaxed) + 1 == IDLE_SAID {
        if amd && idle_is_start(why, EVER_GENERATED.load(Relaxed)) {
            static SAID_START: AtomicBool = AtomicBool::new(false);
            if !SAID_START.swap(true, Relaxed) {
                tracing::info!(
                    "{} frame generation is on and has generated nothing yet in {IDLE_SAID} frames: the title has not \
                     dispatched its upscaler yet (start screen or loading: expected; in the world the \"FSR check\" \
                     line every 30 s says whether it does)",
                    generator.name()
                );
            }
            // The start note has its own one-shot: the run is counted again
            // from here, so a later run of `IDLE_SAID` in the world (another
            // reason, or after a generated frame) still gets the warning once.
            IDLE.store(0, Relaxed);
            return;
        }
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
/// V2.7, AMD: frames presented as they are while the camera moved faster
/// than `BOGDY_FG_PAUSE_SPEED` ([`crate::fgpause`]).
static PAUSED_FOR_SPEED: AtomicU64 = AtomicU64::new(0);
/// V2.8, AMD: frames presented as they are while FSR frame generation is held after the start
/// or a loading screen (`BOGDY_FSR_FG_HOLD_FRAMES`, [`hold`]).
static HELD_AFTER_LOAD: AtomicU64 = AtomicU64::new(0);
/// A frame was generated in this run (the idle line tells the start apart).
static EVER_GENERATED: AtomicBool = AtomicBool::new(false);

/// The pause at camera speed started or ended: said for the first 32
/// changes, then counted (in the report line).
fn say_speed_pause(paused: bool, kmh: f64, limit: f64) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    let n = SAID.fetch_add(1, Relaxed);
    if n < 32 {
        if paused {
            tracing::info!(
                "FSR frame generation paused: the camera moves at {kmh:.0} km/h, over {limit:.0} (BOGDY_FG_PAUSE_SPEED; \
                 change {} of the first 32 said)",
                n + 1
            );
        } else {
            tracing::info!(
                "FSR frame generation resumes: the camera at {kmh:.0} km/h (BOGDY_FG_PAUSE_SPEED {limit:.0}; change {} of \
                 the first 32 said)",
                n + 1
            );
        }
    }
}
static RESETS: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static COPIED: AtomicU64 = AtomicU64::new(0);
static UNSUBMITTED: AtomicU64 = AtomicU64::new(0);
thread_local! {
    /// V2.7, while the frame is measured (`crate::framecsv`): µs this thread
    /// spent in the swap chain's `Present` ([`Presenting::present`]), taken by
    /// the present under AMD's swap chain as `HITCH_FG_CALL`.
    static PRESENT_CALL_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
/// Since the start; by generator.
static FEATURES: AtomicU64 = AtomicU64::new(0);
static COPIES_MADE: AtomicU64 = AtomicU64::new(0);

/// Pairs of depth and motion-vector copies made since the start (every build,
/// for the closing line).
pub(crate) fn copies_made() -> u64 {
    COPIES_MADE.load(Relaxed)
}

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
/// If all six are held by lists or presents, this frame skips generation.
fn input_copies(depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Option<Arc<InputCopies>> {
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
    let mut pool = held(&COPIES);
    let replace = match copy_slot(&pool, |copies| copies.made_for == made_for)? {
        CopySlot::Reuse(index) => {
            pool[index].used_ms.store(crate::host::now_ms(), Relaxed);
            return Some(pool[index].clone());
        }
        CopySlot::Replace(index) => Some(index),
        CopySlot::New => None,
    };
    let made = Arc::new(InputCopies {
        depth: texture(&made_for[0], INPUT_REST)?,
        vectors: texture(&made_for[1], INPUT_REST)?,
        made_for,
        used_ms: AtomicU64::new(crate::host::now_ms()),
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
    generated_each() != 0 || crate::xefg::presents()
}

/// The title's upscaler dispatch was answered on `list`, the host side of
/// `title_list`: the frame's depth and motion vectors are copied where the
/// dispatch stands, and its camera is read.
pub(crate) fn dispatched(list: &HostList, title_list: This, d: &Dispatched) {
    if !wants_inputs() {
        return;
    }
    let _zone = bogdy_tracy::zone!("frame generation: copy the frame's inputs");
    let (Some(depth), Some(vectors)) = (crate::resource::host_resource(d.depth), crate::resource::host_resource(d.vectors)) else {
        missed_upscale(Some(title_list));
        return;
    };
    let Some(copies) = input_copies(depth, vectors) else {
        missed_upscale(Some(title_list));
        return;
    };
    const COPY_SOURCE: u32 = 0x800;
    crate::list::uses(list, d.depth, COPY_SOURCE);
    crate::list::uses(list, d.vectors, COPY_SOURCE);
    // SAFETY: an open host list; the title's two textures in the layouts
    // it hands them to its upscaler in, which shaders read and so a copy
    // may (`crate::barriers`); our two, which every list leaves in their
    // state of rest.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(&copies.depth, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(&copies.vectors, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.list.CopyResource(&copies.depth, depth);
        list.list.CopyResource(&copies.vectors, vectors);
        list.list.ResourceBarrier(&[
            transition(&copies.depth, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
            transition(&copies.vectors, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
        ]);
    }
    list.hold(Box::new(copies.clone()));
    COPIED.fetch_add(1, Relaxed);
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
    };
    pending_input(title_list, Some(inputs));
}

/// Replace inputs from an earlier dispatch on this list. Clear the
/// submitted slot only if the list itself actually reaches submission.
pub(crate) fn missed_upscale(title_list: Option<This>) {
    if let Some(title_list) = title_list && wants_inputs() {
        pending_input(title_list, None);
    }
}

fn pending_input(title_list: This, mut inputs: Option<Inputs>) {
    // (The list the submission will name: with calls written down, not the
    // title's, `crate::list::thin`.)
    let key = crate::list::submitted_as(title_list) as usize;
    if key == 0 {
        return;
    }
    let mut pending = held(&PENDING);
    let prior = pending.iter_mut().find(|(k, _)| *k == key).map(|(_, item)| item);
    carry_reset(prior, &mut inputs, |i| &mut i.reset);
    record_pending(&mut pending, key, inputs);
    PENDING_ANY.store(true, Relaxed);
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

/// The state our input copies rest in between lists.
pub(crate) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = INPUT_REST;

type M4 = [[f64; 4]; 4];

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
    /// Camera space to clip space without jitter.
    pub(crate) to_clip: M4,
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
        Some(View { to_world, from_world, to_clip })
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

/// Everything the presenting side has, under one lock: the thread that
/// presents the title's frames and [`pacer`] take turns.
struct Presenting {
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
    /// Things lists of ours name, each until our fence passes its value.
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    /// The pictures still to show of the title's last frame, with their times.
    waiting: VecDeque<(Instant, Shown)>,
    /// Fence of the first generated picture and the title's present: the
    /// steps of what waits start when the card has made it ([`pacer`],
    /// `BOGDY_FG_PACE_MADE=1` only).
    pace_anchor: Option<(u64, Instant)>,
    /// How evenly the pictures reach the screen (a line every 5 s).
    meter: ShownMeter,
    /// The title's last present, and the time between its presents.
    last: Option<Instant>,
    interval: Duration,
    /// When the title's own picture of its last generated-to frame is due
    /// (`BOGDY_FG_EVEN_START`).
    last_due: Option<Instant>,
    /// The last frame's camera, if the frame before this one was generated to.
    earlier: Option<View>,
    /// The next evaluation starts anew: the frame before it was not given
    /// to the feature.
    anew: bool,
    /// The time between the title's last two presents.
    step: Duration,
    failures: u32,
    /// V2.7, AMD: the pause at camera speed (`BOGDY_FG_PAUSE_SPEED`, off).
    speed: crate::fgpause::Gate,
    /// V2.8, AMD: the adaptive pause (`BOGDY_FG_ADAPT`, off).
    adapt: crate::fgadapt::Gate,
    /// V2.7, under AMD's swap chain (`BOGDY_FSR_FG_PROXY_HUDLESS`): our copy of the
    /// colour without the interface its generation reads, at rest where a shader reads it.
    proxy_hudless: Option<ID3D12Resource>,
}

// SAFETY: host objects that are free-threaded (a swap chain, a fence, lists
// used by whoever holds the lock) and plain values.
unsafe impl Send for Presenting {}

static PRESENTING: Mutex<Option<Presenting>> = Mutex::new(None);

/// Told when [`Presenting::waiting`] gains a picture.
static WAITING: Condvar = Condvar::new();

/// V3.0 (T2): a job of `bogdy-fg-worker`, run with [`PRESENTING`] held.
type FgJob = Box<dyn FnOnce(&mut Presenting, &Host) + Send>;
static FG_JOBS: worker::Worker<FgJob> = worker::Worker::new();
/// Jobs run on `bogdy-fg-worker`, and the microseconds the title's presents
/// waited for them, since the last frame line.
static FG_JOBS_RUN: AtomicU64 = AtomicU64::new(0);
static FG_SETTLE_US: AtomicU64 = AtomicU64::new(0);
/// Title frames a job could not show at all (no list or no buffer), since the last frame line.
static FG_WORKER_LOST: AtomicU64 = AtomicU64::new(0);

/// V3.0 (T2, `BOGDY_FG_WORKER`, aggressive level: on with
/// `BOGDY_CPU_PROFILE=aggressive`, `0`/`1` decide): under AMD's swap chain the
/// generation's list (FidelityFX's configure, prepare and dispatch recorded),
/// the list that puts the title's picture into AMD's buffer, and AMD's
/// `Present` (which holds the caller while its pacing waits) leave the title's
/// presenting thread for `bogdy-fg-worker`. What must stay ordered with the
/// title's lists stays on the title's thread: the copy of its picture and of
/// its planes into ours, on the graphics queue ahead of the title's next
/// lists. The worker's list goes on the same queue after that copy, so the
/// card runs them in that order. The title's next present (and a resize, and
/// a switch of the generation) first waits until the worker has run every job
/// handed to it ([`fg_settle`]): FidelityFX's calls keep their order frame by
/// frame (configure, present, next configure) on one thread, and our picture
/// is never written while the worker reads it. A generation that fails on the
/// worker shows our copy of the title's picture with its planes, as the
/// caller would have shown the title's own. Off: as before, all on the title's
/// thread.
fn fg_worker_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::cpuprofile::aggressive_switch("BOGDY_FG_WORKER");
        tracing::info!(
            on,
            "frame generation: under AMD's swap chain, the generation's recording and AMD's Present on \
             bogdy-fg-worker (BOGDY_FG_WORKER; V3.0 aggressive level)"
        );
        on
    })
}

/// Whether `bogdy-fg-worker` runs (started once); false: jobs run inline.
fn fg_worker_started() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("bogdy-fg-worker".into()).spawn(|| {
            crate::host::frame_thread();
            loop {
                let job = FG_JOBS.next();
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut presenting = held(&PRESENTING);
                    if let (Some(p), Some(host)) = (presenting.as_mut(), crate::host::host()) {
                        job(p, host);
                    }
                }));
                if ran.is_err() {
                    // As a panic on the title's presenting thread would end at its FFI boundary.
                    tracing::error!("frame generation: a job panicked on bogdy-fg-worker; aborting");
                    std::process::abort();
                }
                FG_JOBS_RUN.fetch_add(1, Relaxed);
                FG_JOBS.finished();
            }
        });
        match spawned {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!(error = %e, "frame generation: bogdy-fg-worker did not start; its jobs run inline (BOGDY_FG_WORKER)");
                false
            }
        }
    })
}

/// Waits until `bogdy-fg-worker` has run every job handed to it (nothing with
/// `BOGDY_FG_WORKER` off). Called before [`PRESENTING`] is taken by the title's
/// side.
fn fg_settle() {
    if fg_worker_wanted() {
        FG_SETTLE_US.fetch_add(FG_JOBS.settle().as_micros() as u64, Relaxed);
    }
}

impl Presenting {
    fn new(host: &Host, swap_chain: &IDXGISwapChain3, window: ([u32; 2], DXGI_FORMAT)) -> Option<Presenting> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        Some(Presenting {
            swap_chain: swap_chain.clone(),
            window,
            fence,
            sent: 0,
            lists: Vec::new(),
            pictures: None,
            feature: None,
            refused: None,
            retiring: Vec::new(),
            waiting: VecDeque::new(),
            pace_anchor: None,
            meter: ShownMeter::new(),
            last: None,
            interval: Duration::from_micros(33_333),
            last_due: None,
            earlier: None,
            anew: true,
            step: Duration::from_micros(33_333),
            failures: 0,
            speed: crate::fgpause::Gate::new(),
            adapt: crate::fgadapt::Gate::new(),
            proxy_hudless: None,
        })
    }

    /// Our copy for the colour without the interface `ring`, made again when its
    /// size or format changes (the old one goes once our lists have run; AMD's
    /// presents that read it were waited for at this present). None: not made.
    fn proxy_hudless_for(&mut self, ring: &ID3D12Resource) -> Option<ID3D12Resource> {
        let (want, key) = describe(ring);
        if let Some(have) = &self.proxy_hudless
            && describe(have).1 == key
        {
            return Some(have.clone());
        }
        let desc = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, Alignment: 0, ..want };
        let made = texture(&desc, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)?;
        if let Some(old) = self.proxy_hudless.replace(made.clone()) {
            self.retire(Box::new(old));
        }
        Some(made)
    }

    fn reap(&mut self) -> u64 {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        self.retiring.retain(|(value, _)| *value > finished);
        finished
    }

    /// Records with `record` into a list of ours whose last run has
    /// finished (a new one if none has), runs it on the graphics queue and
    /// signals our fence behind it. False if there was no list or it did
    /// not run.
    fn run(&mut self, host: &Host, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> bool {
        let finished = self.reap();
        let index = match self.lists.iter().position(|l| l.sent <= finished) {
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
                        self.lists.push(list);
                        self.lists.len() - 1
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "frame generation: no host list");
                        return false;
                    }
                }
            }
        };
        let own = &mut self.lists[index];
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
        // The queue may have accepted the list before signaling failed.
        // Its resources cannot be reclaimed without a completion fence.
        if let Err(error) = host.run_own(&own.list, &self.fence, self.sent + 1) {
            crate::host::fail(format_args!("frame generation: a submitted list could not be tracked ({error})"));
        }
        self.sent += 1;
        own.sent = self.sent;
        true
    }

    /// Keeps `thing` until the list of ours run last has finished.
    fn retire(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.retiring.push((self.sent, thing));
    }

    /// Shows one of our pictures: put into the swap chain's buffer on a
    /// list of ours, with the planes over it, then presented.
    fn show(&mut self, host: &Host, shown: Shown) {
        self.show_with(host, shown, None);
    }

    /// As [`Presenting::show`]; with `amd_ui` (AMD's swap chain) the planes over
    /// the picture are left to its present callback (`crate::fsrfg::set_interface`).
    fn show_with(&mut self, host: &Host, shown: Shown, proxy_ui: Option<crate::fsrfg::PresentUi>) -> bool {
        let amd_ui = proxy_ui.is_some();
        let Some(pictures) = self.pictures.clone() else { return false };
        let source = match shown {
            Shown::Kept => &pictures.kept,
            Shown::Generated(i) => &pictures.generated[i],
        };
        // SAFETY: our swap chain.
        let back = unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex();
            self.swap_chain.GetBuffer::<ID3D12Resource>(index)
        };
        let Ok(back) = back else { return false };
        let (size, format) = self.window;
        // Copied where it has the window's size, drawn stretched where not.
        // (An exposure offset, `BOGDY_EXPOSURE`: drawn, the offset applied.)
        let whole = [pictures.made_for.0, pictures.made_for.1] == size && !crate::planes::exposure_active();
        // The layer's panel over the picture, if one shows: its buffer.
        let mut panel = None;
        let ran = self.run(host, |list| {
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
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    panel = crate::overlay::record(host, list, &back, format, size[0], size[1]);
                }
                to(&mut state, D3D12_RESOURCE_STATE_PRESENT);
            }
        });
        if let Some(panel) = panel {
            // Until that list has run (or at once, if it did not).
            self.retire(Box::new(panel));
        }
        if ran && amd_ui {
            // AMD's present callback draws them over every picture it shows.
            crate::fsrfg::set_interface(proxy_ui);
        }
        if ran {
            self.present();
            if !amd_ui && !(shown == Shown::Generated(0) && self.pace_anchor.is_some()) {
                // The first generated picture is counted when the card has
                // made it (`ShownMeter::anchored`), where the pacer waits.
                self.meter.shown(shown, 0, Instant::now());
            }
        }
        ran
    }

    /// Under AMD's swap chain: its generation stops until the next frame
    /// given to the FSR context.
    fn pause_fsr_proxy(&self) {
        if let Some(feature) = &self.feature {
            feature.context.pause_proxy();
        }
    }

    fn present(&self) {
        let _zone = bogdy_tracy::zone!("frame generation: swap chain Present");
        let (sync_interval, flags) = crate::host::present_params();
        let called = crate::framecsv::measuring().then(Instant::now);
        // SAFETY: our swap chain, whose current buffer a list on the queue writes.
        crate::host::presented(unsafe { self.swap_chain.Present(sync_interval, flags) });
        // V3.0 (T2, #206): AMD's swap chain's waitable object taken (`BOGDY_FG_WAITABLE_DRAIN`).
        crate::fsrfg_proxy::drain_waitable();
        if let Some(called) = called {
            PRESENT_CALL_US.set(PRESENT_CALL_US.get() + called.elapsed().as_micros() as u64);
        }
        PRESENTED.fetch_add(1, Relaxed);
    }

    /// The title's next frame is here: of what still waits, the generated
    /// pictures are let go and the title's own picture is shown now.
    fn catch_up(&mut self, host: &Host) {
        self.pace_anchor = None;
        let waiting = std::mem::take(&mut self.waiting);
        for (_, shown) in waiting {
            match shown {
                Shown::Generated(k) => {
                    DROPPED.fetch_add(1, Relaxed);
                    crate::fgmulti::note_dropped(k);
                }
                Shown::Kept => {
                    LATE.fetch_add(1, Relaxed);
                    self.show(host, Shown::Kept);
                }
            }
        }
    }

    /// Waits until every list of ours has run (bounded: a removed device
    /// never signals).
    fn wait(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < self.sent && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Our pictures for a frame of this size and format, with `count`
    /// generated ones, and our copies for the planes `over` it.
    fn pictures_for(&mut self, size: [u32; 2], format: DXGI_FORMAT, count: usize, over: &[Over]) -> Option<Arc<Pictures>> {
        let key = (size[0], size[1], format.0);
        let (over_descs, over_for): (Vec<_>, Vec<_>) = over.iter().map(|plane| describe(&plane.0.texture)).unzip();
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
        Some(made)
    }
}

/// The pictures a context made ahead (`BOGDY_FG_PREWARM`, [`prewarm`]) is for,
/// if one may be: under AMD's swap chain (`proxy`) the window's, as before;
/// with the layer's own FSR generation on an AMD card (`own_fsr_on_amd`) the
/// title's picture `size` (what [`present`] makes the context for there, so
/// the last run's note can match it); else none.
fn ahead_pictures(
    proxy: bool,
    own_fsr_on_amd: bool,
    window: [u32; 2],
    size: [u32; 2],
) -> Option<[u32; 2]> {
    if proxy {
        Some(window)
    } else if own_fsr_on_amd {
        Some(size)
    } else {
        None
    }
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
    let started = std::time::Instant::now();
    let context = crate::fsrfg::Context::make([picture.0, picture.1], DXGI_FORMAT(picture.2), render, made.flags);
    // V2.6: how long the making held the frame (the first world frame's stall).
    tracing::info!(ms = started.elapsed().as_millis() as u64, "frame generation: the context's making took");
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
    prewarm::remember(&made);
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

/// Inputs gathered so far are let go: no present takes them.
fn forget_inputs() {
    {
        let mut pending = held(&PENDING);
        pending.clear();
        PENDING_ANY.store(false, Relaxed);
        *held(&SUBMITTED) = None;
    }
    held(&COPIES).retain(|copies| Arc::strong_count(copies) > 1);
}

/// Releases stopped FSR state only after its last submitted list finishes.
fn drop_finished(presenting: &mut Option<Presenting>) {
    if presenting.as_mut().is_some_and(|p| p.reap() >= p.sent) {
        *presenting = None;
    }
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
        drop_finished(presenting);
        forget_inputs();
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
        tracing::info!("frame generation: off; the title's frames are presented as they are");
        return 0;
    }
    match presenting {
        Some(p) => {
            p.anew = true;
            p.earlier = None;
            p.failures = 0;
        }
        None => {
            // Of frames before it was on, and maybe of one long before.
            forget_inputs();
            let Some(made) = Presenting::new(host, swap_chain, window) else {
                give_up(generator, format_args!("no fence"));
                return 0;
            };
            *presenting = Some(made);
            static PACER: Once = Once::new();
            PACER.call_once(|| {
                let _ = std::thread::Builder::new().name("bogdy-frame-pacer".into()).spawn(pacer);
            });
        }
    }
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
    // V3.0 (`BOGDY_FG_WORKER`): what the worker was handed at the last present has run.
    fg_settle();
    // The frame's colour without the interface (`crate::hudless`,
    // `BOGDY_FSR_HUDLESS`, AMD's FSR only): this present's texture joins the
    // ring of textures the title presents, and the first copy submitted for
    // it since its last present, if any, is it. Consumed at every present, so
    // a copy of an earlier frame's composite is never taken for a later one's.
    let hudless = crate::hudless::presented(&shown.texture);
    // V2.7, AMD cards: the 30 s "FSR check" line (log only, `BOGDY_FSR_CHECK_LINE`).
    crate::fsrcheck::tick(host.is_amd(), || {
        (running() == Some(Generator::Fsr) && generated_each() != 0)
            .then(|| format!("FSR {} {}x", fsr_version(), generated_each() + 1))
    });
    if crate::xefg::presents() {
        // Intel's swap chain generates (`crate::xefg`): one generator at a time.
        return false;
    }
    // FSR, shown by the layer. (DLSS is never offered, so a target naming it
    // asks for none: FSR's generation goes off below if it was on.)
    let target = wanted();
    let mut presenting = held(&PRESENTING);
    if target.1 == 0 && generated_each() == 0 {
        drop_finished(&mut presenting);
        return false;
    }
    let _zone = bogdy_tracy::zone!("frame generation: present");
    let each = switch(&mut presenting, host, swap_chain, (window, format), target);
    if each == 0 {
        return false;
    }
    let generator = target.0;
    // AMD's swap chain (`crate::fsrfg::proxy`, `BOGDY_FSR_FG_PROXY`) generates,
    // shows and paces FSR's frames itself.
    let amd_path = generator == Generator::Fsr && crate::fsrfg::proxy();
    // `BOGDY_FG_PREWARM` (off): the context made ahead under AMD's swap chain
    // (pictures of the window, as before) or, on an AMD card only, with the
    // layer's own FSR generation (pictures of the title's size).
    let own_fsr_on_amd = generator == Generator::Fsr && host.is_amd();
    let ahead_for = ahead_pictures(amd_path, own_fsr_on_amd, window, size);
    let Some(p) = presenting.as_mut() else { return false };
    if p.swap_chain != *swap_chain {
        p.swap_chain = swap_chain.clone();
    }
    // What still waits is shown in the window as it was when it was made.
    p.catch_up(host);
    // Even a present with no captured inputs must free finished slots.
    p.reap();
    // V2.8 (`BOGDY_FG_POOL_TRIM`): and idle input copies go.
    trim_copies();
    p.window = (window, format);
    // V2.8 (`BOGDY_FSR_FG_HOLD_FRAMES`, AMD's FSR, off by default): frames held after the
    // start and each loading screen ([`hold`]); no context is made ahead while it is on.
    let hold_frames = if own_fsr_on_amd { hold::frames() } else { 0 };
    if let Some(pictures) = ahead_for.filter(|_| hold_frames == 0) {
        // `BOGDY_FG_PREWARM` (off): once, from the title's first present.
        prewarm::start(pictures, format.0);
    }
    TITLE_FRAMES.fetch_add(1, Relaxed);
    if own_fsr_on_amd {
        crate::fsrcheck::fg_frame();
    }
    let now = Instant::now();
    if let Some(last) = p.last.replace(now) {
        p.step = now.duration_since(last);
        // Half the last step and half the one before: one long frame does
        // not double the next frame's steps.
        let step = p.step.clamp(Duration::from_millis(4), Duration::from_millis(100));
        p.interval = (p.interval + step) / 2;
    }
    // V2.8, AMD cards (`BOGDY_FG_ADAPT`, off by default): the base rate is
    // looked at every present of the title, generated to or not (`crate::fgadapt`).
    // SAFETY: a plain query of a live swap chain.
    let hwnd = if own_fsr_on_amd { unsafe { p.swap_chain.GetHwnd() }.map_or(0, |h| h.0 as isize) } else { 0 };
    let adapt = if own_fsr_on_amd { crate::fgadapt::config(hwnd) } else { None };
    // V2.8, under AMD's swap chain: whether the driver's frame pacing can run (log, `crate::fgpacing`).
    if amd_path && own_fsr_on_amd {
        let base = 1.0 / p.interval.as_secs_f64().max(1e-3);
        crate::fgpacing::look(hwnd, base, crate::fsrfg_proxy::fg4_offered());
    }
    if let Some(cfg) = adapt {
        let step = p.adapt.observe(p.step, &cfg);
        if let Some((paused, reason)) = step.changed {
            crate::fgadapt::say(paused, reason, step.fps.unwrap_or(0.0), &cfg);
        }
    }
    let inputs = take_submitted();
    let held = hold_frames != 0 && !plain && hold::step(hold_frames, inputs.is_some());
    // Why this frame is presented as it is, if it is.
    let aside = |p: &mut Presenting, counter: &AtomicU64| {
        counter.fetch_add(1, Relaxed);
        let why = if std::ptr::eq(counter, &NO_INPUTS) {
            1
        } else if std::ptr::eq(counter, &NO_CAMERA) {
            2
        } else if std::ptr::eq(counter, &STEPPED_ASIDE) {
            3
        } else if std::ptr::eq(counter, &PAUSED_FOR_SPEED) {
            5
        } else if std::ptr::eq(counter, &HELD_AFTER_LOAD) {
            6
        } else if std::ptr::eq(counter, &crate::fgadapt::PAUSED_FRAMES) {
            7
        } else {
            4
        };
        idled(generator, why, own_fsr_on_amd);
        if own_fsr_on_amd {
            crate::fsrcheck::fg_aside(why);
        }
        // V2.7 (`BOGDY_FG_PAUSE_SPEED`): a frame without a known camera
        // breaks the run of positions; a paused one keeps it.
        // (V2.8: nor one the adaptive pause presents as it is.)
        if why != 5 && why != 7 {
            p.speed.forget();
        }
        p.anew = true;
        p.earlier = None;
        // AMD's swap chain presents it as it is, generating nothing before it.
        if amd_path {
            p.pause_fsr_proxy();
        }
        false
    };
    if plain {
        return aside(p, &STEPPED_ASIDE);
    }
    let Some(inputs) = inputs else { return aside(p, &NO_INPUTS) };
    if held {
        return aside(p, &HELD_AFTER_LOAD);
    }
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
    // V2.7, AMD cards (`BOGDY_FG_PAUSE_SPEED` km/h, off by default): while the
    // camera moves faster, frames are presented as they are (`crate::fgpause`).
    if own_fsr_on_amd && let Some(limit) = crate::fgpause::limit() {
        let at = view.to_world[3];
        let step = p.speed.observe([at[0], at[1], at[2]], p.step, limit);
        if let Some(paused) = step.changed {
            say_speed_pause(paused, step.kmh.unwrap_or(0.0), limit);
        }
        if step.paused {
            return aside(p, &PAUSED_FOR_SPEED);
        }
    }
    if adapt.is_some() && p.adapt.paused() {
        return aside(p, &crate::fgadapt::PAUSED_FRAMES);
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
    // (V2.7, measuring only: the wait timed apart, `HITCH_FG_WAIT`.)
    let waited = (amd_path && crate::framecsv::measuring()).then(Instant::now);
    // (V2.7, `BOGDY_FSR_FG_PROXY_HUDLESS`: and the presents whose generation
    // reads our copy of the colour without the interface, before it is written.)
    let finished = if amd_path {
        crate::fsrfg::finish_interface().and_then(|()| {
            if p.proxy_hudless.is_some() { crate::fsrfg_proxy::wait_for_presents() } else { Ok(()) }
        })
    } else {
        Ok(())
    };
    if let Some(waited) = waited {
        crate::host::note_hitch_us(crate::host::HITCH_FG_WAIT, waited.elapsed().as_micros() as u64);
    }
    if let Err(result) = finished {
        give_up(generator, format_args!("AMD's swap chain's presents could not be waited for (FidelityFX {result})"));
        return aside(p, failed);
    }
    // AMD's swap chain has its own pictures for the generated frames.
    let count = if amd_path { 0 } else { each as usize };
    let Some(pictures) = p.pictures_for(size, format, count, over) else {
        give_up(generator, format_args!("no textures for the generated frames"));
        return aside(p, failed);
    };
    let fresh_proxy = amd_path && !p.feature.as_ref().is_some_and(|f| f.made_for == wanted);
    if fresh_proxy {
        // The context before is configured off the swap chain first.
        p.pause_fsr_proxy();
    }
    let reset = p.anew || inputs.reset || p.earlier.is_none() || fresh_proxy;
    let mut feature = p.feature.clone().filter(|f| f.made_for == wanted);
    let mut made = None;
    if feature.is_none() && ahead_for.is_some() && p.feature.is_none() {
        // The context the first present made ahead, if it is for this frame.
        if let Some(ahead) = prewarm::take(&wanted) {
            feature = Some(ahead.clone());
            made = Some(Some(ahead));
        }
    }
    // Why the generation failed, if it did.
    let mut failure: Option<String> = None;
    let swap_chain = p.swap_chain.as_raw();
    let frame_ms = p.step.as_secs_f32() * 1000.0;
    // Only where the interface is no plane of the present and FSR generates.
    // (Never under AMD's swap chain, whose input is the back buffer.)
    // V2.7, AMD (`BOGDY_FSR_FG_PROXY_HUDLESS=1`, opt-in): under AMD's swap chain its
    // generation reads the colour later, from its own thread, so it gets a copy
    // of ours that rests where a shader reads it (`proxy_copy`); never the ring's.
    let proxy_hudless = amd_path && crate::fsrfg_proxy::hudless_wanted();
    let hudless = if over.is_empty() && generator == Generator::Fsr && (!amd_path || proxy_hudless) { hudless } else { None };
    // That copy has the size of the title's picture, the context under AMD's
    // swap chain the window's: with another size it is not handed over.
    let hudless = hudless.filter(|ring| !amd_path || crate::fsrfg::hudless_fits(display, ring));
    let proxy_copy = if amd_path { hudless.as_ref().and_then(|ring| p.proxy_hudless_for(ring)) } else { None };
    let hudless = if amd_path && proxy_copy.is_none() { None } else { hudless };
    // V3.0 (`BOGDY_FG_WORKER`, aggressive level): under AMD's swap chain, the
    // copy here and the rest on `bogdy-fg-worker` ([`fg_worker_wanted`]).
    if amd_path && fg_worker_wanted() {
        // On the title's thread, ahead of its next lists: its picture and
        // planes into ours, our picture left at rest.
        let copied = p.run(host, |list| {
            // SAFETY: as the long recording below: an open list of ours, the
            // title's textures bracketed to a copy's read, ours at rest.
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
                list.ResourceBarrier(&[transition(&pictures.kept, D3D12_RESOURCE_STATE_COPY_DEST, PICTURE_REST)]);
            }
        });
        if shown.rest().is_some() {
            p.retire(Box::new(shown.texture.clone()));
        }
        if !copied {
            give_up(generator, format_args!("a list of ours did not run"));
            return aside(p, failed);
        }
        let hudless_lease = hudless.as_ref().and_then(crate::hudless::hold);
        let copies = inputs.copies.clone();
        let (render, jitter, vectors_scale, planes, fov) =
            (inputs.render, inputs.jitter, inputs.vectors_scale, inputs.planes, inputs.fov);
        let job: FgJob = Box::new(move |p: &mut Presenting, host: &Host| {
            let (mut feature, mut made, mut failure) = (feature, made, None::<String>);
            let swap_chain = p.swap_chain.as_raw();
            let ran = p.run(host, |list| {
                if feature.is_none() {
                    made = Some(make_feature(wanted).map(Arc::new));
                    feature = made.clone().flatten();
                }
                // SAFETY: an open list of ours; our picture at rest (the copy
                // above ran ahead on the same queue), our copies at rest.
                unsafe {
                    list.ResourceBarrier(&[transition(&pictures.kept, PICTURE_REST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)]);
                    if let Some(feature) = &feature {
                        if let (Some(ring), Some(copy)) = (&hudless, &proxy_copy) {
                            list.ResourceBarrier(&[
                                transition(ring, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE),
                                transition(copy, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
                            ]);
                            list.CopyResource(copy, ring);
                            list.ResourceBarrier(&[
                                transition(ring, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
                                transition(copy, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                            ]);
                        }
                        let [right, up, forward, position] = view.axes();
                        let frame = crate::fsrfg::Frame {
                            swap_chain,
                            depth: &copies.depth,
                            vectors: &copies.vectors,
                            picture: &pictures.kept,
                            output: None,
                            // V3.0 C: none under AMD's swap chain (`crate::fgmulti`).
                            extra_outputs: &[],
                            size: display,
                            rect,
                            format,
                            render,
                            jitter,
                            vectors_scale,
                            planes,
                            fov,
                            frame_ms,
                            reset,
                            position,
                            up,
                            right,
                            forward,
                            hudless: proxy_copy.as_ref(),
                        };
                        failure = feature.context.generate(list, &frame).err();
                    }
                    list.ResourceBarrier(&[transition(&pictures.kept, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, PICTURE_REST)]);
                }
            });
            p.retire(Box::new((pictures.clone(), copies, feature.clone(), hudless, hudless_lease)));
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
                give_up(generator, format_args!("a list of ours did not run"));
            }
            if !ran || feature.is_none() || failure.is_some() {
                failed.fetch_add(1, Relaxed);
                if let Some(why) = failure {
                    static SAID: AtomicBool = AtomicBool::new(false);
                    if !SAID.swap(true, Relaxed) {
                        tracing::error!(
                            "{} frame generation: {why}; the frame is presented as it is (said once; counted; bogdy-fg-worker)",
                            generator.name()
                        );
                    }
                    p.failures += 1;
                    if p.failures >= FAILURES_TO_GIVE_UP {
                        give_up(generator, format_args!("{FAILURES_TO_GIVE_UP} generations failed in a row, the last: {why}"));
                    }
                }
                idled(generator, 4, own_fsr_on_amd);
                if own_fsr_on_amd {
                    crate::fsrcheck::fg_aside(4);
                }
                p.speed.forget();
                p.anew = true;
                p.earlier = None;
                // AMD's swap chain generates nothing before it; the title's
                // picture shows from our copy, its planes drawn by us.
                p.pause_fsr_proxy();
                if !p.show_with(host, Shown::Kept, None) {
                    FG_WORKER_LOST.fetch_add(1, Relaxed);
                }
                return;
            }
            p.failures = 0;
            IDLE.store(0, Relaxed);
            EVER_GENERATED.store(true, Relaxed);
            p.anew = false;
            p.earlier = Some(view);
            RESETS.fetch_add(u64::from(reset), Relaxed);
            GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
            if own_fsr_on_amd {
                crate::fsrcheck::generated(each);
                crate::fsrcheck::fg_reset(reset);
            }
            let ui = (!crate::overlay::shown())
                .then(|| crate::fsrfg::PresentUi { planes: pictures.over.clone(), size: window, format });
            PRESENT_CALL_US.set(0);
            let shown_now = p.show_with(host, Shown::Kept, ui);
            crate::host::note_hitch_us(crate::host::HITCH_FG_CALL, PRESENT_CALL_US.take());
            if !shown_now {
                // As the caller would: AMD's swap chain stops, our copy shows.
                p.pause_fsr_proxy();
                p.anew = true;
                p.earlier = None;
                if !p.show_with(host, Shown::Kept, None) {
                    FG_WORKER_LOST.fetch_add(1, Relaxed);
                }
            }
        });
        drop(presenting);
        if fg_worker_started() {
            FG_JOBS.send(job);
        } else {
            let mut presenting = self::held(&PRESENTING);
            if let Some(p) = presenting.as_mut() {
                job(p, host);
            }
        }
        return true;
    }
    // V3.0 C (`crate::fgmulti`, off by default: `None`, the frame goes as always):
    // more than one generated frame, FSR's own or warped by us. (Never under
    // AMD's swap chain, which generates itself: there the frame may be recorded
    // on `bogdy-fg-worker` above, with no extra outputs; on this thread
    // otherwise. The plan below is the same on either road.)
    let multi = if amd_path {
        None
    } else {
        // SAFETY: our fence.
        let completed = unsafe { p.fence.GetCompletedValue() };
        let base_fps = 1.0 / p.interval.as_secs_f64().max(1e-3);
        let interface = !over.is_empty() || hudless.is_some();
        crate::fgmulti::begin(each, base_fps, interface, describe(&inputs.copies.vectors).0.Format, completed, p.sent + 1, Some(&p.fence))
    };
    let plan = multi.as_ref().map_or_else(crate::fgmulti::Plan::standard, |m| m.plan.clone());
    let mut written = 0u32;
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
                if let Some(m) = &multi {
                    m.before_generate(list, &pictures.kept, &pictures.generated, PICTURE_REST);
                }
                if !to_write.is_empty() {
                    list.ResourceBarrier(&to_write);
                }
                // The colour without the interface, read by the configuration
                // (ours, a copy's destination at rest).
                if let Some(hudless) = hudless.as_ref().filter(|_| proxy_copy.is_none()) {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    )]);
                }
                // V2.7, under AMD's swap chain: copied into ours, which rests
                // where a shader reads it, for AMD's generation later.
                if let (Some(ring), Some(copy)) = (&hudless, &proxy_copy) {
                    list.ResourceBarrier(&[
                        transition(ring, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE),
                        transition(copy, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
                    ]);
                    list.CopyResource(copy, ring);
                    list.ResourceBarrier(&[
                        transition(ring, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
                        transition(copy, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                    ]);
                }
                let [right, up, forward, position] = view.axes();
                let frame = crate::fsrfg::Frame {
                    swap_chain,
                    depth: &inputs.copies.depth,
                    vectors: &inputs.copies.vectors,
                    picture: &pictures.kept,
                    output: pictures.generated.get(plan.fsr_slot),
                    extra_outputs: multi.as_ref().map_or(&[][..], |m| m.native_outputs(&pictures.generated)),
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
                    hudless: proxy_copy.as_ref().or(hudless.as_ref()),
                };
                if let Some(m) = &multi {
                    m.stamp(list, 0);
                }
                match feature.context.generate(list, &frame) {
                    Ok(n) => written = n,
                    Err(why) => failure = Some(why),
                }
                if let Some(m) = &multi {
                    m.stamp(list, 1);
                }
                let to_show: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, PICTURE_REST))
                    .collect();
                if !to_show.is_empty() {
                    list.ResourceBarrier(&to_show);
                }
                // V3.0 C: the check of FSR's extra outputs and our warps (the
                // colour without the interface still where a shader reads it).
                if let Some(m) = multi.as_ref().filter(|_| failure.is_none()) {
                    m.after_generate(
                        host,
                        list,
                        &crate::fgmulti::Inputs {
                            kept: &pictures.kept,
                            generated: &pictures.generated,
                            rest: PICTURE_REST,
                            hudless: hudless.as_ref().filter(|_| proxy_copy.is_none()),
                            vectors: &inputs.copies.vectors,
                            vectors_size: inputs.vectors_size,
                            vectors_scale: inputs.vectors_scale,
                        },
                    );
                }
                if let Some(hudless) = hudless.as_ref().filter(|_| proxy_copy.is_none()) {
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
    // (`BOGDY_FSR_HUDLESS`: the copy and its ring lease too, so the ring does
    // not write over it before the list has run.)
    let hudless_lease = hudless.as_ref().and_then(crate::hudless::hold);
    p.retire(Box::new((pictures.clone(), inputs.copies.clone(), feature.clone(), hudless.clone(), hudless_lease)));
    // A picture of the layer's own can be released on the very next present:
    // kept until this list, which has a later, independent fence, has run.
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
    // V3.0 C: what of ours is shown, past 2x (`crate::fgmulti`; none by default).
    let generated_written = if feature.is_none() || failure.is_some() { 0 } else { written };
    let multi_shown = multi.map(|m| crate::fgmulti::finish(m, ran, generated_written));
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
        p.anew = true;
        p.earlier = None;
        p.show(host, Shown::Kept);
        return true;
    }
    p.failures = 0;
    IDLE.store(0, Relaxed);
    EVER_GENERATED.store(true, Relaxed);
    p.anew = false;
    p.earlier = Some(view);
    RESETS.fetch_add(u64::from(reset), Relaxed);
    GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
    if own_fsr_on_amd {
        crate::fsrcheck::generated(each);
        crate::fsrcheck::fg_reset(reset);
    }
    if amd_path {
        // The title's own picture is put into AMD's buffer and presented here,
        // on the thread that configured and prepared the frame, so its
        // callbacks see this frame's inputs; it generates and shows the
        // frame before it, paced by its own thread.
        // With our own panel up (F10, F9) the planes go into the picture first,
        // under the panel: AMD's present callback would draw them over it.
        let ui = (!crate::overlay::shown()).then(|| crate::fsrfg::PresentUi { planes: pictures.over.clone(), size: window, format });
        PRESENT_CALL_US.set(0);
        let shown_now = p.show_with(host, Shown::Kept, ui);
        // V2.7, measuring only: AMD's `Present` call apart (`HITCH_FG_CALL`).
        crate::host::note_hitch_us(crate::host::HITCH_FG_CALL, PRESENT_CALL_US.take());
        if !shown_now {
            return aside(p, failed);
        }
        return true;
    }
    if let Some(multi_shown) = multi_shown {
        return show_multi(presenting, host, now, &multi_shown);
    }
    // The first generated frame now; the others and the title's own at
    // even steps of its frame time.
    let step = p.interval / (each + 1);
    if even_start() {
        // `BOGDY_FG_EVEN_START=1` (ported code: see NOTICE.md): the first generated
        // picture no sooner than three quarters of a step after the last
        // picture queued and no later than a step from now, so a title frame
        // that comes early does not put two pictures back to back.
        let start = p.last_due.map_or(now, |last| (last + step * 3 / 4).clamp(now, now + step));
        for k in 0..each {
            p.waiting.push_back((start + step * k, Shown::Generated(k as usize)));
        }
        p.waiting.push_back((start + step * each, Shown::Kept));
        p.last_due = Some(start + step * each);
        drop(presenting);
        WAITING.notify_one();
        return true;
    }
    let before = p.sent;
    // With `BOGDY_FG_PACE_MADE=1` the steps start when the card has made
    // that picture (`pacer`), not at the CPU's now.
    p.pace_anchor = pace_from_made().then_some((before + 1, now));
    p.show(host, Shown::Generated(0));
    if p.sent == before {
        p.pace_anchor = None;
    }
    for k in 1..each {
        p.waiting.push_back((now + step * k, Shown::Generated(k as usize)));
    }
    p.waiting.push_back((now + step * each, Shown::Kept));
    drop(presenting);
    WAITING.notify_one();
    true
}

/// V3.0 C (`crate::fgmulti`): as the end of [`present`], for the generated
/// pictures `shown` (time order: time as a fraction of the title's frame,
/// slot): the first now, the others and the title's own at their times.
fn show_multi(mut presenting: MutexGuard<'_, Option<Presenting>>, host: &Host, now: Instant, shown: &[(u32, u32, usize)]) -> bool {
    let Some(p) = presenting.as_mut() else { return false };
    let (step, at, kept) = crate::fgmulti::timeline(p.interval, shown);
    let Some(&(_, first)) = at.first() else {
        p.show(host, Shown::Kept);
        return true;
    };
    if even_start() {
        // `BOGDY_FG_EVEN_START=1`, as in [`present`], with the first picture's step.
        let start = p.last_due.map_or(now, |last| (last + step * 3 / 4).clamp(now, now + step));
        for &(offset, slot) in &at {
            p.waiting.push_back((start + offset, Shown::Generated(slot)));
        }
        p.waiting.push_back((start + kept, Shown::Kept));
        p.last_due = Some(start + kept);
        drop(presenting);
        WAITING.notify_one();
        return true;
    }
    let before = p.sent;
    p.pace_anchor = pace_from_made().then_some((before + 1, now));
    p.show(host, Shown::Generated(first));
    if p.sent == before {
        p.pace_anchor = None;
    }
    for &(offset, slot) in &at[1..] {
        p.waiting.push_back((now + offset, Shown::Generated(slot)));
    }
    p.waiting.push_back((now + kept, Shown::Kept));
    drop(presenting);
    WAITING.notify_one();
    true
}

/// The swap chain's buffers are about to be made again: nothing of ours
/// waits to be shown, and no list of ours that names a buffer still runs.
pub(crate) fn before_resize() {
    // V3.0 (`BOGDY_FG_WORKER`): no job of the worker still presents into the old buffers.
    fg_settle();
    let mut presenting = held(&PRESENTING);
    let Some(p) = presenting.as_mut() else { return };
    DROPPED.fetch_add(p.waiting.len() as u64, Relaxed);
    p.waiting.clear();
    p.pace_anchor = None;
    p.pause_fsr_proxy();
    p.anew = true;
    p.earlier = None;
    p.wait();
}

/// What AMD's swap chain showed (its present callback, `generated` or the
/// title's own), for the same 5 s "frame generation shown" line as ours.
/// (The time is when AMD's thread records the picture, ahead of its paced
/// Present by about the same amount each time.)
pub(crate) fn amd_shown(generated: bool) {
    // The host counts the original Present once. The AMD proxy inserts
    // generated pictures internally, without another host Present.
    if generated {
        crate::overlay::perf::presented_more(1);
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
/// the first generated one (`BOGDY_FG_PACE_MADE=1`) or at the title's
/// present (default). Off by default: measured elsewhere with FSR FG 2x on
/// an RX 7900 XTX, waiting for it held the title at ~43 fps where without
/// it the title ran at its 60 fps cap with 120 even pictures a second.
fn pace_from_made() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("BOGDY_FG_PACE_MADE").is_some_and(|v| v.trim() == "1"))
}

/// Whether a late pacer shows only the newest due generated picture
/// (`BOGDY_FG_TAKE_DUE=1`; off by default: every picture shown, as before).
fn even_start() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("BOGDY_FG_EVEN_START").is_some_and(|v| v.trim() == "1"))
}

fn take_due_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("BOGDY_FG_TAKE_DUE").is_some_and(|v| v.trim() == "1"))
}

/// Whether the 5 s "frame generation shown" line is written
/// (`BOGDY_FG_SHOWN_METER=0` turns it off).
fn shown_meter_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| bogdy_core::switches::var("BOGDY_FG_SHOWN_METER").is_none_or(|v| v.trim() != "0"))
}

/// A late pacer cannot show pictures at deadlines already passed: the
/// newest one due, never skipping the title's own; with how many were left out.
fn take_due(waiting: &mut VecDeque<(Instant, Shown)>, now: Instant) -> Option<(Shown, u64)> {
    let mut skipped = 0;
    while let Some(&(at, shown)) = waiting.front() {
        if at > now {
            break;
        }
        waiting.pop_front();
        if shown == Shown::Kept || waiting.front().is_none_or(|&(next, _)| next > now) {
            return Some((shown, skipped));
        }
        skipped += 1;
    }
    None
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
        Some(format!(
            "frame generation shown: {shown:.1} pictures/s ({g} generated, {k} the title's, {} late and left out); \
             between shown pictures median {median:.1} ms, 95th percentile {p95:.1}, 99th {p99:.1}, longest {longest:.1}; \
             median into a generated one {gen_median:.1} ms, into the title's {kept_median:.1} ms{made}",
            self.skipped
        ))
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
        // The rule as it stands; in a run `dlss` is always false (AMD only),
        // so every case below with it false is what a player gets.
        // Auto: DLSS where it can, else FSR.
        assert_eq!(pick(0, true, true, false), Dlss);
        assert_eq!(pick(0, false, true, false), Fsr);
        assert_eq!(pick(1, true, true, false), Dlss);
        assert_eq!(pick(1, false, true, false), Fsr);
        assert_eq!(pick(2, true, true, false), Fsr);
        assert_eq!(pick(2, true, false, false), Dlss);
        // XeSS named but not presenting yet.
        assert_eq!(pick(3, false, true, false), Fsr);
        assert_eq!(pick(3, true, true, false), Dlss);
        // XeSS's swap chain failed: FSR.
        assert_eq!(pick(3, true, true, true), Fsr);
        assert_eq!(pick(0, true, false, true), Fsr);
        // Neither: the named one says why.
        assert_eq!(pick(1, false, false, false), Dlss);
        assert_eq!(pick(2, false, false, false), Fsr);
    }

    #[test]
    fn should_skip_only_superseded_generated_pictures_when_late() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let batch = || VecDeque::from([(at(8), Shown::Generated(1)), (at(16), Shown::Generated(2)), (at(24), Shown::Kept)]);
        let mut q = batch();
        assert!(take_due(&mut q, at(7)).is_none());
        for (ms, want) in [(8, Shown::Generated(1)), (16, Shown::Generated(2)), (24, Shown::Kept)] {
            assert!(take_due(&mut q, at(ms)) == Some((want, 0)));
        }
        let mut q = batch();
        assert!(take_due(&mut q, at(17)) == Some((Shown::Generated(2), 1)));
        assert!(take_due(&mut q, at(24)) == Some((Shown::Kept, 0)));
        let mut q = batch();
        assert!(take_due(&mut q, at(40)) == Some((Shown::Kept, 2)));
        assert!(q.is_empty());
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
}

/// V3.1 C (Bogdy only): the last stretch before a picture's time the pacer
/// waits out itself instead of on the 1 ms timer.
const PRECISE_WAKE: Duration = Duration::from_micros(1500);

/// The thread that shows the pictures that wait, each at its time.
fn pacer() {
    crate::host::frame_thread();
    let Some(host) = crate::host::host() else { return };
    let mut presenting = held(&PRESENTING);
    loop {
        // `BOGDY_FG_PACE_MADE=1`: the steps start when the card has made the
        // first generated picture, at most [`anchor_wait_cap`] late.
        if let Some(p) = presenting.as_mut()
            && let Some((value, start)) = p.pace_anchor
        {
            // SAFETY: our live fence, while PRESENTING is held.
            let made = unsafe { p.fence.GetCompletedValue() } >= value;
            let took = start.elapsed();
            let each = (p.waiting.len() as u32).max(generated_each()).max(1);
            let most = anchor_wait_cap(p.interval, each);
            if made || took >= most {
                p.pace_anchor = None;
                p.meter.anchored(made, start, took);
                let shift = took.min(most);
                for (at, _) in p.waiting.iter_mut() {
                    *at += shift;
                }
            } else {
                presenting =
                    WAITING.wait_timeout(presenting, Duration::from_micros(500)).unwrap_or_else(|e| e.into_inner()).0;
                continue;
            }
        }
        let due = presenting.as_ref().and_then(|p| p.waiting.front().map(|(at, _)| *at));
        presenting = match due {
            None => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                let now = Instant::now();
                if at > now && bogdy_runs() && at - now <= PRECISE_WAKE {
                    // V3.1 C (Bogdy only): the condition variable wakes on the
                    // 1 ms timer, often past the 3x/4x pictures' short steps
                    // (the "late" counts): the last stretch is waited out here,
                    // without the lock, yielding the core.
                    drop(presenting);
                    while Instant::now() < at {
                        std::thread::yield_now();
                    }
                    held(&PRESENTING)
                } else if at > now && bogdy_runs() {
                    WAITING.wait_timeout(presenting, at - now - PRECISE_WAKE).unwrap_or_else(|e| e.into_inner()).0
                } else if at > now {
                    WAITING.wait_timeout(presenting, at - now).unwrap_or_else(|e| e.into_inner()).0
                } else {
                    let next = presenting.as_mut().and_then(|p| {
                        if take_due_on() {
                            take_due(&mut p.waiting, now)
                        } else {
                            p.waiting.pop_front().map(|(_, shown)| (shown, 0))
                        }
                    });
                    if let Some(p) = presenting.as_mut()
                        && let Some((shown, skipped)) = next
                    {
                        if skipped != 0 {
                            DROPPED.fetch_add(skipped, Relaxed);
                        }
                        p.meter.skipped += skipped;
                        // V3.0 C (`crate::fgmulti`, off by default): how late past its time.
                        let slot = match shown {
                            Shown::Generated(k) => Some(k),
                            Shown::Kept => None,
                        };
                        crate::fgmulti::note_shown(slot, now.saturating_duration_since(at));
                        let _zone = bogdy_tracy::zone!("frame generation: show a waiting picture");
                        let started = Instant::now();
                        p.show(host, shown);
                        crate::fgmulti::note_present(slot, started.elapsed());
                    }
                    presenting
                }
            }
        };
    }
}

/// The report's line (diagnostics builds): what was counted since the last;
/// none for a stretch it was off all through.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let seconds = held(&LAST).replace(Instant::now()).map_or(0.0, |last| last.elapsed().as_secs_f64());
    if generated_each() == 0 && TITLE_FRAMES.load(Relaxed) == 0 {
        return;
    }
    let take = |v: &AtomicU64| v.swap(0, Relaxed) as f64;
    let per_second = |v: f64| if seconds > 0.0 { v / seconds } else { 0.0 };
    if fg_worker_wanted() {
        // V3.0 (`BOGDY_FG_WORKER`): what the worker took off the title's thread, and what that cost it.
        tracing::info!(
            "frame generation: bogdy-fg-worker ran {:.2} jobs a frame; the title's presents waited {:.3} ms a frame \
             for it; {} frames it could not show (BOGDY_FG_WORKER)",
            take(&FG_JOBS_RUN) / frames.max(1.0),
            take(&FG_SETTLE_US) / 1e3 / frames.max(1.0),
            FG_WORKER_LOST.swap(0, Relaxed)
        );
    }
    let [dlss, fsr] = [Generator::Dlss, Generator::Fsr].map(|g| g.index());
    let (presented, title) = (take(&PRESENTED), take(&TITLE_FRAMES));
    tracing::debug!(
        "  frame generation {}: per second {:.1} frames generated by DLSS and {:.1} by FSR, {:.1} presented by \
         it, {:.1} of the title's frames; per frame of the title {:.2} input copies, {:.2} presented as they are \
         for no submitted dispatch, {:.2} for no camera, {:.2} read back at once, {:.2} failed with DLSS and \
         {:.2} with FSR (generation, feature or list), {:.2} paused for camera speed, {:.2} paused by the adaptive range ({} changes since the start), {:.2} resets, {:.2} of its own \
         pictures shown late (the \
         next frame was there), {:.2} generated pictures let go; {} inputs of lists never submitted; since the \
         start {} FSR contexts made, {} input copy pairs ({} let go)",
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
        take(&PAUSED_FOR_SPEED) / frames,
        take(&crate::fgadapt::PAUSED_FRAMES) / frames,
        crate::fgadapt::TRANSITIONS.load(Relaxed),
        take(&RESETS) / frames,
        take(&LATE) / frames,
        take(&DROPPED) / frames,
        UNSUBMITTED.swap(0, Relaxed),
        FEATURES.load(Relaxed),
        COPIES_MADE.load(Relaxed),
        COPIES_TRIMMED.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::{Arc, COPY_SLOTS, CopySlot, copy_slot, trim_idle};

    #[test]
    fn should_trim_only_idle_slots_past_the_kept_ones() {
        // (value = last use, ms)
        let mut pool: Vec<Arc<u64>> = [0u64, 0, 0, 0, 0, 0, 9_000].into_iter().map(Arc::new).collect();
        let busy = pool[5].clone();
        let gone = trim_idle(&mut pool, |v| *v, 10_000, 4, 10_000);
        // Slot 5 is held and slot 6 was used 1 s ago: of the idle old ones, 4 stay in all.
        assert_eq!(gone.len(), 3);
        assert_eq!(pool.len(), 4);
        assert!(pool.iter().any(|a| Arc::ptr_eq(a, &busy)));
        // Nothing kept with generation off: all idle old slots go, the held one stays.
        let gone = trim_idle(&mut pool, |v| *v, 30_000, 0, 10_000);
        assert_eq!(pool.len(), 1);
        assert_eq!(gone.len(), 3);
        drop(busy);
    }

    #[test]
    fn should_tell_the_start_screen_from_a_world_without_upscaler_dispatches() {
        use super::idle_is_start;
        // No dispatch and nothing generated yet: the start screen (information).
        assert!(idle_is_start(1, false));
        // After generating once, a run without dispatches is a real gap (warning).
        assert!(!idle_is_start(1, true));
        // Other reasons are never the start.
        for why in [2, 3, 4, 5, 7] {
            assert!(!idle_is_start(why, false));
        }
    }

    #[test]
    fn should_make_a_context_ahead_for_the_pictures_the_frame_will_want() {
        use super::ahead_pictures;
        let (window, size) = ([2560, 1410], [2560, 1440]);
        // AMD's swap chain: the window's pictures, on any card (as before).
        assert_eq!(ahead_pictures(true, false, window, size), Some(window));
        assert_eq!(ahead_pictures(true, true, window, size), Some(window));
        // The layer's own FSR generation on AMD: the title's picture size.
        assert_eq!(ahead_pictures(false, true, window, size), Some(size));
        // Anything else (another card, or not FSR): none.
        assert_eq!(ahead_pictures(false, false, window, size), None);
    }

    #[test]
    fn unavailable_status_says_why_as_it_is() {
        for why in ["FSR: missing", "DLSS: VIctory Bogdy is AMD only; FSR: missing"] {
            assert_eq!(super::unavailable_status(why), format!("Not there: {why}."));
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
}

#[cfg(test)]
#[test]
fn amd_proxy_counts_only_extra_pictures_on_top_of_host_presents() {
    use crate::overlay::perf;
    let before = perf::test_presents();
    for generated in [false, true, true, false] {
        perf::presented();
        amd_shown(false);
        if generated {
            amd_shown(true);
        }
    }
    assert_eq!(perf::test_presents() - before, 6);
}

#[cfg(test)]
mod bogdy_generator_tests {
    use super::*;

    #[test]
    fn should_leave_the_other_generators_picked_as_before_when_bogdy_is_added() {
        // FSR, XeSS, DLSS and the default pick as in V3.0 on an AMD card.
        for asked in [0, 1, 2, 3] {
            assert_eq!(pick(asked, false, true, false), Generator::Fsr);
            assert_eq!(pick(asked, false, true, true), Generator::Fsr);
        }
        assert_eq!(pick(1, true, true, false), Generator::Dlss);
        assert_eq!(pick(2, true, true, false), Generator::Fsr);
        assert_eq!(pick(0, true, true, false), Generator::Dlss);
        // Bogdy generates by FSR (its frame in the middle, plus the engine's).
        assert_eq!(pick(4, false, true, false), Generator::Fsr);
    }

    #[test]
    fn should_mark_bogdy_chosen_only_for_its_own_value() {
        for (which, bogdy) in [(None, false), (Some(1), false), (Some(2), false), (Some(3), false), (Some(4), true), (Some(9), false)] {
            ask_generator(which);
            assert_eq!(bogdy_core::fgmulti::bogdy_chosen(), bogdy, "{which:?}");
        }
        ask_generator(Some(4));
        assert_eq!(asked_xess_multiplier(), 0, "Bogdy never asks for XeSS's swap chain");
        ask_generator(None);
        assert!(!bogdy_core::fgmulti::bogdy_chosen());
    }
}