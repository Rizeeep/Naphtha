// Player model rendering patch. Modified from the upstream sources, December 2026 (GPL-3.0-or-later).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

pub(crate) const FORMATS: [i32; 6] = [29, 28, 28, 28, 34, 28];
pub(crate) const DEPTH_FORMAT: i32 = 20;
pub(crate) const VIEW_WORDS: usize = 52;
pub(crate) const TRIES: u16 = 1000;

const STALE: Duration = Duration::from_secs(2);
const FAR: f32 = 300.0;
pub const MANY: usize = 6;
static BESIDE: AtomicU64 = AtomicU64::new(0);
const FOUND_WITH: Size = Size { arm: 0.443, across: 0.2175, palm: 0.0518 };
const CLEAR: f32 = 0.30;
const OPEN: f32 = 0.32;
const NARROW: f32 = 0.35;
const WIDEST: f32 = 0.38;
const SLEEVE: [f32; 2] = [0.045, 0.032];
const PUSH: f32 = 4.0;
const CLOSER: f32 = 0.245;
const LONGER: f32 = 1.15;
const LONGER_INSIDE: f32 = 1.6;
const ASTRAY: f32 = 0.6;
const DROP: f32 = 0.08;
const GENTLY: f32 = 0.012;
const STRAIGHT: f32 = 0.998;
const SLOWS: f32 = 0.02;
const STEP: f32 = 0.35;
const BACK: f32 = 0.012;
const DEPTHS: [Option<[f32; 2]>; 3] = [None, Some([0.5, 1.0]), Some([0.9, 1.0])];
const LINING: f32 = 0.002;
const STENCIL: u32 = 0;
const STENCIL_PED: u32 = 65;
const LIGHTS: [(u32, f32); 3] = [(STENCIL, 1.0), (STENCIL_PED, 1.3), (64, 1.3)];
static LIGHT: AtomicU32 = AtomicU32::new(1);
static SHADOW: AtomicBool = AtomicBool::new(true);

pub fn light(shadow: bool, which: u32) {
    SHADOW.store(shadow, Relaxed);
    LIGHT.store(which.min(LIGHTS.len() as u32 - 1), Relaxed);
}

const ROUGHEN: [f32; 3] = [0.0, std::f32::consts::FRAC_1_PI / 2.0, std::f32::consts::FRAC_1_PI];
const MARGIN: [f32; 3] = [0.5, 0.61, 0.69];
const SKIN: [f32; 3] = [0.0, 0.62, 1.0];
const SOFT: [f32; 4] = [0.0, 1.0, 2.0, 3.0];
const VIVID: [f32; 3] = [1.0, 1.25, 1.55];
const RIM: [f32; 3] = [0.0, 0.5, 1.2];
const ROUND: [f32; 3] = [0.0, 0.03, 0.08];
static SUNLIT: Mutex<Option<([f32; 3], Instant)>> = Mutex::new(None);

fn sunlit() -> [f32; 3] {
    held(&SUNLIT).map_or([0.0; 3], |(up, when)| {
        let much = (3.0 - when.elapsed().as_secs_f32()).clamp(0.0, 1.0);
        up.map(|v| v * much)
    })
}
const TRIALS: [u32; 9] =
    [ROUGHEN.len() as u32, MARGIN.len() as u32, 2, 2, SKIN.len() as u32, SOFT.len() as u32, VIVID.len() as u32, RIM.len() as u32, 2];
static TRIED: [AtomicU32; 9] = [
    AtomicU32::new(0),
    AtomicU32::new(1),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(2),
    AtomicU32::new(1),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(1),
];

pub fn trial(which: i32, value: i32) -> i32 {
    let Some((tried, many)) = usize::try_from(which).ok().and_then(|i| Some((TRIED.get(i)?, *TRIALS.get(i)?))) else { return -1 };
    if let Ok(value) = u32::try_from(value)
        && value < many
        && tried.swap(value, Relaxed) != value
    {
        tracing::info!(which, value, frame = crate::queue::presented(), "dibujo propio: tried");
    }
    tried.load(Relaxed) as i32
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Tried {
    roughen: f32,
    margin: f32,
    once: bool,
    listed: bool,
    skin: f32,
    soft: f32,
    vivid: f32,
    rim: f32,
    clean: bool,
}

fn tried() -> Tried {
    let [roughen, margin, once, unlisted, skin, soft, vivid, rim, clean] = [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|i: usize| TRIED[i].load(Relaxed) as usize);
    Tried {
        roughen: ROUGHEN[(roughen % ROUGHEN.len()).max(usize::from(soft != 0))],
        margin: MARGIN[margin % MARGIN.len()],
        once: once != 0,
        listed: unlisted == 0,
        skin: SKIN[skin % SKIN.len()],
        soft: SOFT[soft % SOFT.len()],
        vivid: VIVID[vivid % VIVID.len()],
        rim: RIM[rim % RIM.len()],
        clean: clean != 0 && crate::grano::wanted(),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct DrawnInto {
    pub targets: [usize; 6],
    pub size: [u32; 2],
    pub frame: u64,
}
static DRAWN_INTO: Mutex<Option<DrawnInto>> = Mutex::new(None);

pub(crate) fn drawn_into(render: [u32; 2]) -> Option<DrawnInto> {
    if !on() || !tried().clean {
        return None;
    }
    let into = *held(&DRAWN_INTO);
    into.filter(|into| fresh_into(into, render, crate::queue::presented() + 1))
}

fn fresh_into(into: &DrawnInto, render: [u32; 2], now: u64) -> bool {
    into.size == render && (now.saturating_sub(4)..=now).contains(&into.frame)
}

fn note_into(eye: Eye, size: [u32; 2], targets: &[usize]) {
    if !tried().clean || !SHOTS.iter().any(|s| held(s).0.iter().any(|s| s.eye == eye)) {
        return;
    }
    if let Ok(targets) = targets.try_into() {
        *held(&DRAWN_INTO) = Some(DrawnInto { targets, size, frame: crate::queue::presented() + 1 });
    }
}

fn tried_for(who: usize) -> Tried {
    let all = tried();
    if PLAIN.get(who).is_some_and(|p| p.load(Relaxed)) { Tried { roughen: 0.0, skin: 0.0, soft: 0.0, vivid: 1.0, rim: 0.0, ..all } } else { all }
}

static PASS: AtomicBool = AtomicBool::new(true);
pub(crate) const REACH: [f32; 2] = [0.6, 1.6];
static FOUND: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

pub fn rays(pass_player: bool) {
    PASS.store(pass_player, Relaxed);
    tracing::info!(pass_player, "dibujo propio: the title's rays");
}

fn stood_for(who: usize) -> Option<[[f32; 3]; 2]> {
    if !on() {
        return None;
    }
    let at = {
        let ticks = held(&TICKS[who]);
        let p = ticks.last().filter(|p| p.beside == [0.0; 2] && p.pose.is_some() && p.told.elapsed() < STALE)?;
        p.at
    };
    made(who)?;
    let (eye, _) = held(&EYE[who]).filter(|(_, when)| when.elapsed() < STALE)?;
    Some([at, less([0.0; 3], eye)])
}

fn theirs(place: [f32; 3], at: [f32; 3]) -> bool {
    let off = less(place, at);
    place != [0.0; 3] && off[0] * off[0] + off[1] * off[1] < REACH[0] * REACH[0] && off[2].abs() < REACH[1]
}

pub(crate) fn left_out() -> [[f32; 4]; MANY] {
    let found = [FOUND[0].load(Relaxed), FOUND[1].load(Relaxed)];
    if !PASS.load(Relaxed) || found[0].max(found[1]) < 2 {
        return [[0.0; 4]; MANY];
    }
    std::array::from_fn(|who| {
        stood_for(who).map_or([0.0; 4], |at| {
            let at = at[usize::from(found[1] > found[0])];
            [at[0], at[1], at[2], REACH[0]]
        })
    })
}

pub(crate) fn look_rays(count: u32, read: impl FnOnce(&mut [[u32; 16]]) -> bool) {
    static LOOKS: Mutex<(Option<Instant>, u32, u32)> = Mutex::new((None, 0, 0));
    if count == 0 || !on() {
        return;
    }
    let Some(at) = (0..MANY).find_map(stood_for) else { return };
    let look = {
        let mut looks = held(&LOOKS);
        if looks.0.is_none_or(|w| w.elapsed().as_millis() > 1000) {
            if looks.2 >= 20 {
                return;
            }
            *looks = (Some(Instant::now()), 0, looks.2 + 1);
        }
        looks.1 += 1;
        if looks.1 > 4 {
            return;
        }
        looks.2
    };
    let mut all = vec![[0u32; 16]; count.min(1 << 16) as usize];
    if !read(&mut all) {
        tracing::info!(look, count, "dibujo propio: a top level's instances cannot be read");
        return;
    }
    let place = |d: &[u32; 16]| [f32::from_bits(d[3]), f32::from_bits(d[7]), f32::from_bits(d[11])];
    let near: [Vec<&[u32; 16]>; 2] = at.map(|at| all.iter().filter(|d| theirs(place(d), at)).collect());
    let nearest = at.map(|at| all.iter().map(|d| apart(place(d), at)).fold(f32::MAX, f32::min));
    if !near[0].is_empty() {
        FOUND[0].fetch_add(1, Relaxed);
    } else if !near[1].is_empty() {
        FOUND[1].fetch_add(1, Relaxed);
    }
    let unplaced = all.iter().filter(|d| place(d) == [0.0; 3]).count();
    tracing::info!(look, count, at = ?at, world = near[0].len(), camera = near[1].len(), ?nearest, unplaced, "dibujo propio: a top level's instances");
    for (from, near) in near.iter().enumerate() {
        for d in near.iter().take(8) {
            tracing::info!(
                look,
                from,
                off = ?less(place(d), at[from]),
                turn = ?[d[0], d[1], d[2]].map(f32::from_bits),
                mask = format_args!("{:#x}", d[12] >> 24),
                id = d[12] & 0xFF_FFFF,
                flags = format_args!("{:#x}", d[13] >> 24),
                bottom = format_args!("{:#x}", u64::from(d[15]) << 32 | u64::from(d[14])),
                "dibujo propio: an instance at the player's place"
            );
        }
    }
}
const BONES: usize = 256;
type Face = [f32; GESTURES];
const FACE_ROWS: usize = 2;
const GESTURES: usize = FACE_ROWS * 12;
const CLOSE: usize = 0;
const VOWELS: [usize; 6] = [1, 2, 3, 4, 5, 6];
const BROWS: usize = 8;
const STERN: usize = 9;
const LOOK: [usize; 2] = [12, 13];
const SLOTS: u32 = 256;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = setting("PROPIO").is_some_and(|v| v.trim() == "1");
        if on {
            tracing::info!("dibujo propio: on, waiting for the material pass and the player's position");
        }
        on
    })
}

#[derive(Clone)]
struct Place {
    who: usize,
    at: [f32; 3],
    heading: f32,
    beside: [f32; 2],
    pose: Option<Arc<[[f32; 7]]>>,
    hold: f32,
    hands: f32,
    back: f32,
    goes: f32,
    face: Face,
    arm: u32,
    tick: u64,
    told: Instant,
}

static TICKS: [Mutex<Vec<Place>>; MANY] = [const { Mutex::new(Vec::new()) }; MANY];
const KEPT: usize = 16;

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn bones() -> Vec<u32> {
    if !on() {
        return Vec::new();
    }
    (0..MANY).find_map(made).map_or_else(Vec::new, |m| m.rig.ids.clone())
}

pub fn place(who: usize, x: f32, y: f32, z: f32, heading: f32, pose: &[[f32; 7]]) -> bool {
    if !on() || who >= MANY || ![x, y, z, heading].iter().all(|v| v.is_finite()) {
        return false;
    }
    static SAID: [AtomicBool; MANY] = [const { AtomicBool::new(false) }; MANY];
    if !SAID[who].swap(true, Relaxed) {
        tracing::info!(who, x, y, z, heading, "dibujo propio: first position from the addon");
    }
    let pose = whole(pose, [x, y, z]).then(|| Arc::from(pose));
    static POSED: [AtomicU32; MANY] = [const { AtomicU32::new(2) }; MANY];
    let posed = u32::from(pose.is_some());
    if POSED[who].swap(posed, Relaxed) != posed {
        static TOLD: AtomicU32 = AtomicU32::new(0);
        if TOLD.fetch_add(1, Relaxed) < 40 {
            tracing::info!(who, posed, "dibujo propio: the player's pose");
        }
    }
    tidy();
    let inside = who == 0 && pose.as_deref().and_then(|pose| outside(pose, [x, y, z])) == Some(false);
    let mut ticks = held(&TICKS[who]);
    let tick = ticks.last().map_or(1, |p| p.tick + 1);
    if ticks.len() >= KEPT {
        ticks.remove(0);
    }
    let beside = if who == 0 { BESIDE.load(Relaxed) } else { 0 };
    let beside = [f32::from_bits(beside as u32), f32::from_bits((beside >> 32) as u32)];
    let (held_now, was) = (who == 0 && HOLD.load(Relaxed), ticks.last().map_or(0.0, |p| p.hold));
    let hold = if held_now { (was + 0.2).min(1.0) } else { (was - 0.2).max(0.0) };
    let was = ticks.last().map_or(0.0, |p| p.back);
    let to = if inside { BACK } else { 0.0 };
    if who == 0 {
        INSIDE.store(inside, Relaxed);
        let looks = if tick % 16 == 0 && hold >= 1.0 { &LOOKS[usize::from(!inside)] } else { &LOOKS[2] };
        let looks_now = looks.fetch_update(Relaxed, Relaxed, |left: u32| left.checked_sub(1)).is_ok();
        if looks_now {
            ORDER.store(0, Relaxed);
            *held(&WATCHED) = Some(Instant::now());
        }
        WATCH.store(if looks_now { 1 + u32::from(!inside) } else { 0 }, Relaxed);
    }
    let back = was + (to - was).clamp(-0.008, 0.008);
    let goes = ticks.last().map_or(0.0, |p| going(p, [x, y, z], p.told.elapsed().as_secs_f32()));
    let t = clock() + 1000.0 * who as f64;
    let open = held(&MOUTH[who]).step(t);
    let face = faces(t, hold, open);
    let face = if who == 0 { held(&WORN).over(face, open, hold) } else { face };
    let arm = if who == 0 { ARM.load(Relaxed) } else { 0 };
    ticks.push(Place { who, at: [x, y, z], heading, beside, pose: pose.clone(), hold, hands: 1.0, back, goes, face, arm, tick, told: Instant::now() });
    drop(ticks);
    diary(who, "tick", tick, [x, y, z], pose.as_deref(), 0);
    true
}

fn going(was: &Place, at: [f32; 3], dt: f32) -> f32 {
    if dt > 0.4 {
        return was.goes;
    }
    let dt = dt.max(0.001);
    let pace = (at[0] - was.at[0]).hypot(at[1] - was.at[1]) / dt;
    let to = if pace > 60.0 { was.goes } else { ((pace - 0.2) / 0.8).clamp(0.0, 1.0) };
    was.goes + (to - was.goes) * (dt / 0.2).min(1.0)
}

fn clock() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

struct Mouth {
    jaw: Option<f32>,
    speaks: bool,
    shut: f32,
    spoke: f32,
    voice: f32,
    open: f32,
    at: f64,
}
static MOUTH: [Mutex<Mouth>; MANY] = [const { Mutex::new(Mouth { jaw: None, speaks: false, shut: f32::MAX, spoke: 0.0, voice: 0.0, open: 0.0, at: 0.0 }) }; MANY];

impl Mouth {
    fn step(&mut self, t: f64) -> f32 {
        let dt = (t - self.at).clamp(0.0, 0.2) as f32;
        self.at = t;
        let mut to = 0.0;
        if let Some(jaw) = self.jaw {
            self.shut = jaw.min(self.shut + 0.02 * dt);
            self.voice = if self.speaks { 0.35 } else { (self.voice - dt).max(0.0) };
            let (least, all) = if self.voice > 0.0 { (0.025, 0.1) } else { (0.12, 0.1) };
            to = ((jaw - self.shut - least) / all).clamp(0.0, 1.0);
        } else {
            self.shut = f32::MAX;
        }
        self.spoke = (self.spoke - dt).max(to);
        if self.speaks && self.spoke < 0.35 {
            to = to.max(babble(t));
        }
        self.open += (to - self.open).clamp(-14.0 * dt, 14.0 * dt);
        self.open
    }
}

pub fn mouth(who: usize, jaw: Option<f32>, speaks: bool) {
    let Some(mouth) = MOUTH.get(who) else { return };
    let mut mouth = held(mouth);
    mouth.jaw = jaw.filter(|v| v.is_finite());
    mouth.speaks = speaks;
}

const GIVEN_ROOM: usize = 14;
const BLINKS: u32 = 1;
const SINGS: u32 = 2;
const PHRASE: u32 = 4;
const SMILE: usize = 7;
const LOWER: usize = 10;

struct Given {
    face: [f32; GIVEN_ROOM],
    much: f32,
    what: u32,
    said: f32,
    at: Option<Instant>,
}
static WORN: Mutex<Given> = Mutex::new(Given { face: [0.0; GIVEN_ROOM], much: 0.0, what: BLINKS, said: 0.0, at: None });

impl Given {
    fn over(&self, mut face: Face, open: f32, hold: f32) -> Face {
        let Some(at) = self.at else { return face };
        let late = at.elapsed().as_secs_f32();
        let much = self.much * (1.0 - hold) * (1.0 - (late - 0.3) / 0.3).clamp(0.0, 1.0);
        if much <= 0.0 {
            return face;
        }
        let given = |g: usize| self.face[g] * much;
        let blink = face[CLOSE] * if self.what & BLINKS != 0 { 1.0 - given(CLOSE) } else { 1.0 - much };
        face[CLOSE] = (given(CLOSE) + blink).min(1.0);
        for look in LOOK {
            face[look] *= 1.0 - given(CLOSE);
        }
        let talk = if self.what & SINGS != 0 { 0.0 } else { (2.0 * open).min(1.0) };
        let talk = talk + (1.0 - talk) * self.said;
        for vowel in VOWELS {
            face[vowel] = face[vowel] * (1.0 - much * (1.0 - talk)) + given(vowel) * (1.0 - talk);
        }
        face[SMILE] = face[SMILE] * (1.0 - much) + given(SMILE) * (1.0 - 0.7 * talk);
        for other in SMILE + 1..LOOK[0] {
            face[other] = face[other] * (1.0 - much) + given(other);
        }
        face[LOWER] = face[LOWER].min(1.0 - 0.7 * face[CLOSE]);
        face
    }
}

pub fn face(weights: &[f32], much: f32, what: u32) {
    let mut given = held(&WORN);
    let good = weights.len() == GIVEN_ROOM && much.is_finite() && weights.iter().all(|w| w.is_finite());
    given.much = if good { much.clamp(0.0, 1.0) } else { 0.0 };
    if good {
        for (to, from) in given.face.iter_mut().zip(weights) {
            *to = from.clamp(0.0, 1.0);
        }
    }
    given.what = what;
    given.said = (given.said + if what & PHRASE != 0 { 0.25 } else { -0.25 }).clamp(0.0, 1.0);
    given.at = Some(Instant::now());
}

fn chance(n: f64, of: u64) -> f32 {
    let mut x = (n as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ of.wrapping_mul(0xD1B5_4A32_D192_ED03);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

fn babble(t: f64) -> f32 {
    let (syllable, along) = ((t / 0.19).floor(), (t / 0.19).fract() as f32);
    if chance((t / 0.95).floor(), 1) < 0.2 {
        return 0.0;
    }
    (0.3 + 0.7 * chance(syllable, 2)) * (along * std::f32::consts::PI).sin()
}

fn faces(t: f64, hold: f32, open: f32) -> Face {
    let mut face = [0.0; GESTURES];
    const EVERY: f64 = 3.6;
    let n = (t / EVERY).floor();
    let since = (t - (n + 0.7 * f64::from(chance(n, 3))) * EVERY) as f32;
    let lid = |s: f32| if s < 0.0 { 0.0 } else { (s / 0.07).min(1.0).min((0.27 - s) / 0.14).max(0.0) };
    let shut = if chance(n, 4) > 0.8 { lid(since).max(lid(since - 0.33)) } else { lid(since) };
    face[CLOSE] = shut;
    let to = |n: f64, of: u64| if chance(n, 5) < 0.45 { 0.0 } else { 2.0 * chance(n, of) - 1.0 };
    let (look, along) = ((t / 1.3).floor(), (t / 1.3).fract() * 1.3);
    let gone = (along / 0.07).min(1.0) as f32;
    let free = (1.0 - hold) * (1.0 - shut);
    for (i, (gesture, most)) in LOOK.into_iter().zip([0.6, 0.35]).enumerate() {
        let of = 6 + i as u64;
        face[gesture] = (to(look - 1.0, of) * (1.0 - gone) + to(look, of) * gone) * most * free;
    }
    face[STERN] = 0.6 * hold * (1.0 - shut);
    let (vowel, along) = ((t / 0.19).floor(), (t / 0.19).fract() as f32);
    let which = |n: f64| VOWELS[((chance(n, 8) * 8.0) as usize).checked_sub(2).unwrap_or(0).min(VOWELS.len() - 1)];
    face[which(vowel)] += open * (1.0 - along);
    face[which(vowel + 1.0)] += open * along;
    face[BROWS] = 0.35 * open * chance((t / 0.95).floor(), 9);
    face
}

static INSIDE: AtomicBool = AtomicBool::new(false);
static WATCH: AtomicU32 = AtomicU32::new(0);
static ORDER: AtomicU32 = AtomicU32::new(0);
static WATCHED: Mutex<Option<Instant>> = Mutex::new(None);
static LOOKS: [AtomicU32; 3] = [AtomicU32::new(12), AtomicU32::new(4), AtomicU32::new(0)];

static NEAR: AtomicU64 = AtomicU64::new(0);

pub(crate) fn looking() -> bool {
    WATCH.load(Relaxed) != 0
}

fn told(from: u32, what: String, more: impl FnOnce() -> String) {
    static SAID: Mutex<[std::collections::BTreeSet<String>; 2]> = Mutex::new([const { std::collections::BTreeSet::new() }; 2]);
    let order = ORDER.fetch_add(1, Relaxed);
    if order % 256 == 255 && held(&WATCHED).is_none_or(|w| w.elapsed().as_millis() > 300) {
        WATCH.store(0, Relaxed);
    }
    let new = {
        let mut said = held(&SAID);
        let said = &mut said[usize::from(from != 1)];
        said.len() < 800 && !said.contains(&what) && said.insert(what.clone())
    };
    if new {
        tracing::info!("dibujo propio: look {from} #{order}: {what} | {}", more());
    }
}

pub(crate) fn look_clear(what: String, more: impl FnOnce() -> String) {
    let from = WATCH.load(Relaxed);
    if from != 0 {
        told(from, what, more);
    }
}

pub(crate) fn look(depths: [f32; 2], views: &[Vec<u32>], what: &dyn Fn() -> String, more: &dyn Fn() -> String) {
    let from = WATCH.load(Relaxed);
    if from == 0 {
        return;
    }
    if from == 1 && depths[1] == 1.0 && depths[0] > 0.0 && depths[0] < 1.0 {
        let bits = u64::from(depths[0].to_bits()) << 32 | u64::from(depths[1].to_bits());
        if NEAR.fetch_max(bits, Relaxed) < bits {
            tracing::info!(?depths, "dibujo propio: drawn in front of all else");
        }
    }
    let lens = |w: &Vec<u32>| [16, 21, 26, 30].map(|i| w[i]);
    let views: std::collections::BTreeSet<String> = views.iter().map(|w| format!("{:?}", lens(w).map(f32::from_bits))).collect();
    told(from, format!("depths {depths:?} lenses {views:?} {}", what()), more);
}

fn depths() -> [f32; 2] {
    let near = NEAR.load(Relaxed);
    let found = (near != 0).then(|| [f32::from_bits((near >> 32) as u32), f32::from_bits(near as u32)]);
    let through = INSIDE.load(Relaxed) && BESIDE.load(Relaxed) == 0;
    through.then(|| DEPTHS[(MODE.load(Relaxed) as usize).min(DEPTHS.len() - 1)].or(found)).flatten().unwrap_or([0.0, 1.0])
}

static MODE: AtomicU32 = AtomicU32::new(0);
static HOLD: AtomicBool = AtomicBool::new(false);

pub fn mode(mode: u32, holds: bool) {
    HOLD.store(holds, Relaxed);
    if MODE.swap(mode, Relaxed) != mode {
        tracing::info!(mode, "dibujo propio: how things are held");
    }
}

static ARM: AtomicU32 = AtomicU32::new(0);

pub fn arms(which: u32) -> u32 {
    ARM.store(which, Relaxed);
    if !on() {
        return 0;
    }
    let choice = held(&CHOICE[0]);
    let arm = choice.now.as_ref().and_then(|made| held(&made.arm).clone());
    match arm {
        Some(arm) if arm.right < arm.indices => 2,
        Some(_) => 1,
        None if choice.arm_failed => 3,
        None => 0,
    }
}

struct Posed {
    pose: Arc<[[f32; 7]]>,
    tick: u64,
    made: Instant,
}
static POSED: [Mutex<Vec<Posed>>; MANY] = [const { Mutex::new(Vec::new()) }; MANY];

pub fn posed(who: usize, pose: &[[f32; 7]]) {
    if !on() || who >= MANY {
        return;
    }
    let Some((tick, at)) = held(&TICKS[who]).last().map(|p| (p.tick, p.at)) else { return };
    if !whole(pose, at) {
        return;
    }
    let mut new = Posed { pose: Arc::from(pose), tick, made: Instant::now() };
    let mut all = held(&POSED[who]);
    if let Some(last) = all.last().filter(|p| p.tick == tick && new.made.duration_since(p.made) > FRAME) {
        let mut ticks = held(&TICKS[who]);
        if let Some(missed) = ticks.last().filter(|t| t.tick == tick).and_then(|t| untold(t, last, &new)) {
            new.tick = missed.tick;
            if ticks.len() >= KEPT {
                ticks.remove(0);
            }
            ticks.push(missed);
        }
    }
    let tick = new.tick;
    match all.last_mut() {
        Some(last) if last.tick == tick => *last = new,
        _ => {
            if all.len() >= 4 {
                all.remove(0);
            }
            all.push(new);
        }
    }
    drop(all);
    diary(who, "pose", tick, at, Some(pose), 0);
}

const FRAME: Duration = Duration::from_millis(12);

fn untold(told: &Place, last: &Posed, new: &Posed) -> Option<Place> {
    let (from, to) = (last.pose.first()?, new.pose.first()?);
    let by: [f32; 3] = std::array::from_fn(|i| to[i] - from[i]);
    (by[0].hypot(by[1]) < 8.0).then(|| Place {
        at: [told.at[0] + by[0], told.at[1] + by[1], told.at[2]],
        pose: told.pose.is_some().then(|| last.pose.clone()),
        tick: told.tick + 1,
        told: new.made,
        ..told.clone()
    })
}

static ASKED: [Mutex<Option<([f32; 3], Instant)>>; 2] = [const { Mutex::new(None) }; 2];
const ASKS: Duration = Duration::from_millis(500);
static BELOW: AtomicU32 = AtomicU32::new(0);

pub fn ask_camera(first: bool, by: [f32; 3]) {
    let fine = by.iter().all(|v| v.is_finite()) && apart(by, [0.0; 3]) < 12.0 && by != [0.0; 3];
    *held(&ASKED[usize::from(first)]) = fine.then(|| (by, Instant::now()));
}

pub fn camera_asked() -> bool {
    ASKED.iter().any(|a| held(a).is_some_and(|(_, when)| when.elapsed() < ASKS))
}

pub fn camera_goes(first: Option<bool>) -> Option<[f32; 3]> {
    let by = first.and_then(|first| *held(&ASKED[usize::from(first)])).filter(|(_, when)| when.elapsed() < ASKS).map(|(by, _)| by);
    let below = if first == Some(true) { by.map_or(0.0, |by| -by[2]) } else { 0.0 };
    BELOW.store(below.to_bits(), Relaxed);
    by
}

fn below() -> f32 {
    f32::from_bits(BELOW.load(Relaxed))
}

fn outside(pose: &[[f32; 7]], at: [f32; 3]) -> Option<bool> {
    let (eye, _) = held(&EYE[0]).filter(|(_, when)| when.elapsed() < STALE)?;
    let head = pose.get(made(0)?.rig.head?)?;
    Some(apart(along(eye, [0.0, 0.0, 1.0], below()), less([head[0], head[1], head[2]], at)) > 0.5)
}

static GIVEN: Mutex<f32> = Mutex::new(0.0);

pub fn hands(pose: &[[f32; 7]]) -> Option<[[f32; 3]; 2]> {
    if !on() {
        return None;
    }
    let place = held(&TICKS[0]).last().cloned()?;
    let made = made(0)?;
    if pose.len() != made.rig.bones.len() || !whole(pose, place.at) {
        return None;
    }
    let outside = outside(pose, place.at) == Some(true);
    let low = if outside { 0.0 } else { below() };
    let by = {
        let mut given = held(&GIVEN);
        let to = place.beside == [0.0; 2] && (outside || low > 0.0);
        *given = (*given + if to { 0.2 } else { -0.2 }).clamp(0.0, 1.0);
        *given * place.hold
    };
    if by <= 0.0 {
        return None;
    }
    let to = if low > 0.0 { [[0.0, 0.0, -low]; 2] } else { made.rig.hands_to(&Place { pose: Some(Arc::from(pose)), ..place })? };
    Some(to.map(|v| v.map(|v| v * by)))
}

fn made_in(all: &[Posed], drawn: u64) -> Option<Arc<[[f32; 7]]>> {
    let one = all.iter().rev().find(|p| p.tick == drawn)?;
    (one.made.elapsed() < Duration::from_millis(400)).then(|| one.pose.clone())
}

fn diary(who: usize, what: &str, tick: u64, at: [f32; 3], pose: Option<&[[f32; 7]]>, other: u64) {
    use std::io::Write;
    static DIARY: OnceLock<Option<(Instant, Mutex<(std::io::BufWriter<std::fs::File>, u32)>)>> = OnceLock::new();
    if who != 0 {
        return;
    }
    let Some((start, file)) = DIARY.get_or_init(|| {
        let file = std::fs::File::create(std::env::var_os("LARP_DIBUJO_DIARIO")?).ok()?;
        Some((Instant::now(), Mutex::new((std::io::BufWriter::new(file), 0))))
    }) else {
        return;
    };
    let us = start.elapsed().as_micros();
    let of = |b: usize| pose.and_then(|p| p.get(b)).map_or([0.0; 3], |p| [p[0], p[1], p[2]]);
    let (hips, head) = (of(0), of(4));
    let mut file = held(file);
    let (to, lines) = &mut *file;
    *lines += 1;
    if *lines > 600_000 {
        return;
    }
    let _ = write!(to, "{us},{what},{tick}");
    for v in at.iter().chain(&hips).chain(&head) {
        let _ = write!(to, ",{v:.4}");
    }
    let _ = writeln!(to, ",{other}");
    if lines.is_multiple_of(128) {
        let _ = to.flush();
    }
}

pub fn beside(right: f32, ahead: f32) -> bool {
    if !on() || ![right, ahead].iter().all(|v| v.is_finite() && v.abs() < 20.0) {
        return false;
    }
    BESIDE.store(u64::from(right.to_bits()) | u64::from(ahead.to_bits()) << 32, Relaxed);
    tracing::info!(right, ahead, "dibujo propio: beside the player");
    true
}

pub type Reader = unsafe extern "C" fn(*mut f32, i32) -> i32;
static READER: Mutex<Option<Reader>> = Mutex::new(None);
pub type ReaderOf = unsafe extern "C" fn(u32, *mut f32, i32) -> i32;
static READER_OF: AtomicUsize = AtomicUsize::new(0);
static READING: AtomicU32 = AtomicU32::new(0);

pub fn reader(read: Option<Reader>) {
    *held(&READER) = read;
}

pub fn reader_of(read: Option<ReaderOf>) {
    READER_OF.store(read.map_or(0, |read| read as usize), SeqCst);
    while READING.load(SeqCst) != 0 {
        std::thread::sleep(Duration::from_micros(50));
    }
}

fn read_of(who: usize, pose: &mut [[f32; 7]]) -> Option<i32> {
    READING.fetch_add(1, SeqCst);
    let read = READER_OF.load(SeqCst);
    let got = (read != 0).then(|| {
        // SAFETY: a `ReaderOf` ([`reader_of`]), with room for as many as are asked;
        // the addon takes it back (which waits for `READING`) before it goes.
        unsafe { std::mem::transmute::<usize, ReaderOf>(read)(who as u32, pose.as_mut_ptr().cast(), pose.len() as i32) }
    });
    READING.fetch_sub(1, SeqCst);
    got
}

fn now(newest: &Place) -> Option<Place> {
    let told = newest.pose.as_deref()?;
    let mut pose = vec![[0.0f32; 7]; told.len()];
    let got = if let Some(got) = read_of(newest.who, &mut pose) {
        got
    } else {
        let read = held(&READER);
        let call = (*read).filter(|_| newest.who == 0)?;
        // SAFETY: room for as many as are asked; the addon takes its reader back
        // (which waits for this lock) before it goes.
        unsafe { call(pose.as_mut_ptr().cast(), told.len() as i32) }
    };
    (got == told.len() as i32).then(|| moved_to(newest, &pose)).flatten()
}

fn moved_to(newest: &Place, pose: &[[f32; 7]]) -> Option<Place> {
    let told = newest.pose.as_deref()?;
    let by = [pose.first()?[0] - told.first()?[0], pose[0][1] - told[0][1]];
    let at = [newest.at[0] + by[0], newest.at[1] + by[1], newest.at[2]];
    (by[0].hypot(by[1]) < 8.0 && whole(pose, at)).then(|| Place { at, pose: Some(Arc::from(pose)), ..newest.clone() })
}

struct Poses {
    fresh: u32,
    late: u32,
    told: u32,
    least: f32,
    sum: f32,
    went: f32,
}
static POSES: [Mutex<Poses>; MANY] = [const { Mutex::new(Poses { fresh: 0, late: 0, told: 0, least: f32::MAX, sum: 0.0, went: 0.0 }) }; MANY];

fn present(newest: &Place) -> Place {
    let since = newest.told.elapsed().as_secs_f32() * 1000.0;
    let read = now(newest);
    let after = held(&TICKS[newest.who]).last().is_some_and(|p| p.tick != newest.tick);
    let mut poses = held(&POSES[newest.who]);
    let place = match (after, read) {
        (true, _) => {
            poses.late += 1;
            newest.clone()
        }
        (false, Some(p)) => {
            poses.fresh += 1;
            poses.went += apart(p.at, newest.at);
            p
        }
        (false, None) => {
            poses.told += 1;
            newest.clone()
        }
    };
    poses.least = poses.least.min(since);
    poses.sum += since;
    let frames = poses.fresh + poses.late + poses.told;
    if frames == 256 {
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 200 {
            tracing::info!(
                who = newest.who,
                fresh = poses.fresh,
                late = poses.late,
                told = poses.told,
                least_ms = poses.least,
                mean_ms = poses.sum / frames as f32,
                went_m = poses.went / poses.fresh.max(1) as f32,
                "dibujo propio: poses of the last frames"
            );
        }
        *poses = Poses { fresh: 0, late: 0, told: 0, least: f32::MAX, sum: 0.0, went: 0.0 };
    }
    place
}

fn whole(pose: &[[f32; 7]], at: [f32; 3]) -> bool {
    !pose.is_empty()
        && pose.iter().all(|b| {
            let turn: f32 = b[3..].iter().map(|v| v * v).sum();
            b.iter().all(|v| v.is_finite()) && (0.98..1.02).contains(&turn) && apart([b[0], b[1], b[2]], at) < 4.0
        })
}

pub(crate) const GOOD: &str = "view constants";
pub(crate) const OTHER: &str = "something else";

pub(crate) fn kind(words: &[u32]) -> &'static str {
    if Eye::of(words).is_some() {
        GOOD
    } else if view_of_constants(words).is_some() {
        "a view with another projection"
    } else {
        OTHER
    }
}

static SEEN: Mutex<std::collections::BTreeMap<String, u64>> = Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn tally(what: impl FnOnce() -> String) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    count(what(), 400);
    let n = COUNT.fetch_add(1, Relaxed) + 1;
    if n % 1024 == 0 && n <= 1024 * 40 {
        let seen = held(&SEEN).clone();
        for (what, times) in seen {
            tracing::info!(bindings = n, times, "dibujo propio: {what}");
        }
    }
}

pub(crate) fn arm(left: u16) -> u16 {
    if !on() {
        return 0;
    }
    if left != 0 && left != TRIES {
        tally(|| "pass: ended without view constants".into());
    }
    TRIES
}

pub(crate) fn sample(what: impl FnOnce() -> String) {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    if COUNT.load(Relaxed) < 50_000 {
        COUNT.fetch_add(1, Relaxed);
        count(what(), 60);
    }
}

fn count(what: String, most: usize) {
    let mut seen = held(&SEEN);
    if seen.len() < most || seen.contains_key(&what) {
        *seen.entry(what).or_insert(0) += 1;
    }
}

static VECTOR_SCALE: AtomicU64 = AtomicU64::new(0x3f80_0000_3f80_0000);

pub(crate) fn note_scale(scale: [f32; 2], render: [u32; 2]) {
    if !on() || render.contains(&0) {
        return;
    }
    let s = [scale[0] / render[0] as f32, scale[1] / render[1] as f32];
    if s.iter().all(|v| v.is_finite() && v.abs() > 1e-6) {
        let bits = u64::from(s[0].to_bits()) << 32 | u64::from(s[1].to_bits());
        if VECTOR_SCALE.swap(bits, Relaxed) != bits {
            static SAID: AtomicU32 = AtomicU32::new(0);
            if SAID.fetch_add(1, Relaxed) < 8 {
                tracing::info!(?scale, ?render, "dibujo propio: motion vector scale");
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Eye {
    clip: [[f32; 4]; 4],
    jitter: [f32; 2],
    at: [f32; 3],
}

impl Eye {
    fn of(words: &[u32]) -> Option<Eye> {
        let view = view_of_constants(words)?;
        let f = |i: usize| f32::from_bits(words[i]);
        let r: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f(i * 4 + j)));
        let p: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f(16 + i * 4 + j)));
        let sound = p.iter().flatten().all(|v| v.is_finite())
            && p[0][0] > 0.05
            && p[1][1] > 0.05
            && p[2][3] == -1.0
            && p[3][3] == 0.0
            && p[3][2] > 0.0
            && p[3][2] < 10.0
            && p[2][0].abs() < 0.05
            && p[2][1].abs() < 0.05;
        if !sound {
            return None;
        }
        let clip = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| r[i][k] * p[k][j]).sum()));
        Some(Eye { clip, jitter: [p[2][0], p[2][1]], at: view.position.map(|v| -v) })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Sun {
    clip: [[f32; 4]; 4],
    at: [f32; 3],
    scale: f32,
}

impl Sun {
    fn of(words: &[u32]) -> Option<Sun> {
        let view = view_of_constants(words)?;
        let f = |i: usize| f32::from_bits(words[i]);
        let r: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f(i * 4 + j)));
        let p: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f(16 + i * 4 + j)));
        let sound = p.iter().flatten().all(|v| v.is_finite())
            && (0.001..0.9).contains(&p[0][0])
            && (p[1][1] / p[0][0] - 1.0).abs() < 0.01
            && (-0.05..-0.0001).contains(&p[2][2])
            && p[3][3] == 1.0
            && [p[0][3], p[1][3], p[2][3], p[0][1], p[0][2], p[1][0], p[1][2], p[2][0], p[2][1]].iter().all(|v| *v == 0.0)
            && p[3][0].abs() < 1.0
            && p[3][1].abs() < 1.0;
        if !sound {
            return None;
        }
        let clip = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| r[i][k] * p[k][j]).sum()));
        Some(Sun { clip, at: view.position.map(|v| -v), scale: p[0][0] })
    }

    fn up(&self) -> Option<[f32; 3]> {
        unit([0, 1, 2].map(|i| -self.clip[i][2]))
    }

    fn sees(&self, p: [f32; 3]) -> bool {
        let d = less(p, self.at);
        let on = |j: usize| d[0] * self.clip[0][j] + d[1] * self.clip[1][j] + d[2] * self.clip[2][j] + self.clip[3][j];
        let most = 1.0 + 1.6 * self.scale;
        on(0).abs() < most && on(1).abs() < most && (0.0..1.0).contains(&on(2))
    }
}

pub(crate) fn sun(words: &[u32]) -> bool {
    let sees = |sun: &Sun, who: usize| held(&TICKS[who]).last().is_some_and(|p| sun.sees(p.at) && (who == 0 || p.told.elapsed() < STALE));
    Sun::of(words).is_some_and(|sun| (0..MANY).any(|who| sees(&sun, who) && (who == 0 || made(who).is_some())))
}

pub(crate) fn shades() -> bool {
    SHADOW.load(Relaxed)
}
pub(crate) const SHADE_FORMAT: i32 = 55;
pub(crate) const SHADE_TRIES: u16 = 60;

struct Shade {
    of: u32,
    place: Place,
    bones: u64,
    lists: Vec<usize>,
    sent: bool,
}
static SHADES: [Mutex<Vec<Shade>>; MANY] = [const { Mutex::new(Vec::new()) }; MANY];

static SHADES_WAIT: [AtomicBool; MANY] = [const { AtomicBool::new(false) }; MANY];

fn in_pose(mut place: Place) -> (Place, bool) {
    let bones = place.pose.as_ref().map(|p| p.len());
    let made = made_in(&held(&POSED[place.who]), place.tick).filter(|pose| Some(pose.len()) == bones);
    let any = made.is_some();
    if any {
        place.pose = made;
    }
    (place, any)
}

fn whole_rows(rig: &Rig, place: &Place) -> Vec<Move> {
    let mut palette = rig.palette(place);
    rig.swing(&mut palette, place, false);
    palette
}

pub(crate) fn shade(list: &HostList, words: &[u32], which: &str, what: &dyn Fn() -> String) -> Option<bool> {
    let sun = Sun::of(words)?;
    if let Some(up) = sun.up() {
        *held(&SUNLIT) = Some((up, Instant::now()));
    }
    let mut any = false;
    for who in 0..MANY {
        let Some(at) = shade_of(who, &list.list, &sun) else { continue };
        any = true;
        list.note_gpu_work();
        tally(|| format!("shadow{}: drawn some {:.0} m wide in {which}", whose(who), (2.0 / sun.scale).log2().round().exp2()));
        static SAID: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());
        let text = format!("{:.1} m{} {}", 2.0 / sun.scale, whose(who), what());
        let mut said = held(&SAID);
        if said.len() < 200 && said.insert(text.clone()) {
            let list = windows::core::Interface::as_raw(&list.list) as usize;
            tracing::info!(frame = crate::queue::presented(), list, sun = ?sun.at, player = ?at, "dibujo propio: shadow in {text}");
        }
    }
    Some(any)
}

fn whose(who: usize) -> String {
    if who == 0 { String::new() } else { format!(" of {who}") }
}

fn shade_of(who: usize, l: &ID3D12GraphicsCommandList, sun: &Sun) -> Option<[f32; 3]> {
    let made = made(who)?;
    let newest = held(&TICKS[who]).last().cloned().filter(|p| p.told.elapsed() < STALE && (who == 0 || p.pose.is_some()) && sun.sees(p.at))?;
    let address = windows::core::Interface::as_raw(l) as usize;
    let (bones, at, arm) = {
        let mut shades = held(&SHADES[who]);
        let found = shades.iter().position(|s| s.place.tick == newest.tick && s.of == made.rig.serial);
        let i = found.unwrap_or_else(|| {
            let (place, _) = in_pose(newest);
            let rows = whole_rows(&made.rig, &place);
            let bones = made.palettes.put(&rows, &rows);
            shades.insert(0, Shade { of: made.rig.serial, place, bones, lists: Vec::new(), sent: false });
            shades.truncate(4);
            0
        });
        let s = &mut shades[i];
        if !s.sent {
            s.lists.push(address);
            SHADES_WAIT[who].store(true, Relaxed);
        }
        (s.bones, from_player(&s.place, s.place.beside[0], s.place.beside[1]).at, s.place.arm)
    };
    // SAFETY: an open list with the map bound; what `made` holds outlives it.
    unsafe { record_shade(l, &made, bones, at, sun, arm) };
    Some(at)
}

fn sending_shades(who: usize, lists: impl Iterator<Item = usize> + Clone) {
    if !SHADES_WAIT[who].load(Relaxed) {
        return;
    }
    let mut shades = held(&SHADES[who]);
    for s in shades.iter_mut().filter(|s| !s.sent && lists.clone().any(|l| s.lists.contains(&l))) {
        s.sent = true;
        s.lists.clear();
        let (place, late) = in_pose(s.place.clone());
        if let Some(made) = made(who).filter(|m| late && m.rig.serial == s.of) {
            let rows = whole_rows(&made.rig, &place);
            made.palettes.put_at(s.bones, &rows, &rows);
            s.place = place;
        }
        tally(|| format!("shadow{}: sent, posed {late}", whose(who)));
    }
    let waiting = shades.iter().any(|s| !s.sent && !s.lists.is_empty());
    SHADES_WAIT[who].store(waiting, Relaxed);
}

unsafe fn record_shade(l: &ID3D12GraphicsCommandList, made: &Made, bones: u64, at: [f32; 3], sun: &Sun, arm: u32) {
    let centre = less(at, sun.at);
    let listed = tried().listed;
    let constants = Constants {
        clip: sun.clip,
        clip_before: sun.clip,
        centre,
        bones: made.rig.rows() as u32,
        centre_before: centre,
        farther: 0.0,
        jitter: [0.0; 2],
        jitter_before: [0.0; 2],
        vector_scale: [1.0; 2],
        lift: 1.0,
        roughen: 0.0,
        margin: MARGIN[0],
        listed: listed.into(),
        skin: 0.0,
        soft: 0.0,
        vivid: 1.0,
        rim: 0.0,
        sun: [0.0; 3],
        head: [0.0; 3],
    };
    // SAFETY: the caller's.
    unsafe {
        l.SetGraphicsRootSignature(&made.root);
        l.SetPipelineState(&made.shade);
        l.SetGraphicsRootShaderResourceView(1, made.address);
        l.SetGraphicsRootShaderResourceView(2, bones);
        l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        l.SetGraphicsRoot32BitConstants(0, CONSTANTS, std::ptr::from_ref(&constants).cast(), 0);
        go_through(l, made, listed);
        record_arm(l, made, arm, listed);
    }
}

unsafe fn go_through(l: &ID3D12GraphicsCommandList, made: &Made, listed: bool) {
    // SAFETY: the caller's; the view is of the model's own buffer, which is in a
    // state the card reads indices in ([`uploaded`]).
    unsafe {
        if listed {
            l.IASetIndexBuffer(Some(&made.list));
            l.DrawIndexedInstanced(made.indices, 1, 0, 0, 0);
        } else {
            l.DrawInstanced(made.indices, 1, 0, 0);
        }
    }
}

fn bend(index: [f32; 3], thumb: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| (index[k] + thumb[k]) / 2.0)
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

#[derive(Clone, Copy)]
struct Stand {
    at: [f32; 3],
}

fn from_player(p: &Place, right: f32, ahead: f32) -> Stand {
    let (s, c) = p.heading.sin_cos();
    Stand { at: [p.at[0] + c * right - s * ahead, p.at[1] + s * right + c * ahead, p.at[2]] }
}

type Move = [[f32; 4]; 3];
type Turn = [[f32; 3]; 3];

fn turn([x, y, z, w]: [f32; 4]) -> Turn {
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn since(a: &Turn, b: &Turn) -> Turn {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[j][k]).sum()))
}

fn turned(t: &Turn, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| (0..3).map(|k| t[i][k] * v[k]).sum())
}

#[derive(Clone)]
struct Bone {
    parent: Option<usize>,
    at: [f32; 3],
    rest: [Turn; 2],
}

#[derive(Clone)]
struct Strand {
    parent: usize,
    root: usize,
    at: [f32; 3],
    tip: [f32; 3],
    deep: usize,
    sway: Sway,
    stirs: Option<Stirs>,
    clear: Vec<[f32; 2]>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stirs {
    Ear { left: bool },
    Tail { about: [f32; 3] },
}

#[derive(Clone, Copy)]
struct Sway {
    pace: f32,
    damping: f32,
    air: f32,
    most: f32,
    keeps: f32,
    takes: f32,
}

fn sway(kind: u32, deep: usize, line: usize) -> Sway {
    let past = |short: f32, long: f32| ((line as f32 - short) / (long - short)).clamp(0.0, 1.0);
    let (hair, tail, trinket) = (past(4.0, 6.0), past(5.0, 8.0), past(2.0, 6.0));
    match kind {
        0 => Sway { pace: [16.0, 13.5, 12.0, 11.0][deep.min(3)], damping: 0.5 + 0.5 * hair, air: 0.8, most: [0.28, 0.45, 0.4, 0.4][deep.min(3)], keeps: 0.6 + 0.25 * hair, takes: 0.24 },
        1 => Sway { pace: [10.5, 10.0, 9.5, 9.0, 8.5][deep.min(4)], damping: 0.55 + 0.45 * tail, air: 0.8, most: 0.45, keeps: 0.75 + 0.1 * tail, takes: 0.2 },
        2 => Sway { pace: 12.0, damping: 0.65, air: 0.6, most: 2.1, keeps: 0.7, takes: 0.07 },
        _ => Sway { pace: 13.0, damping: 0.5 + 0.5 * trinket, air: 0.4, most: 0.7, keeps: 0.65 + 0.2 * trinket, takes: 0.22 },
    }
}

const EAR: Sway = Sway { pace: 22.0, damping: 0.5, air: 0.5, most: 0.35, keeps: 0.6, takes: 0.28 };

const TWITCHES: [&[[f32; 3]]; 4] = [
    &[[0.0, 0.0, 0.0], [0.8, 0.5, -0.2], [2.9, 1.9, -0.7], [6.0, 3.8, -1.5], [9.7, 6.2, -2.5], [13.4, 8.5, -3.4], [16.2, 10.3, -4.1], [17.7, 11.3, -4.5], [18.2, 11.6, -4.6], [17.6, 11.2, -4.4], [15.9, 10.1, -4.0], [13.4, 8.5, -3.4], [10.4, 6.6, -2.6], [7.4, 4.7, -1.9], [4.7, 3.0, -1.2], [2.6, 1.7, -0.7], [1.2, 0.7, -0.3], [0.3, 0.2, -0.1], [0.0, 0.0, 0.0]],
    &[[0.0, 0.0, 0.0], [-1.0, 9.5, 0.9], [-2.5, 20.1, 2.2], [-3.6, 15.6, 5.3], [-4.7, 3.1, 10.8], [-5.4, -7.6, 15.0], [-5.2, -9.8, 15.5], [-4.7, -5.3, 13.7], [-4.1, 3.6, 10.6], [-3.7, 11.3, 8.2], [-3.7, 15.6, 7.1], [-4.0, 16.4, 7.2], [-4.5, 12.5, 9.0], [-5.3, 4.9, 12.0], [-6.0, -4.4, 15.6], [-6.5, -12.0, 18.4], [-6.6, -16.8, 19.8], [-6.3, -19.1, 19.8], [-5.6, -18.8, 18.3], [-4.7, -16.5, 15.6], [-3.6, -13.0, 12.2], [-2.5, -9.3, 8.7], [-1.6, -5.9, 5.5], [-0.9, -3.4, 3.2], [-0.4, -1.8, 1.6], [-0.2, -0.7, 0.7], [0.0, -0.2, 0.2], [0.0, 0.0, 0.0]],
    &[[0.0, 0.0, 0.0], [-1.1, 9.4, 1.0], [-2.7, 20.1, 2.4], [-4.0, 14.4, 6.2], [-5.4, -0.6, 12.8], [-6.1, -12.7, 17.5], [-5.8, -15.1, 17.9], [-5.1, -9.7, 15.7], [-4.2, 0.3, 12.0], [-3.4, 11.8, 8.0], [-2.9, 20.4, 5.0], [-2.5, 23.4, 3.3], [-2.0, 21.5, 2.0], [-1.4, 16.3, 1.2], [-0.8, 9.6, 0.7], [-0.4, 4.6, 0.3], [-0.2, 2.0, 0.1], [0.0, 0.6, 0.0], [0.0, 0.0, 0.0]],
    &[[0.0, 0.0, 0.0], [6.3, 1.5, 14.6], [13.7, 2.5, 32.2], [14.8, 2.2, 35.1], [13.1, 1.5, 31.1], [9.2, 0.0, 21.9], [3.8, -2.0, 9.6], [-0.3, -3.7, 0.0], [-2.4, -4.6, -4.7], [-2.9, -4.6, -5.7], [-2.3, -3.7, -4.6], [-1.6, -2.5, -3.1], [-0.9, -1.4, -1.7], [-0.4, -0.7, -0.8], [-0.2, -0.3, -0.3], [0.0, -0.1, -0.1], [0.0, 0.0, 0.0]],
];

fn odds(k: f64, salt: u32) -> f32 {
    let mut x = (k as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(salt).wrapping_mul(0xD1B5_4A32_D192_ED03);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

fn twitch(t: f64, who: usize, runs: f32) -> [f32; 3] {
    const EVERY: f64 = 3.5;
    let (k, salt) = ((t / EVERY).floor(), who as u32 * 8);
    if odds(k, salt) > 0.8 {
        return [0.0; 3];
    }
    let which = TWITCHES[((odds(k, salt + 1) * 4.0) as usize).min(3)];
    let begins = f64::from(odds(k, salt + 2)) * (EVERY - 1.0);
    let at = ((t - k * EVERY - begins) * 30.0) as f32;
    if at <= 0.0 || at >= (which.len() - 1) as f32 {
        return [0.0; 3];
    }
    let (i, part) = (at as usize, at.fract());
    std::array::from_fn(|j| (which[i][j] + (which[i + 1][j] - which[i][j]) * part) * (1.0 - 0.7 * runs))
}

fn wag(t: f64, who: usize, deep: usize, goes: f32, runs: f32) -> f32 {
    const EVERY: f64 = 6.0;
    let (k, salt, j) = ((t / EVERY).floor(), who as u32 * 8 + 4, deep.min(4));
    let into = t - k * EVERY;
    let begins = 0.4 + 1.6 * f64::from(odds(k, salt));
    let lasts = 2.2 + 1.4 * f64::from(odds(k, salt + 1));
    let turn = std::f64::consts::TAU * (0.9 + 0.25 * f64::from(odds(k, salt + 2)));
    let soft = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let much = soft((into - begins) / 0.5) * soft((begins + lasts - into) / 0.8);
    let j_ = j as f64;
    let stands = 5.0 * (1.9 * t + who as f64 - 0.55 * j_).sin() + 13.0 * much * (turn * (into - begins) - 0.75 * j_).sin();
    let walks = 7.2 * (std::f64::consts::TAU * 1.05 * t - 0.7 * j_).sin() * f64::from(1.0 - 0.6 * runs);
    let goes = f64::from(goes);
    (0.7 * [1.0, 1.15, 0.5, 0.35, 0.25][j] * (stands * (1.0 - goes) + walks * goes)).to_radians() as f32
}

fn turn_about(by: [f32; 3]) -> Turn {
    let far = dot(by, by).sqrt();
    if far < 1e-6 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let (s, c) = (far / 2.0).sin_cos();
    turn([by[0] / far * s, by[1] / far * s, by[2] / far * s, c])
}

impl Stirs {
    fn turn(self, t: f64, who: usize, deep: usize, goes: f32, runs: f32) -> Turn {
        turn_about(match self {
            Stirs::Ear { left } => {
                let [x, y, z] = twitch(t, who, runs).map(f32::to_radians);
                if left { [x, y, z] } else { [x, -y, -z] }
            }
            Stirs::Tail { about } => {
                let by = wag(t, who, deep, goes, runs);
                about.map(|v| v * by)
            }
        })
    }
}

fn enliven(strands: &mut [Strand], kinds: &[u32], head: Option<(usize, [f32; 3])>) {
    let Some((head, middle)) = head else { return };
    if !kinds.contains(&1) {
        return;
    }
    let up = |i: usize| kinds[i] == 0 && strands[i].parent == head && strands[i].tip[2] > strands[i].at[2];
    let ears = (1..strands.len()).map(|i| (i - 1, i)).find(|&(l, r)| {
        let (a, b) = (strands[l].at, strands[r].at);
        up(l) && up(r) && a[0] > 0.03 && (a[0] + b[0] - 2.0 * middle[0]).abs() < 0.004 && (1..3).all(|k| (a[k] - b[k]).abs() < 0.004)
    });
    let Some((l, r)) = ears else { return };
    for (i, left) in [(l, true), (r, false)] {
        (strands[i].stirs, strands[i].sway) = (Some(Stirs::Ear { left }), EAR);
    }
    for (strand, _) in strands.iter_mut().zip(kinds).filter(|(_, k)| **k == 1) {
        let [_, y, z] = less(strand.tip, strand.at);
        strand.stirs = unit([0.0, z, -y]).map(|about| Stirs::Tail { about });
    }
}

static BREEZES: [AtomicU32; MANY] = [const { AtomicU32::new(0) }; MANY];
static PLAIN: [AtomicBool; MANY] = [const { AtomicBool::new(false) }; MANY];

pub fn blow(who: usize, much: f32) {
    if let Some(breeze) = BREEZES.get(who) {
        breeze.store(if much.is_finite() { much.clamp(0.0, 1.0) } else { 0.0 }.to_bits(), Relaxed);
    }
}

pub fn plain(who: usize, is: bool) {
    if let Some(plain) = PLAIN.get(who) {
        plain.store(is, Relaxed);
    }
}

fn breeze(t: f64, at: [f32; 3], deep: usize) -> [f32; 3] {
    let wave = |pace: f64, from: f64| (t * pace + from).sin() as f32;
    let gust = 0.5 + 0.3 * wave(0.83, 0.0) + 0.2 * wave(1.9, 1.3);
    let from = f64::from(at[0] * 3.0 + at[1] * 4.0 + at[2] * 2.0) - deep as f64 * 0.8;
    let flutter = 0.35 * (0.4 + gust) * wave(3.7, from);
    let (y, x) = (0.9 + 0.5 * wave(0.11, 0.0)).sin_cos();
    let (ahead, aside) = (gust + flutter, 0.2 * wave(2.6, from + 1.0));
    [x * ahead - y * aside, y * ahead + x * aside, 0.12 * flutter]
}

#[derive(Clone)]
struct Limb {
    ends: [usize; 2],
    thick: f32,
}

#[derive(Clone)]
struct Swung {
    of: u32,
    tick: u64,
    told: Instant,
    at: [f32; 3],
    bones: Vec<Move>,
    tips: Vec<[f32; 3]>,
    speeds: Vec<[f32; 3]>,
    roots: Vec<[f32; 3]>,
    went: [f32; 3],
}
static SWUNG: [Mutex<Vec<Swung>>; MANY] = [const { Mutex::new(Vec::new()) }; MANY];

fn moved(m: &Move, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

fn between(a: &Move, b: &Move, by: f32) -> Move {
    std::array::from_fn(|r| std::array::from_fn(|k| a[r][k] + (b[r][k] - a[r][k]) * by))
}

fn nearest(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let line = less(b, a);
    along(a, line, (dot(less(p, a), line) / dot(line, line).max(1e-8)).clamp(0.0, 1.0))
}

#[derive(Clone)]
struct Size {
    arm: f32,
    across: f32,
    palm: f32,
}

#[derive(Clone)]
struct Rig {
    serial: u32,
    ids: Vec<u32>,
    bones: Vec<Bone>,
    thigh: [f32; 2],
    hips: [f32; 2],
    floor: f32,
    size: Size,
    legs: [[usize; 2]; 2],
    feet: Option<[[usize; 2]; 2]>,
    arms: Option<[[usize; 2]; 2]>,
    beside: Option<f32>,
    grips: Option<[[usize; 2]; 5]>,
    head: Option<usize>,
    strands: Vec<Strand>,
    body: Vec<Limb>,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn less(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}
fn along(a: [f32; 3], b: [f32; 3], by: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + b[k] * by)
}
fn unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let long = dot(a, a).sqrt();
    (long > 1e-4).then(|| a.map(|v| v / long))
}

fn least_turn(a: [f32; 3], b: [f32; 3]) -> Turn {
    let v = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let c = dot(a, b);
    let k = 1.0 / (1.0 + c).max(1e-3);
    [
        [v[0] * v[0] * k + c, v[0] * v[1] * k - v[2], v[0] * v[2] * k + v[1]],
        [v[1] * v[0] * k + v[2], v[1] * v[1] * k + c, v[1] * v[2] * k - v[0]],
        [v[2] * v[0] * k - v[1], v[2] * v[1] * k + v[0], v[2] * v[2] * k + c],
    ]
}

impl Rig {
    fn palette(&self, place: &Place) -> Vec<Move> {
        let (mut turns, mut ats) = self.free(place);
        if let Some(pose) = place.pose.as_deref().filter(|p| p.len() == self.bones.len()) {
            let seen = |b: usize| -> [f32; 3] { std::array::from_fn(|i| pose[b][i] - place.at[i]) };
            self.take_hold(&mut turns, &mut ats, &seen, place);
            self.reach(&ats, &seen);
        }
        (0..self.bones.len())
            .chain(self.strands.iter().map(|s| s.root))
            .map(|i| {
                let back = turned(&turns[i], self.bones[i].at);
                std::array::from_fn(|r| {
                    let t = turns[i][r];
                    [t[0], t[1], t[2], ats[i][r] - back[r]]
                })
            })
            .chain((0..FACE_ROWS).map(|i| std::array::from_fn(|r| std::array::from_fn(|k| place.face[(i * 3 + r) * 4 + k]))))
            .collect()
    }

    fn free(&self, place: &Place) -> (Vec<Turn>, Vec<[f32; 3]>) {
        let pose = place.pose.as_deref().filter(|p| p.len() == self.bones.len());
        let mut turns: Vec<Turn> = Vec::with_capacity(self.bones.len());
        let mut ats: Vec<[f32; 3]> = Vec::with_capacity(self.bones.len());
        let (s, c) = (place.heading + std::f32::consts::PI).sin_cos();
        let still = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let seen = |b: usize| pose.map(|p| -> [f32; 3] { std::array::from_fn(|i| p[b][i] - place.at[i]) });
        let theirs = pose.map_or(0, |p| {
            let of = |b: usize| [p[b][0], p[b][1], p[b][2]];
            let long = apart(of(self.legs[0][0]), of(self.legs[1][0]));
            usize::from((long - self.thigh[1]).abs() < (long - self.thigh[0]).abs())
        });
        for (i, bone) in self.bones.iter().enumerate() {
            let own = pose.map_or(still, |p| since(&turn([p[i][3], p[i][4], p[i][5], p[i][6]]), &bone.rest[theirs]));
            let at = match bone.parent {
                Some(p) => {
                    let arm = turned(&turns[p], std::array::from_fn(|k| bone.at[k] - self.bones[p].at[k]));
                    std::array::from_fn(|k| ats[p][k] + arm[k])
                }
                None => self.first(&own, bone, theirs, &seen),
            };
            turns.push(own);
            ats.push(at);
        }
        if let Some(p) = pose {
            self.stand(&mut turns, &mut ats, &|b| std::array::from_fn(|i| p[b][i] - place.at[i]), theirs, place.goes);
            self.apart_from_the_hips(&mut turns, &mut ats);
        }
        (turns, ats)
    }

    fn grips(&self, seen: &dyn Fn(usize) -> [f32; 3], back: f32) -> Option<([[f32; 3]; 2], f32)> {
        let ([_, wrists], [_, index, middle, little, thumb]) = (self.arms?, self.grips?);
        let grip = |arm: usize| {
            let (wrist, first) = (seen(wrists[arm]), seen(index[arm]));
            let (a, b) = (less(seen(middle[arm]), wrist), less(seen(little[arm]), first));
            let closer = CLOSER * (dot(b, b).sqrt() - self.size.palm * FOUND_WITH.palm);
            let out = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let at = along(bend(first, seen(thumb[arm])), unit(out)?, if arm == 0 { -closer } else { closer });
            Some(along(at, unit(a)?, -back * self.size.palm))
        };
        let both = [grip(0)?, grip(1)?];
        Some((both, ((0.40 - apart(both[0], both[1])) / 0.15).clamp(0.0, 1.0)))
    }

    fn hands_to(&self, place: &Place) -> Option<[[f32; 3]; 2]> {
        let pose = place.pose.as_deref().filter(|p| p.len() == self.bones.len())?;
        let ([_, wrists], [_, index, _, _, thumb]) = (self.arms?, self.grips?);
        let ([_, theirs], together) = self.grips(&|b| std::array::from_fn(|i| pose[b][i] - place.at[i]), place.back)?;
        let (_, ats) = self.free(place);
        let own = along(ats[wrists[1]], less(bend(ats[index[1]], ats[thumb[1]]), ats[wrists[1]]), place.hands);
        let to = less(own, theirs);
        (dot(to, to).sqrt() < ASTRAY / self.size.arm.min(1.0)).then(|| [to.map(|v| v * together), to])
    }

    fn rows(&self) -> usize {
        self.bones.len() + self.strands.len() + FACE_ROWS
    }

    fn swing(&self, palette: &mut [Move], place: &Place, keep: bool) {
        if self.strands.is_empty() {
            return;
        }
        let mut all = held(&SWUNG[place.who]);
        let from = all.iter().rev().find(|s| s.tick < place.tick && s.of == self.serial);
        let new = self.swung(from, palette, place);
        if keep {
            all.retain(|s| s.tick != place.tick);
            let to = all.partition_point(|s| s.tick < place.tick);
            all.insert(to, new);
            if all.len() > 6 {
                all.remove(0);
            }
        }
    }

    fn swung(&self, from: Option<&Swung>, palette: &mut [Move], place: &Place) -> Swung {
        let first = self.bones.len();
        let rest: Vec<[f32; 3]> = self.strands.iter().enumerate().map(|(i, s)| moved(&palette[first + i], s.tip)).collect();
        let mut new = Swung {
            of: self.serial,
            tick: place.tick,
            told: place.told,
            at: place.at,
            bones: palette[..first].to_vec(),
            tips: rest,
            speeds: vec![[0.0; 3]; self.strands.len()],
            roots: vec![[0.0; 3]; self.strands.len()],
            went: [0.0; 3],
        };
        let Some(from) = from else { return new };
        let time = place.told.saturating_duration_since(from.told).as_secs_f32();
        if !(1e-4..0.4).contains(&time) || apart(from.at, place.at) > 8.0 + 150.0 * time {
            return new;
        }
        let by = less(from.at, place.at);
        let before: Vec<Move> = from.bones.iter().map(|m| std::array::from_fn(|r| [m[r][0], m[r][1], m[r][2], m[r][3] + by[r]])).collect();
        let mut tips: Vec<[f32; 3]> = from.tips.iter().map(|&t| along(t, by, 1.0)).collect();
        let went = by.map(|v| -v / time);
        let anew = |all: &[[f32; 3]]| -> Vec<[f32; 3]> { all.iter().map(|s| std::array::from_fn(|k| s[k] - from.went[k] + went[k])).collect() };
        let (mut speeds, mut roots) = (anew(&from.speeds), anew(&from.roots));
        let steps = (time * 120.0).ceil().clamp(1.0, 24.0) as usize;
        let dt = time / steps as f32;
        static CALM: OnceLock<Instant> = OnceLock::new();
        let since = |at: Instant| at.saturating_duration_since(*CALM.get_or_init(|| from.told)).as_secs_f64();
        let much = BREEZES.get(place.who).map_or(0.0, |b| f32::from_bits(b.load(Relaxed)));
        let from_told = from.told;
        let mut origins: Vec<[f32; 3]> = Vec::new();
        let runs = ((dot(went, went).sqrt() - 2.5) / 2.0).clamp(0.0, 1.0);
        let much = much * (1.0 - 0.6 * runs);
        for step in 0..=steps {
            let along_tick = step as f32 / steps as f32;
            let bones: Vec<Move> = before.iter().zip(&new.bones).map(|(a, b)| between(a, b, along_tick)).collect();
            let ends: Vec<[[f32; 3]; 2]> = self.body.iter().map(|l| l.ends.map(|b| moved(&bones[b], self.bones[b].at))).collect();
            let mut rows: Vec<Move> = Vec::with_capacity(self.strands.len());
            for (i, strand) in self.strands.iter().enumerate() {
                let above = if strand.parent < first { &bones[strand.parent] } else { &rows[strand.parent - first] };
                let from = moved(above, strand.at);
                let above: Turn = match strand.stirs {
                    Some(stirs) => {
                        let by = stirs.turn(since(from_told) + f64::from(step as f32 * dt), place.who, strand.deep, place.goes, runs);
                        std::array::from_fn(|r| std::array::from_fn(|k| (0..3).map(|j| above[r][j] * by[j][k]).sum()))
                    }
                    None => std::array::from_fn(|r| [above[r][0], above[r][1], above[r][2]]),
                };
                let hangs = turned(&above, less(strand.tip, strand.at));
                let long = apart(strand.tip, strand.at);
                let still = unit(hangs).unwrap_or([0.0, 0.0, -1.0]);
                if step > 0 {
                    let was = tips[i];
                    let goes = less(from, origins[i]).map(|v| v / dt);
                    let sway = &strand.sway;
                    let wind = goes.map(|v| -v);
                    let blows = dot(wind, wind).sqrt();
                    let wind = wind.map(|v| v * (6.0 / blows.max(6.0)));
                    let root = &bones[strand.root];
                    let push = if much > 0.0 {
                        let turn = much * sway.takes * sway.pace * sway.pace * long;
                        breeze(since(from_told) + f64::from(step as f32 * dt), strand.at, strand.deep).map(|v| v * turn)
                    } else {
                        [0.0; 3]
                    };
                    let mut v: [f32; 3] = std::array::from_fn(|k| speeds[i][k] + sway.keeps * (goes[k] - roots[i][k]));
                    roots[i] = goes;
                    for k in 0..3 {
                        let weight = 9.8 * (root[k][2] - if k == 2 { 1.0 } else { 0.0 });
                        let pull = sway.pace * sway.pace * (from[k] + still[k] * long - was[k] - goes[k] * dt);
                        v[k] += dt * (pull + weight + push[k] + sway.air * wind[k]);
                        v[k] = goes[k] + (v[k] - goes[k]) * (-2.0 * sway.damping * sway.pace * dt).exp();
                    }
                    let mut tip = along(was, v, dt);
                    let mut way = unit(less(tip, from)).unwrap_or(still);
                    for (limb, (end, clear)) in self.body.iter().zip(ends.iter().zip(&strand.clear)) {
                        for (part, &near) in [0.5, 1.0].into_iter().zip(clear) {
                            let p = along(from, way, long * part);
                            let off = less(p, nearest(p, end[0], end[1]));
                            let far = dot(off, off).sqrt();
                            let near = near.min(limb.thick);
                            if far < near && far > 1e-4 {
                                let out = along(p, off, (near - far).min(PUSH * dt * part) / far);
                                way = unit(less(out, from)).unwrap_or(way);
                            }
                        }
                    }
                    let (cos, most) = (dot(way, still).clamp(-1.0, 1.0), sway.most);
                    if cos < most.cos() {
                        let side = unit(along(way, still, -cos)).unwrap_or([1.0, 0.0, 0.0]);
                        way = std::array::from_fn(|k| still[k] * most.cos() + side[k] * most.sin());
                    }
                    tip = along(from, way, long);
                    speeds[i] = less(tip, was).map(|v| v / dt);
                    tips[i] = tip;
                    origins[i] = from;
                } else {
                    origins.push(from);
                }
                let way = unit(less(tips[i], from)).unwrap_or(still);
                let bend = if dot(way, still) > -0.99 { least_turn(still, way) } else { [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
                let own: Turn = std::array::from_fn(|r| std::array::from_fn(|k| (0..3).map(|j| bend[r][j] * above[j][k]).sum()));
                let back = turned(&own, strand.at);
                rows.push(std::array::from_fn(|r| [own[r][0], own[r][1], own[r][2], from[r] - back[r]]));
            }
            if step == steps {
                palette[first..first + rows.len()].copy_from_slice(&rows);
            }
        }
        if !tips.iter().chain(&speeds).chain(&roots).flatten().all(|v| v.is_finite() && v.abs() < 1e4) {
            for i in 0..self.strands.len() {
                palette[first + i] = palette[self.strands[i].root];
            }
            return new;
        }
        (new.tips, new.speeds, new.roots, new.went) = (tips, speeds, roots, went);
        new
    }

    fn shown(&self, place: &Place, eye: [f32; 3], own: bool) -> Arc<[Move]> {
        let mut palette = self.palette(place);
        self.swing(&mut palette, place, own);
        if own && place.who == 0 && place.beside == [0.0; 2] {
            self.without_head(&mut palette, place, eye, below());
        }
        palette.into()
    }

    fn without_head(&self, palette: &mut [Move], place: &Place, eye: [f32; 3], below: f32) {
        let Some(head) = self.head else { return };
        let at = self.bones[head].at;
        let own: [f32; 3] = std::array::from_fn(|i| (0..3).map(|k| palette[head][i][k] * at[k]).sum::<f32>() + palette[head][i][3]);
        let theirs = place.pose.as_deref().and_then(|p| p.get(head)).map(|p| [p[0], p[1], p[2]]);
        let inside = |p: [f32; 3], eye: [f32; 3]| apart(p, eye) < 0.35;
        if inside(std::array::from_fn(|i| own[i] + place.at[i]), eye) || theirs.is_some_and(|p| inside(p, along(eye, [0.0, 0.0, 1.0], below))) {
            let gone = own.map(|v| [0.0, 0.0, 0.0, v]);
            palette[head] = gone;
            for (i, _) in self.strands.iter().enumerate().filter(|(_, s)| s.root == head) {
                palette[self.bones.len() + i] = gone;
            }
        }
    }

    fn apart_from_the_hips(&self, turns: &mut [Turn], ats: &mut [[f32; 3]]) {
        let Some([shoulders, wrists]) = self.arms else { return };
        let hips: [f32; 3] = std::array::from_fn(|k| (ats[self.legs[0][0]][k] + ats[self.legs[0][1]][k]) / 2.0);
        let body = turns[0];
        let up = turned(&body, [0.0, 0.0, 1.0]);
        for (arm, out) in [1.0, -1.0].into_iter().enumerate() {
            let side = turned(&body, [out, 0.0, 0.0]);
            let (shoulder, wrist) = (ats[shoulders[arm]], ats[wrists[arm]]);
            let long = less(wrist, shoulder);
            let (outward, down) = (dot(long, side), -dot(long, up));
            let hangs = ((down / dot(long, long).sqrt().max(1e-3) - 0.75) / 0.17).clamp(0.0, 1.0);
            let flat = outward.hypot(down);
            if hangs == 0.0 || flat < 0.05 {
                continue;
            }
            let goal = ((CLEAR * self.size.across - dot(less(shoulder, hips), side)) / flat).clamp(-1.0, 1.0).asin();
            let (goal, close) = self.beside.filter(|&own| own < goal).map_or((goal, 0.0), |own| (own, NARROW));
            let angle = (goal - outward.atan2(down)).clamp(-close, OPEN) * hangs * hangs * (3.0 - 2.0 * hangs);
            let (s, c) = angle.sin_cos();
            let open = |v: [f32; 3]| -> [f32; 3] {
                let (a, b) = (dot(v, side), dot(v, up));
                std::array::from_fn(|k| v[k] + (c - 1.0) * (side[k] * a + up[k] * b) + s * (up[k] * a - side[k] * b))
            };
            for i in shoulders[arm]..self.bones.len() {
                let mut above = Some(i);
                while let Some(b) = above.filter(|&b| b > shoulders[arm]) {
                    above = self.bones[b].parent;
                }
                if above != Some(shoulders[arm]) {
                    continue;
                }
                let columns: [[f32; 3]; 3] = std::array::from_fn(|j| open([turns[i][0][j], turns[i][1][j], turns[i][2][j]]));
                turns[i] = std::array::from_fn(|r| std::array::from_fn(|j| columns[j][r]));
                let from = open(less(ats[i], shoulder));
                ats[i] = std::array::from_fn(|k| shoulder[k] + from[k]);
            }
        }
    }

    fn take_hold(&self, turns: &mut [Turn], ats: &mut [[f32; 3]], seen: &dyn Fn(usize) -> [f32; 3], place: &Place) {
        let (Some([shoulders, wrists]), Some([elbows, index, _, _, thumb])) = (self.arms, self.grips) else { return };
        let (hold, size) = (place.hold, place.hands);
        if hold <= 0.0 {
            return;
        }
        let Some(([left, right], together)) = self.grips(seen, place.back) else { return };
        for (arm, theirs, by) in [(0, left, hold * together), (1, right, hold)] {
            if by <= 0.0 && size == 1.0 {
                continue;
            }
            let (s, e, w) = (ats[shoulders[arm]], ats[elbows[arm]], ats[wrists[arm]]);
            let own = along(w, less(bend(ats[index[arm]], ats[thumb[arm]]), w), size);
            let way = less(along(w, less(theirs, own), by), s);
            let Some(n) = unit(way) else { continue };
            let long = apart(e, s) + apart(w, e);
            let inside = (place.back / BACK).clamp(0.0, 1.0);
            let most = LONGER + (LONGER_INSIDE - LONGER) * inside;
            let most = (most / self.size.arm.min(1.0)).max(inside * LONGER_INSIDE * FOUND_WITH.arm / long);
            let longer = (dot(way, way).sqrt() / long / 0.998).clamp(1.0, most);
            let back = turned(&turns[0], [0.0, 1.0, 0.0]);
            let aside = |v: [f32; 3]| unit(along(v, n, -dot(v, n)));
            let bend = less(e, s);
            let Some(out) = aside(bend).filter(|_| apart(along(bend, n, -dot(bend, n)), [0.0; 3]) > 0.01).or_else(|| aside(back)) else { continue };
            let way = along([0.0; 3], n, dot(way, way).sqrt().min(long * longer * 0.998));
            self.bent(turns, ats, [shoulders[arm], elbows[arm], wrists[arm]], way, out, longer, size);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bent(&self, turns: &mut [Turn], ats: &mut [[f32; 3]], joints: [usize; 3], way: [f32; 3], out: [f32; 3], longer: f32, size: f32) {
        let [s, e, w] = joints.map(|j| ats[j]);
        let (Some(n), Some(upper), Some(lower)) = (unit(way), unit(less(e, s)), unit(less(w, e))) else { return };
        let [a, b] = [apart(e, s), apart(w, e)].map(|v| v * longer);
        let far = dot(way, way).sqrt().clamp(((a - b).abs() + 1e-3).min(a + b), a + b);
        let x = (a * a - b * b + far * far) / (2.0 * far);
        let elbow = along(along(s, n, x), out, (a * a - x * x).max(0.0).sqrt());
        let wrist = along(s, n, far);
        let (Some(to_elbow), Some(to_wrist)) = (unit(less(elbow, s)), unit(less(wrist, elbow))) else { return };
        let (first, second) = (least_turn(upper, to_elbow), least_turn(lower, to_wrist));
        for i in joints[0]..self.bones.len() {
            let mut above = Some(i);
            while let Some(b) = above.filter(|b| !joints.contains(b)) {
                above = self.bones[b].parent;
            }
            let Some(on) = above else { continue };
            if on == joints[2] {
                ats[i] = along(wrist, less(ats[i], w), size);
                turns[i] = turns[i].map(|r| r.map(|v| v * size));
                continue;
            }
            let (by, from, to) = if on == joints[1] { (&second, e, elbow) } else { (&first, s, s) };
            turns[i] = std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| by[r][k] * turns[i][k][c]).sum()));
            ats[i] = along(to, turned(by, less(ats[i], from)), longer);
        }
    }

    fn stand(&self, turns: &mut [Turn], ats: &mut [[f32; 3]], seen: &dyn Fn(usize) -> [f32; 3], theirs: usize, goes: f32) {
        let ([hips, knees], Some([ankles, toes])) = (self.legs, self.feet) else { return };
        let [x, y, _] = turned(&turns[0], [1.0, 0.0, 0.0]);
        let Some(side) = unit([x, y, 0.0]) else { return };
        let mine = |b: usize| self.bones[b].at;
        let rest = |turns: &[Turn], a: usize, b: usize| -> [f32; 3] {
            let v = less(seen(b), seen(a));
            std::array::from_fn(|k| (0..3).map(|r| turns[a][r][k] * v[r]).sum())
        };
        let mut goals = [None; 2];
        let mut drop = 0.0f32;
        let mut lacks = [(0.0f32, 0.0f32); 2];
        let mut least_long = f32::MAX;
        for leg in 0..2 {
            let (hip, knee, ankle, toe) = (hips[leg], knees[leg], ankles[leg], toes[leg]);
            let long = apart(ats[hip], ats[knee]) + apart(ats[knee], ats[ankle]);
            let thigh = apart(seen(hip), seen(knee));
            let share = long / (thigh + apart(seen(knee), seen(ankle))).max(0.1);
            let other = (1.0 - share).abs();
            let shorter = 1.0 - goes * STEP * (1.0 - share).clamp(0.0, 0.4);
            let leg_at_rest = along(rest(turns, hip, knee), rest(turns, knee, ankle), 1.0);
            let ankle_at_rest = self.floor + (self.hips[theirs] - self.floor) * (thigh / self.thigh[theirs]) + leg_at_rest[2];
            let up = seen(ankle)[2] - ankle_at_rest;
            let toe_up = seen(toe)[2] - ankle_at_rest - rest(turns, ankle, toe)[2];
            let by = ((other - 0.05) / 0.05).clamp(0.0, 1.0) * ((0.4 - up) / 0.3).clamp(0.0, 1.0);
            if by <= 0.0 {
                continue;
            }
            let foot = less(ats[toe], ats[ankle])[2];
            let height = (mine(ankle)[2] + up).min(mine(toe)[2] + toe_up - foot);
            let (step, more) = (less(seen(ankle), seen(hip)), less(less(mine(ankle), mine(hip)), leg_at_rest));
            let there = [
                ats[hip][0] + step[0] * shorter + side[0] * more[0] - side[1] * more[1],
                ats[hip][1] + step[1] * shorter + side[1] * more[0] + side[0] * more[1],
                height,
            ];
            let goal = along(ats[ankle], less(there, ats[ankle]), by);
            let (across, down) = ((goal[0] - ats[hip][0]).hypot(goal[1] - ats[hip][1]), ats[hip][2] - goal[2]);
            let least = (long * long - across * across).max(0.0).sqrt();
            drop = drop.max((down - least).clamp(0.0, DROP * long) * by);
            lacks[leg] = (down - least, by);
            least_long = least_long.min(long);
            goals[leg] = Some((goal, long));
        }
        if goes > 0.0 && least_long < f32::MAX {
            let sum: f32 = lacks.iter().map(|(lack, by)| by * (lack / GENTLY).clamp(-40.0, 40.0).exp()).sum();
            let gently = (GENTLY * sum.ln_1p()).min(DROP * least_long);
            drop += (gently - drop) * goes;
        }
        ats.iter_mut().for_each(|at| at[2] -= drop);
        for (leg, goal) in goals.into_iter().enumerate() {
            let Some((goal, long)) = goal else { continue };
            let joints = [hips[leg], knees[leg], ankles[leg]];
            let mut way = less(goal, ats[joints[0]]);
            let (across, most) = (way[0].hypot(way[1]), (long * long - way[2] * way[2]).max(0.0).sqrt());
            if across > most {
                (way[0], way[1]) = (way[0] * most / across, way[1] * most / across);
            }
            let (far, end, slows) = (dot(way, way).sqrt(), STRAIGHT * long, SLOWS * long);
            if goes > 0.0 && far > end - slows {
                let to = end - slows * (-(far - end + slows) / slows).exp();
                let k = 1.0 + (to / far - 1.0) * goes;
                way = way.map(|v| v * k);
            }
            let Some(n) = unit(way) else { continue };
            let knee = along(less(ats[joints[1]], ats[joints[0]]), turned(&turns[joints[0]], [0.0, -1.0, 0.0]), 0.01);
            let Some(out) = unit(along(knee, n, -dot(knee, n))) else { continue };
            self.bent(turns, ats, joints, way, out, 1.0, 1.0);
        }
    }

    fn reach(&self, ats: &[[f32; 3]], seen: &dyn Fn(usize) -> [f32; 3]) {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Relaxed);
        if !made.is_multiple_of(64) || made > 64 * 200 {
            return;
        }
        let Some([_, wrists]) = self.arms else { return };
        let off = wrists.map(|w| less(ats[w], seen(w)));
        tracing::info!(left = ?off[0], right = ?off[1], "dibujo propio: hands from the player's");
    }

    fn first(&self, own: &Turn, bone: &Bone, theirs: usize, seen: &dyn Fn(usize) -> Option<[f32; 3]>) -> [f32; 3] {
        let [hips, knees] = self.legs;
        let middle = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| (a[i] + b[i]) / 2.0) };
        let mine = |b: usize| self.bones[b].at;
        let (Some(l), Some(r), Some(knee)) = (seen(hips[0]), seen(hips[1]), seen(knees[0])) else {
            return turned(own, bone.at);
        };
        let arm = middle(mine(hips[0]), mine(hips[1]));
        let rest = (self.hips[theirs] - self.floor) * (apart(l, knee) / self.thigh[theirs]);
        let mut goal = middle(l, r);
        goal[2] = self.floor + (goal[2] - self.floor) * ((arm[2] - self.floor) / rest.max(0.1)).clamp(0.6, 1.5);
        let arm = turned(own, std::array::from_fn(|i| bone.at[i] - arm[i]));
        std::array::from_fn(|i| goal[i] + arm[i])
    }
}

#[derive(Clone)]
struct Shot {
    of: u32,
    eye: Eye,
    stand: Stand,
    palette: Arc<[Move]>,
    before: (Eye, Stand),
    bones: u64,
    place: Place,
    own: bool,
    joined: bool,
    lists: Vec<usize>,
    sent: bool,
}
static WAITING: [AtomicBool; MANY] = [const { AtomicBool::new(false) }; MANY];

fn recorded(who: usize, bones: u64, list: usize) {
    let mut held_shots = held(&SHOTS[who]);
    if let Some(s) = held_shots.0.iter_mut().find(|s| s.bones == bones && !s.sent) {
        s.lists.push(list);
        WAITING[who].store(true, Relaxed);
    }
}

pub(crate) fn sending(lists: impl Iterator<Item = usize> + Clone) {
    for who in 0..MANY {
        sending_shades(who, lists.clone());
        sending_shots(who, lists.clone());
    }
}

fn sending_shots(who: usize, lists: impl Iterator<Item = usize> + Clone) {
    if !WAITING[who].load(Relaxed) {
        return;
    }
    let mut held_shots = held(&SHOTS[who]);
    let shots = &mut held_shots.0;
    static MISSED: [AtomicU32; MANY] = [const { AtomicU32::new(0) }; MANY];
    let mut any = false;
    for i in (0..shots.len()).rev() {
        if shots[i].sent || !lists.clone().any(|l| shots[i].lists.contains(&l)) {
            continue;
        }
        any = true;
        let older = shots.get(i + 1).filter(|o| o.of == shots[i].of).map(|s| s.palette.clone());
        let s = &mut shots[i];
        s.sent = true;
        s.lists.clear();
        let bones = s.place.pose.as_ref().map(|p| p.len());
        let late = made_in(&held(&POSED[who]), s.place.tick).filter(|pose| Some(pose.len()) == bones);
        if let Some(made) = made(who).filter(|m| m.rig.serial == s.of) {
            if let Some(pose) = &late {
                s.place.pose = Some(pose.clone());
                s.palette = made.rig.shown(&s.place, s.eye.at, s.own);
            }
            let before = older.filter(|_| s.joined).unwrap_or_else(|| s.palette.clone());
            if late.is_some() || s.joined {
                made.palettes.put_at(s.bones, &s.palette, &before);
            }
        }
        diary(who, "send", late.map_or(0, |_| s.place.tick), s.eye.at, s.place.pose.as_deref(), s.bones);
    }
    if !any {
        if MISSED[who].fetch_add(1, Relaxed) == 20_000 {
            tracing::warn!(who, "dibujo propio: many sendings without a list of ours");
        }
        return;
    }
    MISSED[who].store(0, Relaxed);
    let waiting = shots.iter().any(|s| !s.sent && !s.lists.is_empty());
    WAITING[who].store(waiting, Relaxed);
}

static SHOTS: [Mutex<(Vec<Shot>, Vec<Shot>)>; MANY] = [const { Mutex::new((Vec::new(), Vec::new())) }; MANY];
static EYE: [Mutex<Option<([f32; 3], Instant)>>; MANY] = [const { Mutex::new(None) }; MANY];

fn shot(who: usize, eye: Eye, made: &Made) -> Option<Shot> {
    let before = |(shots, others): &(Vec<Shot>, Vec<Shot>)| shots.iter().chain(others).find(|s| s.eye == eye && s.of == made.rig.serial).cloned();
    let found = before(&held(&SHOTS[who]));
    if found.is_some() {
        return found;
    }
    let newest = held(&TICKS[who]).last().cloned().filter(|p| who == 0 || p.pose.is_some())?;
    if newest.told.elapsed() > STALE {
        return None;
    }
    let near = |p: &Place| apart(eye.at, p.at) < 50.0;
    let own = near(&newest) || (who != 0 && TICKS.iter().any(|t| held(t).last().is_some_and(|p| p.told.elapsed() < STALE && near(p))));
    if own {
        *held(&EYE[who]) = Some((less(eye.at, newest.at), Instant::now()));
    }
    let place = if own { present(&newest) } else { newest };
    let mut held_shots = held(&SHOTS[who]);
    if let Some(found) = before(&held_shots) {
        return Some(found);
    }
    let (shots, others) = &mut *held_shots;
    let stand = from_player(&place, place.beside[0], place.beside[1]);
    if apart(stand.at, eye.at) > FAR {
        return None;
    }
    let palette = made.rig.shown(&place, eye.at, own);
    let (before, palette_before, joined) = match shots.first().filter(|s| s.of == made.rig.serial) {
        Some(s) if apart(s.eye.at, eye.at) < 20.0 => {
            if apart(s.stand.at, stand.at) < 2.0 {
                ((s.eye, s.stand), s.palette.clone(), own)
            } else {
                ((s.eye, stand), palette.clone(), false)
            }
        }
        _ => ((eye, stand), palette.clone(), false),
    };
    let bones = made.palettes.put(&palette, &palette_before);
    if own {
        diary(who, "shot", place.tick, eye.at, place.pose.as_deref(), bones);
    }
    let shot = Shot { of: made.rig.serial, eye, stand, palette, before, bones, place, own, joined, lists: Vec::new(), sent: false };
    if own {
        shots.insert(0, shot.clone());
        shots.truncate(4);
    } else {
        others.insert(0, shot.clone());
        others.truncate(8);
    }
    Some(shot)
}

const SOURCE: &str = r#"
cbuffer Constants : register(b0) {
    row_major float4x4 clip;
    row_major float4x4 clip_before;
    float3 centre; uint bones;
    float3 centre_before; float farther;
    float2 jitter; float2 jitter_before;
    float2 vector_scale; float lift; float roughen;
    float margin; uint listed; float skin; float soft;
    float3 sun; float head_x; float2 head_yz; float vivid; float rim;
};
ByteAddressBuffer model : register(t0);
ByteAddressBuffer moves : register(t1);
struct Point {
    float4 at : SV_Position;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
    float3 place : TEXCOORD1;
    float4 now : TEXCOORD2;
    float4 before : TEXCOORD3;
};
float3x4 blended(uint4 of, float4 weights, uint first) {
    float3x4 m = 0.0;
    for (uint i = 0; i < 4; i++) {
        uint at = (first + of[i]) * 48;
        m += weights[i] * float3x4(asfloat(moves.Load4(at)), asfloat(moves.Load4(at + 16)), asfloat(moves.Load4(at + 32)));
    }
    return m;
}
Point corner(uint i : SV_VertexID) {
    uint vertex = i;
    [branch] if ((listed & 1) == 0) {
        vertex = model.Load(model.Load(16) + i * 4);
    }
    uint at = model.Load(20) + vertex * 40;
    float4 p = float4(asfloat(model.Load3(at)), 1.0), q = p;
    float3 own = asfloat(model.Load3(at + 12)), n = own;
    uint entry = model.Load(model.Load(68) + vertex * 4);
    if (entry != 0) {
        uint many = model.Load(64);
        uint from = model.Load(72) + (entry - 1) * many * 24;
        for (uint g = 0; g < many; g++) {
            float much = asfloat(moves.Load((bones - 2) * 48 + g * 4));
            float much_before = asfloat(moves.Load((bones * 2 - 2) * 48 + g * 4));
            if (much != 0.0 || much_before != 0.0) {
                float3 by = asfloat(model.Load3(from + g * 24));
                p.xyz += much * by;
                q.xyz += much_before * by;
                n += much * asfloat(model.Load3(from + g * 24 + 12));
            }
        }
        n = dot(n, n) > 0.01 ? normalize(n) : own;
    }
    uint2 hung = model.Load2(at + 32);
    uint4 of = (hung.x >> uint4(0, 8, 16, 24)) & 255;
    float4 weights = ((hung.y >> uint4(0, 8, 16, 24)) & 255) / 255.0;
    float3x4 now = blended(of, weights, 0);
    Point o;
    o.place = mul(now, p) + centre;
    o.place *= 1.0 + farther / max(length(o.place), 1e-3);
    o.at = mul(float4(o.place, 1.0), clip);
    o.now = o.at;
    o.before = mul(float4(mul(blended(of, weights, bones), q) + centre_before, 1.0), clip_before);
    o.normal = mul((float3x3)now, n);
    o.uv = asfloat(model.Load2(at + 24));
    return o;
}
float4 tap(uint base, uint side, int2 c, bool colour) {
    uint2 p = (uint2)clamp(c, 0, (int)side - 1);
    uint t = model.Load(base + (p.y * side + p.x) * 4);
    float3 v = float3(t & 255, (t >> 8) & 255, (t >> 16) & 255) / 255.0;
    return float4(colour ? v * (v * (v * 0.305306011 + 0.682171111) + 0.012522878) : v * 2.0 - 1.0, (t >> 24) / 255.0);
}
float4 filtered(uint base, uint level, float2 uv, bool colour) {
    uint whole = model.Load(32);
    uint side = max(whole >> level, 1);
    base += (whole * whole - side * side) / 3 * 16;
    float2 p = uv * side - 0.5;
    int2 c = (int2)floor(p);
    float2 f = p - c;
    return lerp(lerp(tap(base, side, c, colour), tap(base, side, c + int2(1, 0), colour), f.x),
                lerp(tap(base, side, c + int2(0, 1), colour), tap(base, side, c + int2(1, 1), colour), f.x), f.y);
}
float4 sampled(uint base, float2 uv, float level, bool colour) {
    uint low = (uint)level;
    return lerp(filtered(base, low, uv, colour), filtered(base, low + 1, uv, colour), level - low);
}
static const uint3 KEY = uint3(167, 60, 91); static const uint TAG = 208;
struct Texel {
    float4 albedo : SV_Target0;
    float4 normal : SV_Target1;
    float4 specular : SV_Target2;
    float4 unknown3 : SV_Target3;
    float2 motion : SV_Target4;
    float4 unknown5 : SV_Target5;
};
float3 oct24(float3 n) {
    n /= abs(n.x) + abs(n.y) + abs(n.z);
    float2 e = n.xy;
    if (n.z < 0.0) {
        e = (1.0 - abs(n.yx)) * float2(n.x >= 0.0 ? 1.0 : -1.0, n.y >= 0.0 ? 1.0 : -1.0);
    }
    uint2 u = (uint2)round(saturate(e * 0.5 + 0.5) * 4095.0);
    uint p = u.x | (u.y << 12);
    return float3(p & 255, (p >> 8) & 255, (p >> 16) & 255) / 255.0;
}
float skins(float3 c) {
    float full = (c.r - c.b) / max(c.r, 1e-3), hue = (c.g - c.b) / max(c.r - c.b, 1e-3);
    return smoothstep(0.10, 0.18, full) * (1.0 - smoothstep(0.50, 0.65, full))
        * smoothstep(0.05, 0.17, hue) * (1.0 - smoothstep(0.48, 0.60, hue)) * smoothstep(0.2, 0.8, c.r);
}
float3 whole(float3 v) {
    return v * rsqrt(max(dot(v, v), 1e-8));
}
float3 seen(float3 n, float3 eye) {
    float c = dot(n, eye);
    return c < 0.06 ? whole(n + eye * (0.06 - c)) : n;
}
float around(float3 n, float3 eye) {
    float edge = 1.0 - saturate(dot(n, eye));
    return edge * edge * edge * edge * smoothstep(-0.3, 0.3, dot(n, whole(sun))) * saturate(length(sun));
}
float drawn(inout float3 n, float3 bare, float3 at, float much, inout float3 colour, inout float gloss, inout float off) {
    float3 to = at - float3(head_x, head_yz), ball = whole(to);
    float near = 1.0 - smoothstep(0.16, 0.28, length(to));
    float3 s = whole(lerp(n, bare, 0.5));
    s = whole(lerp(s, ball, near * lerp(0.35, 0.85, much) * smoothstep(-0.2, 0.4, dot(s, ball))));
    off = lerp(off, max(off, 0.69), near * much);
    gloss = min(gloss, lerp(0.55, 0.35, much));
    float strong = saturate(length(sun));
    float3 up = whole(sun);
    float c = dot(s, up);
    float edge = clamp(0.5 * (abs(ddx_coarse(c)) + abs(ddy_coarse(c))), 0.05, 0.2);
    float lit = smoothstep(0.2 - edge, 0.2 + edge, c);
    off = lerp(off, max(off, 0.69), lit * strong * saturate(1.0 - c / 0.5));
    float over = saturate(c * 2.0 - 1.0);
    float to_be = lerp(min(c, 0.0), 0.5 + 0.5 * over * over * sqrt(over), lit);
    float3 across = s - up * c;
    float3 turned = up * to_be + across * sqrt(max(1.0 - to_be * to_be, 0.0) / max(1.0 - c * c, 1e-4));
    n = whole(lerp(s, turned, strong));
    float shade = (1.0 - lit) * strong;
    float top = max(max(colour.r, max(colour.g, colour.b)), 1e-3);
    float3 warm = lerp(colour * lerp(1.0, colour / top, 0.3) * 1.15, colour * float3(1.24, 1.14, 1.15), much);
    colour = lerp(colour * lerp(1.0, 0.84, much * strong), warm, shade);
    colour *= 1.0 + (0.3 + rim) * around(s, -whole(at));
    colour *= min(1.0, 0.85 / max(max(colour.r, max(colour.g, colour.b)), 1e-3));
    return shade;
}
Texel texel(Point i, bool front : SV_IsFrontFace) {
    float2 ux = ddx(i.uv), uy = ddy(i.uv);
    float side = model.Load(32);
    float level = clamp(0.5 * log2(max(max(dot(ux, ux), dot(uy, uy)) * side * side, 1.0)), 0.0, 9.0);
    float3 px = ddx(i.place), py = ddy(i.place);
    float3 n = whole(i.normal) * (front ? 1.0 : -1.0), eye = -whole(i.place);
    if (dot(i.normal, i.normal) < 0.06) {
        n = whole(cross(px, py));
        n *= dot(n, eye) < 0.0 ? -1.0 : 1.0;
    }
    n = seen(n, eye);
    float3 bare = n;
    float3 a = cross(py, n), b = cross(n, px);
    float3 t = a * ux.x + b * uy.x, s = a * ux.y + b * uy.y;
    float most = max(dot(t, t), dot(s, s));
    float4 m = sampled(model.Load(28), i.uv, level, false);
    bool masked = model.Load(92) != 0;
    float much = saturate(m.z * 0.5 + 0.5);
    if (masked) {
        m.z = sqrt(saturate(1.0 - dot(m.xy, m.xy)));
    }
    if (most > 1e-20) {
        n = seen(whole((t * m.x + s * m.y) * (rsqrt(most) * (dot(px, a) < 0.0 ? -1.0 : 1.0)) + n * max(m.z, 0.05)), eye);
    }
    float3 nx = ddx_coarse(n), ny = ddy_coarse(n);
    Texel o;
    float4 colour = sampled(model.Load(24), i.uv, level, true);
    colour.rgb = 1.0 - pow(1.0 - saturate(colour.rgb), lift);
    if (!masked) {
        much = skins(colour.rgb);
    }
    if (vivid > 1.0) {
        colour.rgb = saturate(lerp(dot(colour.rgb, float3(0.2126, 0.7152, 0.0722)), colour.rgb, lerp(vivid, 1.0, 0.7 * much)));
    }
    colour.rgb *= lerp(1.0, float3(0.74, 0.64, 0.58), much * skin);
    float3 shines = colour.rgb;
    if (soft > 0.0) {
        float top = max(colour.r, max(colour.g, colour.b)), past = max(top - 0.5, 0.0);
        colour.rgb *= lerp((top - 0.8 * past * past) / max(top, 1e-3), 1.0, much * skin);
    }
    bool told = model.Load(88) != 0;
    float metal = told ? 1.0 - colour.a : 0.0;
    float gloss = told ? m.a : 0.4, off = margin;
    if (rim > 0.0 && soft < 2.5) {
        colour.rgb = min(colour.rgb * (1.0 + rim * around(n, eye)), max(colour.rgb, 0.85));
    }
    if (soft > 2.5) {
        float3 own = n;
        float own_gloss = gloss;
        drawn(n, bare, i.place, much, colour.rgb, gloss, off);
        n = whole(lerp(n, own, metal));
        gloss = lerp(gloss, own_gloss, metal);
    }
    o.albedo = float4(colour.rgb * (1.0 - metal), 0.0);
    if (roughen > 0.0) {
        gloss = saturate(gloss - sqrt(min(0.18, roughen * (dot(nx, nx) + dot(ny, ny)))));
    }
    o.normal = float4(gloss, oct24(n));
    o.specular = float4(sqrt(1.0 - sqrt(1.0 - min(lerp(0.04, shines, metal), 0.99))), 0.5);
    o.unknown3 = float4(off, 0.0, 1.0, 1.0);
    o.unknown5 = 0.0;
    if (soft > 1.5 && soft < 2.5 && much > 0.02) {
        o.albedo.a = 20.0 / 255.0;
        o.specular.a = 0.0;
        o.unknown5.a = 0.35 * much;
    } else if ((listed & 2) != 0) {
        o.unknown5 = float4((uint3)round(o.normal.yzw * 255.0) ^ KEY, TAG + 1 + (listed >> 2)) / 255.0;
    }
    float2 now = i.now.xy / i.now.w + jitter;
    float2 before = i.before.w > 0.01 ? i.before.xy / i.before.w + jitter_before : now;
    o.motion = (before - now) * float2(0.5, -0.5) / vector_scale;
    return o;
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    clip: [[f32; 4]; 4],
    clip_before: [[f32; 4]; 4],
    centre: [f32; 3],
    bones: u32,
    centre_before: [f32; 3],
    farther: f32,
    jitter: [f32; 2],
    jitter_before: [f32; 2],
    vector_scale: [f32; 2],
    lift: f32,
    roughen: f32,
    margin: f32,
    listed: u32,
    skin: f32,
    soft: f32,
    sun: [f32; 3],
    head: [f32; 3],
    vivid: f32,
    rim: f32,
}
const CONSTANTS: u32 = (std::mem::size_of::<Constants>() / 4) as u32;
const _: () = assert!(CONSTANTS == 60 && CONSTANTS + 2 * 2 <= 64);

fn marked(who: usize, tried: &Tried) -> u32 {
    u32::from(tried.listed) | if tried.clean { 2 | (who as u32) << 2 } else { 0 }
}

struct Made {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    behind: ID3D12PipelineState,
    both: ID3D12PipelineState,
    shade: ID3D12PipelineState,
    _model: ID3D12Resource,
    address: u64,
    indices: u32,
    list: D3D12_INDEX_BUFFER_VIEW,
    arm: Mutex<Option<Arc<Arm>>>,
    rig: Rig,
    palettes: Palettes,
}

struct Arm {
    _model: ID3D12Resource,
    address: u64,
    indices: u32,
    list: D3D12_INDEX_BUFFER_VIEW,
    right: u32,
}

impl Arm {
    fn drawn(&self, which: u32) -> u32 {
        match which {
            0 => 0,
            1 => self.right,
            _ => self.indices,
        }
    }
}

fn fitted(file: &mut [u8], own: &Rig) -> Result<(u32, u32), String> {
    let indices = sound(file).ok_or("not a whole file")?;
    let its = rig(file).ok_or("its bones are not whole")?;
    same_bones(&own.ids, &its.ids)?;
    let mut hands = [([0u8; 8], [0.0f32; 3]); 2];
    for ((bound, by), side) in hands.iter_mut().zip(["l", "r"]) {
        let find = |name: &str| {
            let id = joaat(&format!("skel_{side}_{name}"));
            own.ids.iter().position(|&own| own == id).ok_or_else(|| format!("no {name} on side {side}"))
        };
        let hand = find("hand")?;
        *bound = [u8::try_from(hand).map_err(|e| e.to_string())?, 0, 0, 0, 255, 0, 0, 0];
        let (a, b) = (&own.bones[hand].rest, &its.bones[hand].rest);
        if a.iter().flatten().flatten().zip(b.iter().flatten().flatten()).any(|(a, b)| (a - b).abs() > 0.03) {
            return Err(format!("hands turned otherwise at rest, on side {side}"));
        }
        for name in ["finger11", "finger21", "finger41"] {
            let knuckle = find(name)?;
            for (k, by) in by.iter_mut().enumerate() {
                *by += (own.bones[knuckle].at[k] - its.bones[knuckle].at[k]) / 3.0;
            }
        }
        if !by.iter().all(|by| by.is_finite()) {
            return Err("hands that are nowhere".to_owned());
        }
    }
    let word = |i: usize| u32::from_le_bytes([file[i * 4], file[i * 4 + 1], file[i * 4 + 2], file[i * 4 + 3]]);
    let (vertices, start) = (word(3) as usize, word(5) as usize);
    let right = match word(23) {
        0 => indices,
        n => n,
    };
    if right % 3 != 0 || right > indices {
        return Err(format!("{right} indices for the right hand, of {indices}"));
    }
    for v in file[start..start + vertices * 40].chunks_exact_mut(40) {
        let (_, by) = hands.iter().find(|(bound, _)| v[32..40] == bound[..]).ok_or("bound to more than one hand")?;
        for (at, by) in v[..12].chunks_exact_mut(4).zip(by) {
            let to = f32::from_le_bytes([at[0], at[1], at[2], at[3]]) + by;
            at.copy_from_slice(&to.to_le_bytes());
        }
    }
    Ok((indices, right))
}

fn arm_for(device: &ID3D12Device, file: &mut [u8], own: &Rig) -> Result<Arm, String> {
    let (indices, right) = fitted(file, own)?;
    let model = uploaded(device, file).map_err(|e| e.to_string())?;
    // SAFETY: a live buffer.
    let address = unsafe { model.GetGPUVirtualAddress() };
    Ok(Arm { list: list_of(file, indices, address), _model: model, address, indices, right })
}

unsafe fn record_arm(l: &ID3D12GraphicsCommandList, made: &Made, which: u32, listed: bool) {
    let Some(arm) = held(&made.arm).clone() else { return };
    let indices = arm.drawn(which);
    if indices == 0 {
        return;
    }
    // SAFETY: the caller's.
    unsafe {
        l.SetGraphicsRootShaderResourceView(1, arm.address);
        if listed {
            l.IASetIndexBuffer(Some(&arm.list));
            l.DrawIndexedInstanced(indices, 1, 0, 0, 0);
        } else {
            l.DrawInstanced(indices, 1, 0, 0);
        }
    }
}
// SAFETY: as for `Made`, below: a buffer nothing writes once it is made.
unsafe impl Send for Arm {}
unsafe impl Sync for Arm {}

impl Made {
    fn again(&self, device: &ID3D12Device) -> windows::core::Result<Made> {
        Ok(Made {
            root: self.root.clone(),
            pipeline: self.pipeline.clone(),
            behind: self.behind.clone(),
            both: self.both.clone(),
            shade: self.shade.clone(),
            _model: self._model.clone(),
            rig: Rig { serial: SERIAL.fetch_add(1, Relaxed), ..self.rig.clone() },
            palettes: Palettes::new(device)?,
            arm: Mutex::new(None),
            ..*self
        })
    }
}
// SAFETY: D3D12 root signatures, pipelines and resources are free-threaded.
// `Palettes::at` is only written through by `Palettes::put` and `put_at`: each
// place by who took it, with `SHOTS` or `SHADES` held.
unsafe impl Send for Made {}
unsafe impl Sync for Made {}

struct Palettes {
    _buffer: ID3D12Resource,
    at: *mut u8,
    address: u64,
    next: AtomicU32,
}
const SLOT: usize = 2 * BONES * std::mem::size_of::<Move>();

impl Palettes {
    fn new(device: &ID3D12Device) -> windows::core::Result<Palettes> {
        let buffer = buffer(device, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, (SLOT * SLOTS as usize) as u64)?;
        let mut at = std::ptr::null_mut();
        // SAFETY: an upload buffer, left mapped as long as it lives.
        let address = unsafe {
            buffer.Map(0, None, Some(&mut at))?;
            buffer.GetGPUVirtualAddress()
        };
        Ok(Palettes { _buffer: buffer, at: at.cast(), address, next: AtomicU32::new(0) })
    }

    fn put(&self, now: &[Move], before: &[Move]) -> u64 {
        assert!(now.len() == before.len() && now.len() <= BONES);
        let start = (self.next.fetch_add(1, Relaxed) % SLOTS) as usize * SLOT;
        self.put_at(self.address + start as u64, now, before);
        self.address + start as u64
    }

    fn put_at(&self, address: u64, now: &[Move], before: &[Move]) {
        assert!(now.len() == before.len() && now.len() <= BONES);
        let start = (address - self.address) as usize;
        assert!(start % SLOT == 0 && start < SLOT * SLOTS as usize);
        // SAFETY: inside the slot, which is inside the mapping; the card has
        // long finished with it (`SLOTS`) or has not been sent it.
        unsafe {
            let to = self.at.add(start).cast::<Move>();
            std::ptr::copy_nonoverlapping(now.as_ptr(), to, now.len());
            std::ptr::copy_nonoverlapping(before.as_ptr(), to.add(now.len()), before.len());
        }
    }
}

struct Choice {
    now: Option<Arc<Made>>,
    of: (String, f32),
    begun: bool,
    turn: u32,
    wanted: Option<(String, f32)>,
    loading: bool,
    state: u32,
    gone: Vec<(Instant, u64, Arc<Made>)>,
    arm: Option<String>,
    arm_turn: u32,
    arm_due: bool,
    arm_failed: bool,
    arms_gone: Vec<(Instant, u64, Arc<Arm>)>,
}
static CHOICE: [Mutex<Choice>; MANY] = [const { Mutex::new(Choice::new()) }; MANY];
static LOADS: Mutex<()> = Mutex::new(());
const MOST_GONE: usize = 2;
const MOST_ARMS_GONE: usize = 4;
const MOST_ARM: u64 = 64 << 20;
const MOST: u64 = 256 << 20;

impl Choice {
    const fn new() -> Choice {
        Choice { now: None, of: (String::new(), 1.0), begun: false, turn: 0, wanted: None, loading: false, state: 0, gone: Vec::new(), arm: None, arm_turn: 0, arm_due: false, arm_failed: false, arms_gone: Vec::new() }
    }

    fn want(&mut self, who: usize, path: String, by: f32) -> bool {
        (self.begun, self.state) = (true, 1);
        self.turn += 1;
        self.wanted = Some((path, by));
        if !self.loading {
            self.loading = true;
            if let Err(e) = std::thread::Builder::new().name("dibujo-propio".into()).spawn(move || load(who)) {
                tracing::warn!(error = %e, "dibujo propio: no thread, the model stays");
                (self.loading, self.wanted) = (false, None);
                self.failed();
                return false;
            }
        }
        true
    }

    fn failed(&mut self) {
        self.state = if self.now.is_some() { 3 } else { 4 };
    }

    fn put(&mut self, new: Option<Arc<Made>>) {
        if let Some(old) = std::mem::replace(&mut self.now, new) {
            self.gone.push((Instant::now(), crate::queue::presented(), old));
        }
    }

    fn hold(&mut self, new: Option<Arc<Arm>>) {
        let Some(made) = &self.now else { return };
        let old = std::mem::replace(&mut *held(&made.arm), new);
        if let Some(old) = old {
            self.arms_gone.push((Instant::now(), crate::queue::presented(), old));
        }
    }

    fn want_arm(&mut self) {
        (self.arm_due, self.arm_failed) = (self.arm.is_some() && self.now.is_some(), false);
        if self.arm_due && !self.loading {
            self.loading = true;
            if let Err(e) = std::thread::Builder::new().name("dibujo-propio".into()).spawn(|| load(0)) {
                tracing::warn!(error = %e, "dibujo propio: no thread, no arm");
                (self.loading, self.arm_due, self.arm_failed) = (false, false, true);
            }
        }
    }
}

fn attempt<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let said = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&'static str>().copied());
        Err(format!("panic: {}", said.unwrap_or("without a word")))
    })
}

fn whole_file(path: &str, most: u64) -> Result<Vec<u8>, String> {
    let about = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !about.is_file() {
        return Err("not a file".to_owned());
    }
    if about.len() > most {
        return Err(format!("{} bytes, more than {most}", about.len()));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

const SKINNED: usize = 512;

fn with_skin(mut file: Vec<u8>, skin: &[u8]) -> Result<Vec<u8>, String> {
    let texels = skin.strip_prefix(b"PIEL").and_then(|s| s.strip_prefix(&(SKINNED as u32).to_le_bytes()));
    let texels = texels.filter(|t| t.len() == SKINNED * SKINNED).ok_or("not a skin's file")?;
    sound(&file).ok_or("not a model that can be drawn")?;
    let word = |file: &[u8], i: usize| u32::from_le_bytes([file[i * 4], file[i * 4 + 1], file[i * 4 + 2], file[i * 4 + 3]]) as usize;
    let (mut side, mut at) = (word(&file, 8), word(&file, 7));
    let mut level = (SKINNED, texels.to_vec());
    while side > 0 {
        while level.0 > side {
            let half = level.0 / 2;
            let of = |x: usize, y: usize| u32::from(level.1[y * level.0 + x]);
            let next = (0..half * half).map(|i| {
                let (x, y) = (i % half * 2, i / half * 2);
                ((of(x, y) + of(x + 1, y) + of(x, y + 1) + of(x + 1, y + 1) + 2) / 4) as u8
            });
            level = (half, next.collect());
        }
        let times = side / level.0;
        for (i, texel) in file[at..at + side * side * 4].chunks_exact_mut(4).enumerate() {
            texel[2] = level.1[i / side / times * level.0 + i % side / times];
        }
        at += side * side * 4;
        side /= 2;
    }
    file[92..96].copy_from_slice(&1u32.to_le_bytes());
    Ok(file)
}

fn model_file(path: &str) -> Result<Vec<u8>, String> {
    let file = whole_file(path, MOST)?;
    let beside = std::path::Path::new(path).with_extension("piel");
    let Some(skin) = beside.to_str().filter(|_| beside.is_file()) else { return Ok(file) };
    whole_file(skin, 1 << 20).and_then(|skin| with_skin(file.clone(), &skin)).or_else(|error| {
        tracing::warn!(path, error, "dibujo propio: its skin is told by its colours");
        Ok(file)
    })
}

fn grown(mut file: Vec<u8>, by: f32) -> Result<Vec<u8>, String> {
    if by == 1.0 {
        return Ok(file);
    }
    sound(&file).ok_or("not a model that can be drawn")?;
    let word = |i: usize| u32::from_le_bytes([file[i * 4], file[i * 4 + 1], file[i * 4 + 2], file[i * 4 + 3]]) as usize;
    let floor = f32::from_bits(word(15) as u32);
    let (vertices, gestures) = ((word(5), word(3)), word(16));
    let (entries, bones, strands) = ((word(18), word(19) * gestures), (word(12), word(11)), (word(21), word(20)));
    let mut three = |at: usize, floor: f32| -> Option<()> {
        for (k, from) in [0.0, 0.0, floor].into_iter().enumerate() {
            let bytes: &mut [u8; 4] = file.get_mut(at + k * 4..at + k * 4 + 4)?.try_into().ok()?;
            *bytes = (from + (f32::from_le_bytes(*bytes) - from) * by).to_le_bytes();
        }
        Some(())
    };
    let all = (0..vertices.1).try_for_each(|i| three(vertices.0 + i * 40, floor));
    let all = all.and_then(|()| (0..entries.1).try_for_each(|i| three(entries.0 + i * 24, 0.0)));
    let all = all.and_then(|()| (0..bones.1).try_for_each(|i| three(bones.0 + i * 64 + 8, floor)));
    let all = all.and_then(|()| (0..strands.1 * 2).try_for_each(|i| three(strands.0 + i / 2 * 32 + 4 + i % 2 * 12, floor)));
    all.ok_or("bones past its end")?;
    Ok(file)
}

fn same_bones(first: &[u32], these: &[u32]) -> Result<(), String> {
    if first == these {
        return Ok(());
    }
    let alike = first.iter().zip(these).take_while(|(a, b)| a == b).count();
    Err(format!("other bones than the first model's: {} expected, {} in this one, the first {alike} alike", first.len(), these.len()))
}

fn load(who: usize) {
    static IDS: OnceLock<Vec<u32>> = OnceLock::new();
    let mut waits = false;
    loop {
        let (turn, path, by) = {
            let mut choice = held(&CHOICE[who]);
            if choice.wanted.is_none() && choice.arm_due {
                if choice.arms_gone.len() >= MOST_ARMS_GONE {
                    drop(choice);
                    tidy();
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                choice.arm_due = false;
                let (turn, path, made) = (choice.arm_turn, choice.arm.clone(), choice.now.clone());
                drop(choice);
                if let (Some(path), Some(made)) = (path, made) {
                    load_arm(turn, &path, &made);
                }
                continue;
            }
            if choice.wanted.is_some() && choice.gone.len() >= MOST_GONE {
                drop(choice);
                if !waits {
                    waits = true;
                    tracing::info!(who, "dibujo propio: waiting for the models before to be let go");
                }
                tidy();
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            waits = false;
            let Some((path, by)) = choice.wanted.take() else {
                choice.loading = false;
                return;
            };
            (choice.turn, path, by)
        };
        let _one = held(&LOADS);
        if held(&CHOICE[who]).turn != turn {
            continue;
        }
        let begun = Instant::now();
        let there = CHOICE.iter().enumerate().filter(|(i, _)| *i != who).find_map(|(_, c)| {
            let c = held(c);
            c.now.clone().filter(|_| c.of.0 == path && c.of.1 == by)
        });
        let shared = there.is_some();
        let made = attempt(|| {
            let device = &crate::host::host().ok_or("no host device")?.device;
            if let Some(there) = &there {
                return there.again(device).map_err(|e| e.to_string());
            }
            let file = grown(model_file(&path)?, by)?;
            let made = make(device, &file).map_err(|e| e.to_string())?;
            same_bones(IDS.get_or_init(|| made.rig.ids.clone()), &made.rig.ids)?;
            Ok(made)
        });
        crate::grano::prepare();
        let mut choice = held(&CHOICE[who]);
        if choice.turn != turn {
            continue;
        }
        match made {
            Ok(made) => {
                tracing::info!(who, path, by, shared, indices = made.indices, took = ?begun.elapsed(), "dibujo propio: model ready");
                choice.put(Some(Arc::new(made)));
                choice.of = (path, by);
                choice.state = 2;
                choice.want_arm();
            }
            Err(e) => {
                tracing::warn!(who, path, error = %e, "dibujo propio: this model cannot be drawn");
                choice.failed();
            }
        }
    }
}

fn load_arm(turn: u32, path: &str, made: &Arc<Made>) {
    let _one = held(&LOADS);
    let begun = Instant::now();
    let arm = attempt(|| {
        let mut file = whole_file(path, MOST_ARM)?;
        let device = &crate::host::host().ok_or("no host device")?.device;
        arm_for(device, &mut file, &made.rig)
    });
    let mut choice = held(&CHOICE[0]);
    if choice.arm_turn != turn || !choice.now.as_ref().is_some_and(|now| Arc::ptr_eq(now, made)) {
        return;
    }
    match arm {
        Ok(arm) => {
            tracing::info!(path, indices = arm.indices, right = arm.right, took = ?begun.elapsed(), "dibujo propio: arm ready");
            choice.hold(Some(Arc::new(arm)));
        }
        Err(e) => {
            tracing::warn!(path, error = %e, "dibujo propio: this arm cannot be drawn");
            choice.arm_failed = true;
        }
    }
}

pub fn choose_arm(path: &str) -> bool {
    if !on() {
        return false;
    }
    tracing::info!(path, "dibujo propio: an arm asked for");
    let mut choice = held(&CHOICE[0]);
    choice.arm_turn += 1;
    choice.arm = (!path.is_empty()).then(|| path.to_owned());
    choice.hold(None);
    choice.want_arm();
    true
}

const SCALES: [f32; 2] = [0.8, 1.25];

pub fn choose(who: usize, path: &str, by: f32) -> bool {
    if !on() || who >= MANY || !by.is_finite() {
        return false;
    }
    tracing::info!(who, path, by, "dibujo propio: a model asked for");
    let mut choice = held(&CHOICE[who]);
    if !path.is_empty() {
        return choice.want(who, path.to_owned(), by.clamp(SCALES[0], SCALES[1]));
    }
    choice.turn += 1;
    (choice.begun, choice.wanted, choice.state) = (true, None, 0);
    choice.put(None);
    true
}

pub fn chosen(who: usize) -> u32 {
    CHOICE.get(who).map_or(0, |choice| held(choice).state)
}

fn finished<T>(gone: &mut Vec<(Instant, u64, Arc<T>)>, now: Instant, frame: u64) -> Vec<(Instant, u64, Arc<T>)> {
    let (done, kept) = std::mem::take(gone).into_iter().partition(|(when, last, made)| {
        now.saturating_duration_since(*when) > Duration::from_secs(10) && frame > last + 120 && Arc::strong_count(made) == 1
    });
    *gone = kept;
    done
}

fn tidy() {
    for (who, choice) in CHOICE.iter().enumerate() {
        let (done, arms) = {
            let mut choice = held(choice);
            if choice.gone.is_empty() && choice.arms_gone.is_empty() {
                continue;
            }
            let (now, frame) = (Instant::now(), crate::queue::presented());
            (finished(&mut choice.gone, now, frame), finished(&mut choice.arms_gone, now, frame))
        };
        if !done.is_empty() || !arms.is_empty() {
            tracing::info!(who, models = done.len(), arms = arms.len(), "dibujo propio: let go");
        }
    }
}

fn made(who: usize) -> Option<Arc<Made>> {
    let mut choice = held(&CHOICE[who]);
    if who == 0 && !choice.begun {
        choice.begun = true;
        match setting("MODELO") {
            Some(path) if !path.is_empty() => _ = choice.want(who, path, 1.0),
            _ => tracing::info!("dibujo propio: LARP_DIBUJO_MODELO names no model, none until one is chosen"),
        }
    }
    choice.now.clone()
}

fn sound(file: &[u8]) -> Option<u32> {
    let word = |i: usize| file.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if file.get(..4)? != b"DPM4" || word(1)? != 4 || word(10)? as usize != file.len() {
        return None;
    }
    let (indices, vertices, side) = (word(2)?, word(3)?, word(8)?);
    if !(side.is_power_of_two() && (1024..=4096).contains(&side)) {
        return None;
    }
    let inside = |at: u32, count: u32, size: u64| {
        let end = u64::from(count).checked_mul(size).and_then(|all| all.checked_add(at.into()));
        at >= 96 && at % 4 == 0 && end.is_some_and(|end| end <= file.len() as u64)
    };
    let texture = (4 * u64::from(side).pow(2) - 1) / 3 * 4;
    if !(indices % 3 == 0
        && indices > 0
        && inside(word(4)?, indices, 4)
        && inside(word(5)?, vertices, 40)
        && inside(word(6)?, 1, texture)
        && inside(word(7)?, 1, texture))
    {
        return None;
    }
    let (gestures, which, entries) = (word(16)?, word(17)?, word(19)?);
    if !((1..=GESTURES as u32).contains(&gestures)
        && inside(which, vertices, 4)
        && inside(word(18)?, entries, u64::from(gestures) * 24)
        && (0..vertices as usize).all(|v| word(which as usize / 4 + v).is_some_and(|e| e <= entries)))
    {
        return None;
    }
    let first = word(4)? as usize / 4;
    (0..indices as usize).all(|i| word(first + i).is_some_and(|v| v < vertices)).then_some(indices)
}

fn list_of(file: &[u8], indices: u32, address: u64) -> D3D12_INDEX_BUFFER_VIEW {
    let at = u32::from_le_bytes([file[16], file[17], file[18], file[19]]);
    D3D12_INDEX_BUFFER_VIEW { BufferLocation: address + u64::from(at), SizeInBytes: indices * 4, Format: DXGI_FORMAT_R32_UINT }
}

static SERIAL: AtomicU32 = AtomicU32::new(1);

fn rig(file: &[u8]) -> Option<Rig> {
    const WORDS: usize = 16;
    let word = |i: usize| file.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let float = |i: usize| word(i).map(f32::from_bits).filter(|v| v.is_finite());
    let (count, start) = (word(11)? as usize, word(12)? as usize);
    let (swing, swing_at) = (word(20)? as usize, word(21)? as usize);
    if swing > BONES || (swing > 0 && (swing_at % 4 != 0 || swing_at < 96 || swing_at.checked_add(swing * 32)? > file.len())) {
        return None;
    }
    if !(1..=BONES - FACE_ROWS).contains(&(count + swing)) || count == 0 || start % 4 != 0 || start.checked_add(count * WORDS * 4)? > file.len() {
        return None;
    }
    let (mut ids, mut bones) = (Vec::new(), Vec::new());
    for i in 0..count {
        let at = start / 4 + i * WORDS;
        let parent = match word(at + 1)? {
            u32::MAX if i == 0 => None,
            p if (p as usize) < i => Some(p as usize),
            _ => return None,
        };
        let four = |from: usize| Some([float(from)?, float(from + 1)?, float(from + 2)?, float(from + 3)?]);
        ids.push(word(at)?);
        bones.push(Bone { parent, at: [float(at + 2)?, float(at + 3)?, float(at + 4)?], rest: [turn(four(at + 5)?), turn(four(at + 9)?)] });
    }
    let find = |name: &str| ids.iter().position(|&id| id == joaat(name));
    let pair = |part: &str| Some([find(&format!("skel_l_{part}"))?, find(&format!("skel_r_{part}"))?]);
    let legs = [pair("thigh")?, pair("calf")?];
    let arms = pair("upperarm").zip(pair("hand")).map(|(shoulders, wrists)| [shoulders, wrists]);
    let grips = (|| Some([pair("forearm")?, pair("finger11")?, pair("finger21")?, pair("finger41")?, pair("finger01")?]))();
    let feet = pair("foot").zip(pair("toe0")).map(|(ankles, toes)| [ankles, toes]);
    let head = find("skel_head");
    let long = |a: usize, b: usize| apart(bones[a].at, bones[b].at);
    let size = Size {
        arm: arms.zip(grips).map_or(1.0, |([s, w], [e, ..])| (long(s[0], e[0]) + long(e[0], w[0])) / FOUND_WITH.arm).clamp(0.5, 1.5),
        across: arms.map_or(1.0, |[s, _]| long(s[0], s[1]) / FOUND_WITH.across).clamp(0.5, 1.5),
        palm: grips.map_or(1.0, |[_, index, _, little, _]| long(index[0], little[0]) / FOUND_WITH.palm).clamp(0.5, 1.5),
    };
    let leg = long(legs[0][0], legs[1][0]) + feet.map_or(0.0, |[ankles, _]| long(legs[1][0], ankles[0]));
    let (vertices, first) = (word(3)? as usize, word(5)? as usize / 4);
    if !(0..vertices).all(|v| word(first + v * 10 + 8).is_some_and(|w| w.to_le_bytes().iter().all(|&b| usize::from(b) < count + swing))) {
        return None;
    }
    let mut body = Vec::new();
    for (a, b, thick) in [
        ("skel_head", "skel_head", 0.085),
        ("skel_spine5", "skel_spine1", 0.10),
        ("skel_l_thigh", "skel_l_calf", 0.085),
        ("skel_r_thigh", "skel_r_calf", 0.085),
        ("skel_l_calf", "skel_l_foot", 0.06),
        ("skel_r_calf", "skel_r_foot", 0.06),
    ] {
        if let (Some(a), Some(b)) = (find(a), find(b)) {
            body.push(Limb { ends: [a, b], thick: thick * size.across });
        }
    }
    let mut strands: Vec<Strand> = Vec::with_capacity(swing);
    let mut deep: Vec<usize> = Vec::with_capacity(swing);
    let mut kinds: Vec<u32> = Vec::with_capacity(swing);
    for i in 0..swing {
        let w = swing_at / 4 + i * 8;
        let parent = word(w)? as usize;
        if parent >= count + i {
            return None;
        }
        let three = |from: usize| Some([float(from)?, float(from + 1)?, float(from + 2)?]);
        let (at, tip) = (three(w + 1)?, three(w + 4)?);
        if !(0.005..leg.max(0.5)).contains(&apart(at, tip)) {
            return None;
        }
        let (root, depth) = if parent < count { (parent, 0) } else { (strands[parent - count].root, deep[parent - count] + 1) };
        let far = |p: [f32; 3], l: &Limb| apart(p, nearest(p, bones[l.ends[0]].at, bones[l.ends[1]].at));
        let middle = std::array::from_fn(|k| (at[k] + tip[k]) / 2.0);
        let clear = body.iter().map(|l| [far(middle, l), far(tip, l)]).collect();
        deep.push(depth);
        kinds.push(word(w + 7)?);
        strands.push(Strand { parent, root, at, tip, deep: depth, sway: sway(kinds[i], depth, 1), stirs: None, clear });
    }
    let mut line: Vec<usize> = deep.iter().map(|d| d + 1).collect();
    for i in (0..swing).rev() {
        if let Some(above) = strands[i].parent.checked_sub(count) {
            line[above] = line[above].max(line[i]);
        }
    }
    for (i, strand) in strands.iter_mut().enumerate() {
        strand.sway = sway(kinds[i], deep[i], line[i]);
    }
    enliven(&mut strands, &kinds, head.map(|h| (h, bones[h].at)));
    let beside = arms.zip(grips).and_then(|([shoulders, wrists], [elbows, ..])| {
        let under = |mut b: usize| loop {
            if shoulders.contains(&b) || Some(b) == head {
                break true;
            }
            match bones[b].parent {
                Some(p) => b = p,
                None => break false,
            }
        };
        let theirs: Vec<bool> = (0..count).chain(strands.iter().map(|s| s.root)).map(under).collect();
        let high = ["skel_spine3", "skel_spine5", "skel_l_clavicle", "skel_r_clavicle"].map(find);
        let cape = |of: usize| of >= count && high.contains(&Some(strands[of - count].root));
        let (mut firm, mut loose) = (Vec::new(), Vec::new());
        for v in 0..vertices {
            let at = first + v * 10;
            let (of, weights) = (word(at + 8)?.to_le_bytes(), word(at + 9)?.to_le_bytes());
            let most = usize::from(of[(0..4).max_by_key(|&i| weights[i])?]);
            if !theirs[most] {
                let p = [float(at)?, float(at + 1)?, float(at + 2)?];
                if cape(most) { loose.push(p) } else { firm.push(p) }
            }
        }
        let long = size.arm * FOUND_WITH.arm;
        let beside = |points: &mut dyn Iterator<Item = [f32; 3]>| hanging(bones[shoulders[0]].at, long, points);
        let least = beside(&mut firm.iter().copied());
        let most = beside(&mut firm.iter().chain(&loose).copied())?.max(least.unwrap_or(0.0));
        let least = least.unwrap_or(0.03);
        let limbs = [0, 1].map(|a| [shoulders[a], elbows[a], wrists[a]].map(|b| bones[b].at));
        Some(under_a_cape(&limbs, SLEEVE[0] * size.arm, &loose, least, most))
    });
    let thigh = [float(13)?, float(14)?];
    let hips = [float(start / 4 + 13)?, float(start / 4 + 14)?];
    (thigh[0] > 0.1 && thigh[1] > 0.1).then_some(Rig { serial: SERIAL.fetch_add(1, Relaxed), ids, bones, thigh, hips, floor: float(15)?, size, legs, feet, arms, beside, grips, head, strands, body })
}

fn hanging(shoulder: [f32; 3], long: f32, points: impl Iterator<Item = [f32; 3]>) -> Option<f32> {
    const BANDS: usize = 8;
    const FROM: f32 = 0.5;
    const TO: f32 = 1.38;
    let mut bands: [Vec<f32>; BANDS] = std::array::from_fn(|_| Vec::new());
    let mut any = false;
    for p in points {
        let down = shoulder[2] - p[2];
        let part = down / long;
        if (p[1] - shoulder[1]).abs() >= 0.16 * long || !(0.35..TO).contains(&part) {
            continue;
        }
        any = true;
        let thick = SLEEVE[0] + (SLEEVE[1] - SLEEVE[0]) * part.min(1.0);
        let angle = (p[0].abs() + thick * long / FOUND_WITH.arm - shoulder[0].abs()).atan2(down);
        if part >= FROM && angle > 0.0 {
            bands[(((part - FROM) / (TO - FROM) * BANDS as f32) as usize).min(BANDS - 1)].push(angle);
        }
    }
    let mut asked: Vec<f32> = bands
        .iter_mut()
        .filter(|band| band.len() > 5)
        .map(|band| {
            band.sort_by(f32::total_cmp);
            band[(band.len() - 1) * 3 / 4]
        })
        .collect();
    if asked.is_empty() {
        let mut all: Vec<f32> = bands.iter().flatten().copied().collect();
        all.sort_by(f32::total_cmp);
        asked.extend(all.get(all.len().saturating_sub(1) * 3 / 4));
    }
    asked.sort_by(f32::total_cmp);
    let angle = asked.len().checked_sub(2).or(asked.len().checked_sub(1)).map_or(0.0, |i| asked[i]);
    any.then(|| angle.clamp(0.03, WIDEST))
}

fn under_a_cape(limbs: &[[[f32; 3]; 3]; 2], thick: f32, cape: &[[f32; 3]], least: f32, most: f32) -> f32 {
    const STEP: f32 = 0.0175;
    const MORE: f32 = 0.002;
    if cape.is_empty() || least >= most {
        return most;
    }
    let deep = |angle: f32| -> f32 {
        let mut near = f32::MAX;
        for &[shoulder, elbow, wrist] in limbs {
            let out = if shoulder[0] < 0.0 { -1.0 } else { 1.0 };
            let way = less(wrist, shoulder);
            let (s, c) = ((angle - (way[0] * out).atan2(-way[2])) * out).sin_cos();
            let put = |p: [f32; 3]| {
                let v = less(p, shoulder);
                [shoulder[0] + c * v[0] - s * v[2], p[1], shoulder[2] + s * v[0] + c * v[2]]
            };
            let (e, w) = (put(elbow), put(wrist));
            let past = 0.38 * apart(wrist, shoulder) / apart(wrist, elbow).max(1e-3);
            let hand = along(w, less(w, e), past);
            let from = along(shoulder, less(e, shoulder), 0.35);
            for p in cape {
                for (a, b) in [(from, e), (e, w), (w, hand)] {
                    near = near.min(apart(*p, nearest(*p, a, b)));
                }
            }
        }
        (thick - near).max(0.0)
    };
    let allowed = deep(most) + MORE;
    let mut angle = least;
    while angle < most && deep(angle) > allowed {
        angle += STEP;
    }
    angle.min(most)
}

fn joaat(name: &str) -> u32 {
    let mut h = 0u32;
    for b in name.bytes() {
        h = h.wrapping_add(b.into());
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES, size: u64) -> windows::core::Result<ID3D12Resource> {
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
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: live descriptions; the out pointer is ours.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made)? };
    made.ok_or_else(windows::core::Error::empty)
}

fn uploaded(device: &ID3D12Device, file: &[u8]) -> windows::core::Result<ID3D12Resource> {
    let size = file.len() as u64;
    let upload = buffer(device, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, size)?;
    let model = buffer(device, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON, size)?;
    // SAFETY: the mapping holds `file.len()` bytes; every object lives until
    // the wait below has seen the copy done.
    unsafe {
        let mut at = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut at))?;
        std::ptr::copy_nonoverlapping(file.as_ptr(), at.cast::<u8>(), file.len());
        upload.Unmap(0, None);
        let queue: ID3D12CommandQueue =
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
        list.CopyBufferRegion(&model, 0, &upload, 0, file.len() as u64);
        list.Close()?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&list)?)]);
        queue.Signal(&fence, 1)?;
        fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default())?;
        device.GetDeviceRemovedReason()?;
    }
    Ok(model)
}

fn make(device: &ID3D12Device, file: &[u8]) -> windows::core::Result<Made> {
    use windows::core::s;
    let torn = || windows::core::Error::new(windows::Win32::Foundation::E_INVALIDARG, "not a whole model");
    let indices = sound(file).ok_or_else(torn)?;
    let rig = rig(file).ok_or_else(torn)?;
    let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
    let ps = crate::host::compile(SOURCE, s!("texel"), s!("ps_5_1"))?;
    let root = crate::host::root_signature_from_params(
        device,
        &[
            crate::host::root_param_constants(0, CONSTANTS),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
        ],
    )?;
    let (pipeline, behind, both, shade) = {
        let mut blend = D3D12_BLEND_DESC { IndependentBlendEnable: true.into(), ..Default::default() };
        let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
        for (i, &format) in FORMATS.iter().enumerate() {
            formats[i] = DXGI_FORMAT(format);
            blend.RenderTarget[i].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        }
        let face = D3D12_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D12_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
            StencilPassOp: D3D12_STENCIL_OP_REPLACE,
            StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        };
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer to a live root signature; the
            // description does not release it.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code(&vs),
            PS: code(&ps),
            BlendState: blend,
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_BACK,
                FrontCounterClockwise: true.into(),
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_GREATER,
                StencilEnable: true.into(),
                StencilReadMask: 0xff,
                StencilWriteMask: 0xff,
                FrontFace: face,
                BackFace: face,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: FORMATS.len() as u32,
            RTVFormats: formats,
            DSVFormat: DXGI_FORMAT(DEPTH_FORMAT),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let shade = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            PS: Default::default(),
            BlendState: Default::default(),
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                FrontCounterClockwise: true.into(),
                DepthBias: 0,
                DepthBiasClamp: 0.003,
                SlopeScaledDepthBias: 2.265625,
                DepthClipEnable: false.into(),
                ..Default::default()
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS,
                ..Default::default()
            },
            NumRenderTargets: 0,
            RTVFormats: [DXGI_FORMAT_UNKNOWN; 8],
            DSVFormat: DXGI_FORMAT(SHADE_FORMAT),
            // SAFETY: a borrowed pointer, as above.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code(&vs),
            SampleMask: u32::MAX,
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // SAFETY: the descriptions point at data live through the calls.
        unsafe {
            let front = device.CreateGraphicsPipelineState(&desc)?;
            desc.RasterizerState.CullMode = D3D12_CULL_MODE_FRONT;
            let behind = device.CreateGraphicsPipelineState(&desc)?;
            desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
            (front, behind, device.CreateGraphicsPipelineState(&desc)?, device.CreateGraphicsPipelineState(&shade)?)
        }
    };
    let model = uploaded(device, file)?;
    // SAFETY: a live buffer.
    let address = unsafe { model.GetGPUVirtualAddress() };
    let list = list_of(file, indices, address);
    Ok(Made { root, pipeline, behind, both, shade, _model: model, address, indices, list, arm: Mutex::new(None), rig, palettes: Palettes::new(device)? })
}

pub(crate) fn draw(list: &HostList, words: &[u32], size: [u32; 2], stencil: Option<u32>, targets: &[usize]) -> Option<bool> {
    let eye = Eye::of(words)?;
    let any = (0..MANY).fold(false, |any, who| draw_of(who, &list.list, eye, size, stencil) || any);
    if any {
        list.note_gpu_work();
        note_into(eye, size, targets);
    }
    Some(any)
}

fn draw_of(who: usize, l: &ID3D12GraphicsCommandList, eye: Eye, size: [u32; 2], stencil: Option<u32>) -> bool {
    let Some(made) = made(who) else {
        if who == 0 {
            tally(|| "draw: no model (yet)".into());
        }
        return false;
    };
    let Some(shot) = shot(who, eye, &made) else {
        tally(|| format!("draw{}: no fresh position from the addon, or too far from the camera", whose(who)));
        return false;
    };
    let bits = VECTOR_SCALE.load(Relaxed);
    let vector_scale = [f32::from_bits((bits >> 32) as u32), f32::from_bits(bits as u32)];
    // SAFETY: an open list with the pass's targets bound.
    unsafe {
        record(l, &made, &shot, size, vector_scale, if shot.own && who == 0 { depths() } else { [0.0, 1.0] });
        recorded(who, shot.bones, windows::core::Interface::as_raw(l) as usize);
        l.OMSetStencilRef(stencil.unwrap_or(0));
    }
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let drawn = DRAWN.fetch_add(1, Relaxed) + 1;
    if drawn.is_power_of_two() {
        tracing::info!(
            who,
            drawn,
            frame = crate::queue::presented(),
            ?size,
            eye = ?shot.eye.at,
            stand = ?shot.stand.at,
            ?vector_scale,
            title_stencil = ?stencil,
            "dibujo propio: model recorded"
        );
    }
    true
}

unsafe fn record(l: &ID3D12GraphicsCommandList, made: &Made, shot: &Shot, size: [u32; 2], vector_scale: [f32; 2], depths: [f32; 2]) {
    // SAFETY: the caller's.
    unsafe {
        l.SetGraphicsRootSignature(&made.root);
        l.SetGraphicsRootShaderResourceView(1, made.address);
        l.SetGraphicsRootShaderResourceView(2, shot.bones);
        l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        l.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size[0] as f32, Height: size[1] as f32, MinDepth: depths[0], MaxDepth: depths[1] }]);
        l.RSSetScissorRects(&[RECT { left: 0, top: 0, right: size[0] as i32, bottom: size[1] as i32 }]);
        let from = |stand: &Stand, eye: &Eye| -> [f32; 3] { std::array::from_fn(|i| stand.at[i] - eye.at[i]) };
        let (eye_before, before) = &shot.before;
        let (stencil, lift) = LIGHTS[LIGHT.load(Relaxed) as usize % LIGHTS.len()];
        let tried = tried_for(shot.place.who);
        let mut constants = Constants {
            clip: shot.eye.clip,
            clip_before: eye_before.clip,
            centre: from(&shot.stand, &shot.eye),
            bones: made.rig.rows() as u32,
            centre_before: from(before, eye_before),
            farther: 0.0,
            jitter: shot.eye.jitter,
            jitter_before: eye_before.jitter,
            vector_scale,
            lift,
            roughen: tried.roughen,
            margin: tried.margin,
            listed: marked(shot.place.who, &tried),
            skin: tried.skin,
            soft: tried.soft,
            vivid: tried.vivid,
            rim: tried.rim,
            sun: sunlit(),
            head: made.rig.head.filter(|h| *h < shot.palette.len()).map_or([1e6; 3], |h| {
                let own = moved(&shot.palette[h], along(made.rig.bones[h].at, ROUND, 1.0));
                along(from(&shot.stand, &shot.eye), own, 1.0)
            }),
        };
        l.OMSetStencilRef(stencil);
        let twice = [(&made.pipeline, 0.0), (&made.behind, LINING)];
        let once = [(&made.both, 0.0)];
        for &(pipeline, farther) in if tried.once { &once[..] } else { &twice[..] } {
            constants.farther = farther;
            l.SetPipelineState(pipeline);
            l.SetGraphicsRoot32BitConstants(0, CONSTANTS, std::ptr::from_ref(&constants).cast(), 0);
            go_through(l, made, tried.listed);
        }
        if shot.place.arm != 0 {
            (constants.farther, constants.head) = (0.0, [1e6; 3]);
            l.SetPipelineState(&made.both);
            l.SetGraphicsRoot32BitConstants(0, CONSTANTS, std::ptr::from_ref(&constants).cast(), 0);
            record_arm(l, made, shot.place.arm, tried.listed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Vec<u32> {
        let (s, c) = 0.6f32.sin_cos();
        let r = [[c, 0.0, s], [s, 0.0, -c], [0.0, 1.0, 0.0]];
        let mut w = vec![0f32; VIEW_WORDS];
        for i in 0..3 {
            for j in 0..3 {
                w[i * 4 + j] = r[i][j];
                w[32 + j * 4 + i] = r[i][j];
            }
        }
        (w[15], w[47]) = (1.0, 1.0);
        (w[16], w[21], w[24], w[25], w[26], w[27], w[30]) = (1.21875, 2.16667, -0.00071, 0.00084, 0.00001, -1.0, 0.05);
        (w[48], w[49], w[50], w[51]) = (469.8593, -1242.5402, -8.68886, 1.0);
        w.iter().map(|v| v.to_bits()).collect()
    }

    fn seen(eye: &Eye, p: [f32; 3]) -> [f32; 4] {
        let v = [p[0], p[1], p[2], 1.0];
        std::array::from_fn(|j| (0..4).map(|i| v[i] * eye.clip[i][j]).sum())
    }

    #[test]
    fn a_point_ahead_lands_in_the_middle_with_inverted_depth() {
        let w = words();
        let eye = Eye::of(&w).expect("view constants");
        assert_eq!(eye.at, [-469.8593, 1242.5402, 8.68886]);
        let ahead: [f32; 3] = std::array::from_fn(|i| -4.0 * f32::from_bits(w[i * 4 + 2]));
        let c = seen(&eye, ahead);
        assert!((c[3] - 4.0).abs() < 1e-4, "{c:?}");
        assert!((c[0] / c[3] + eye.jitter[0]).abs() < 1e-5 && (c[1] / c[3] + eye.jitter[1]).abs() < 1e-5, "{c:?}");
        assert!((c[2] / c[3] - 0.05 / 4.0).abs() < 1e-4, "{c:?}");
    }

    #[test]
    fn the_sun_sees_who_stands_in_its_map() {
        let z = unit([0.51595, -0.31178, 0.79786]).unwrap();
        let x = unit([z[1], -z[0], 0.0]).unwrap();
        let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
        let mut w = [0f32; VIEW_WORDS];
        for (j, axis) in [x, y, z].iter().enumerate() {
            for i in 0..3 {
                w[i * 4 + j] = axis[i];
                w[32 + j * 4 + i] = axis[i];
            }
        }
        (w[15], w[47], w[16], w[21], w[26], w[30], w[31], w[51]) = (1.0, 1.0, 0.030105, 0.030105, -0.0047674, 0.71703, 1.0, 1.0);
        (w[48], w[49], w[50]) = (487.92, -1234.5, -7.3);
        let bits = |w: &[f32]| w.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let sun = Sun::of(&bits(&w)).unwrap();
        let at = [-487.92, 1234.5, 7.3];
        assert!(apart(sun.at, at) < 1e-3 && Eye::of(&bits(&w)).is_none());
        assert!(sun.sees(at) && sun.sees(along(at, x, 32.0)) && !sun.sees(along(at, x, 36.0)));
        let depth = |p: [f32; 3]| { let d = less(p, sun.at); (0..3).map(|i| d[i] * sun.clip[i][2]).sum::<f32>() + sun.clip[3][2] };
        assert!((depth(at) - 0.71703).abs() < 1e-4 && (depth(at) - depth(along(at, z, 10.0)) - 0.047674).abs() < 1e-4);
        assert!(apart(sun.up().unwrap(), z) < 1e-4);
        assert!(Sun::of(&words()).is_none());
        w[31] = 0.0;
        assert!(Sun::of(&bits(&w)).is_none());
    }

    #[test]
    fn the_camera_goes_where_it_is_asked_to() {
        let (none, some) = ([0.0; 3], [0.0, 0.0, -0.75]);
        assert_eq!((camera_goes(Some(true)), camera_goes(Some(false)), below()), (None, None, 0.0));
        ask_camera(true, some);
        ask_camera(false, [0.1, 0.0, -0.5]);
        assert_eq!((camera_goes(Some(true)), below()), (Some(some), 0.75));
        assert_eq!((camera_goes(Some(false)), below()), (Some([0.1, 0.0, -0.5]), 0.0));
        assert_eq!((camera_goes(Some(true)), below()), (Some(some), 0.75));
        assert!(camera_asked());
        assert_eq!((camera_goes(None), below()), (None, 0.0));
        for bad in [none, [f32::NAN, 0.0, 0.0], [0.0, f32::INFINITY, 0.0], [0.0, 0.0, -40.0]] {
            ask_camera(true, some);
            ask_camera(true, bad);
            assert_eq!((camera_goes(Some(true)), below()), (None, 0.0), "{bad:?}");
        }
        *held(&ASKED[1]) = Some((some, Instant::now() - ASKS));
        assert_eq!((camera_goes(Some(true)), below()), (None, 0.0));
        ask_camera(false, none);
        assert_eq!(camera_goes(Some(false)), None);
        assert!(!camera_asked());
    }

    #[test]
    fn what_is_in_front_of_all_is_found() {
        let none = || String::new();
        INSIDE.store(true, Relaxed);
        for (from, seen, wanted) in [
            (2, [0.9, 1.0], [0.0, 1.0]),
            (1, [0.0, 1.0], [0.0, 1.0]),
            (1, [0.0, 0.0], [0.0, 1.0]),
            (1, [0.9, 1.0], [0.9, 1.0]),
            (1, [0.0, 1.0], [0.9, 1.0]),
            (1, [0.5, 1.0], [0.9, 1.0]),
        ] {
            WATCH.store(from, Relaxed);
            look(seen, &[words()], &none, &none);
            assert_eq!(depths(), wanted, "{from} {seen:?}");
        }
        INSIDE.store(false, Relaxed);
        assert_eq!(depths(), [0.0, 1.0]);
        WATCH.store(0, Relaxed);
        NEAR.store(0, Relaxed);
    }

    #[test]
    fn other_constants_are_refused() {
        let good = words();
        for (at, v) in [(27, 0.0f32), (30, 0.0), (0, 3.0), (31, 1.0), (24, 0.5)] {
            let mut w = good.clone();
            w[at] = v.to_bits();
            assert!(Eye::of(&w).is_none(), "word {at}");
        }
        assert!(Eye::of(&good[..40]).is_none());
    }

    fn small() -> (Vec<u8>, usize, usize) {
        let side = 1024u32;
        let texture = (4 * side * side - 1) / 3 * 4;
        let (index, vertex, colour) = (96, 96 + 12, 96 + 12 + 120);
        let which = colour + 2 * texture;
        let total = which + 12 + 24;
        let mut file = vec![0u8; total as usize];
        file[..4].copy_from_slice(b"DPM4");
        let words = [4, 3, 3, index, vertex, colour, colour + texture, side, 11, total].into_iter().enumerate().map(|(i, v)| (i + 1, v));
        for (i, v) in words.chain([(16, 1), (17, which), (18, which + 12), (19, 1)]) {
            file[i * 4..4 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        (file, index as usize, which as usize)
    }

    #[test]
    fn a_torn_model_is_refused() {
        let (mut file, index, which) = small();
        assert_eq!(sound(&file), Some(3));
        assert_eq!(sound(&file[..file.len() - 1]), None);
        for (at, good, bad) in [(which, 1, 2), (64, 1, 2), (64, 1, 25)] {
            file[at] = bad;
            assert_eq!(sound(&file), None);
            file[at] = good;
            assert_eq!(sound(&file), Some(3));
        }
        file[index] = 3;
        assert_eq!(sound(&file), None);
    }

    #[test]
    fn a_header_that_lies_is_refused() {
        let (mut file, ..) = small();
        for n in 0..=96 {
            let mut cut = file[..n].to_vec();
            assert!(sound(&cut).is_none() && rig(&cut).is_none(), "{n} bytes");
            if n >= 44 {
                cut[40..44].copy_from_slice(&(n as u32).to_le_bytes());
                assert!(sound(&cut).is_none() && rig(&cut).is_none(), "{n} bytes, as it says");
            }
        }
        const MUCH: u32 = u32::MAX;
        const FAR_OFF: u32 = u32::MAX - 3;
        let lies = [(8usize, 0u32), (8, 1536), (8, 512), (8, 8192), (8, 1 << 31), (8, MUCH), (2, MUCH), (3, MUCH), (16, MUCH), (19, MUCH)];
        for (i, lie) in lies.into_iter().chain([4usize, 5, 6, 7, 17, 18].map(|i| (i, FAR_OFF))) {
            let was: [u8; 4] = file[i * 4..4 + i * 4].try_into().unwrap();
            file[i * 4..4 + i * 4].copy_from_slice(&lie.to_le_bytes());
            assert_eq!(sound(&file), None, "word {i}: {lie}");
            file[i * 4..4 + i * 4].copy_from_slice(&was);
            assert_eq!(sound(&file), Some(3));
        }
    }

    #[test]
    fn bones_that_lie_are_refused() {
        let Some(mut file) = file() else { return };
        assert!(rig(&file).is_some());
        for i in [11usize, 12, 20, 21] {
            let was: [u8; 4] = file[i * 4..4 + i * 4].try_into().unwrap();
            for lie in [u32::MAX, u32::MAX - 3] {
                file[i * 4..4 + i * 4].copy_from_slice(&lie.to_le_bytes());
                assert!(rig(&file).is_none(), "word {i}: {lie}");
            }
            file[i * 4..4 + i * 4].copy_from_slice(&was);
        }
        assert!(rig(&file).is_some());
    }

    #[test]
    fn only_a_file_of_some_size_is_read() {
        let folder = env!("CARGO_MANIFEST_DIR");
        let there = format!("{folder}/Cargo.toml");
        let size = std::fs::metadata(&there).unwrap().len();
        assert_eq!(whole_file(&there, size).unwrap().len() as u64, size);
        assert!(whole_file(&there, size - 1).unwrap_err().contains("more than"));
        assert_eq!(whole_file(folder, MOST).unwrap_err(), "not a file");
        assert!(whole_file(&format!("{folder}/no-such-model.dpm"), MOST).is_err());
        assert!(whole_file("", MOST).is_err());
    }

    #[test]
    fn a_model_that_cannot_be_says_so() {
        assert_eq!(attempt(|| Ok(1)), Ok(1));
        assert_eq!(attempt::<u32>(|| Err("torn".into())), Err("torn".to_owned()));
        assert_eq!(attempt::<u32>(|| panic!("bone {}", 3)), Err("panic: bone 3".to_owned()));
        let mut choice = Choice::new();
        choice.failed();
        assert_eq!(choice.state, 4);
        assert_eq!(same_bones(&[1, 2, 3], &[1, 2, 3]), Ok(()));
        let e = same_bones(&[1, 2, 3], &[1, 2]).unwrap_err();
        assert!(e.contains("3 expected, 2 in this one, the first 2 alike"), "{e}");
        assert!(same_bones(&[1, 2, 3], &[1, 3, 2]).unwrap_err().contains("the first 1 alike"));
    }

    #[test]
    fn a_model_is_let_go_of_once_the_card_is_done() {
        let (begun, second) = (Instant::now(), Duration::from_secs(1));
        let mut gone = vec![(begun, 1000, Arc::new("one")), (begun + second * 30, 1600, Arc::new("two"))];
        assert!(finished(&mut gone, begun - second, 9000).is_empty());
        assert!(finished(&mut gone, begun + second * 10, 9000).is_empty());
        assert!(finished(&mut gone, begun + second * 20, 1120).is_empty());
        let other = gone[0].2.clone();
        assert!(finished(&mut gone, begun + second * 20, 9000).is_empty());
        drop(other);
        assert_eq!(gone.len(), 2);
        let names = |done: Vec<(Instant, u64, Arc<&'static str>)>| done.iter().map(|d| *d.2).collect::<Vec<_>>();
        assert_eq!(names(finished(&mut gone, begun + second * 11, 1121)), ["one"]);
        assert_eq!(names(finished(&mut gone, begun + second * 41, 1721)), ["two"]);
        assert!(gone.is_empty());
    }

    #[test]
    fn a_face_blinks_looks_about_and_speaks() {
        let (mut blinks, mut shut, mut looked) = (0, 0.0, 0.0f32);
        for i in 0..60 * 100 {
            let t = f64::from(i) * 0.01;
            let face = faces(t, 0.0, 0.0);
            assert!(face.iter().all(|v| (-1.0..=1.0).contains(v)), "{t}: {face:?}");
            blinks += i32::from(face[CLOSE] == 1.0 && shut < 1.0);
            assert!((face[CLOSE] - shut).abs() < 0.2, "{t}");
            (shut, looked) = (face[CLOSE], looked.max(face[LOOK[0]].abs()));
            assert!(VOWELS.iter().all(|&v| face[v] == 0.0));
            let open: f32 = VOWELS.iter().map(|&v| faces(t, 0.0, 0.7)[v]).sum();
            assert!((open - 0.7).abs() < 1e-5);
            assert_eq!(LOOK.map(|l| faces(t, 1.0, 0.0)[l]), [0.0; 2]);
        }
        assert!((12..=24).contains(&blinks), "{blinks} blinks a minute");
        assert!(looked > 0.3);
    }

    #[test]
    fn a_given_face_is_worn_over_the_own() {
        let mut face = [0.0; GIVEN_ROOM];
        (face[2], face[SMILE], face[11]) = (0.8, 0.5, 0.6);
        let mut given = Given { face, much: 1.0, what: BLINKS, said: 0.0, at: Some(Instant::now()) };
        let mut own: Face = [0.0; GESTURES];
        (own[CLOSE], own[STERN], own[LOOK[0]], own[3]) = (1.0, 0.3, 0.4, 0.5);
        let on = given.over(own, 0.0, 0.0);
        assert_eq!((on[CLOSE], on[2], on[3], on[SMILE], on[STERN], on[11], on[LOOK[0]]), (1.0, 0.8, 0.0, 0.5, 0.0, 0.6, 0.4));
        (given.what, given.said) = (PHRASE, 1.0);
        let on = given.over(own, 0.5, 0.0);
        assert_eq!((on[CLOSE], on[2], on[3]), (0.0, 0.0, 0.5));
        (given.what, given.said) = (SINGS, 0.0);
        assert_eq!(given.over(own, 1.0, 0.0)[2], 0.8);
        assert_eq!(given.over(own, 0.0, 1.0), own);
        given.much = 0.0;
        assert_eq!(given.over(own, 0.0, 0.0), own);
        (given.much, given.at) = (1.0, Instant::now().checked_sub(std::time::Duration::from_secs(1)));
        assert_eq!(given.over(own, 0.0, 0.0), own);
        given.at = Some(Instant::now());
        given.face = [1.0; GIVEN_ROOM];
        for what in 0..8 {
            (given.what, given.said) = (what, f32::from(what & PHRASE != 0));
            let on = given.over([1.0; GESTURES], 1.0, 0.0);
            assert!(on.iter().all(|v| (0.0..=1.0).contains(v)), "{what}");
            assert!(on[LOWER] <= 1.0 - 0.7 * on[CLOSE] + 1e-6, "{what}");
        }
    }

    #[test]
    fn a_mouth_follows_the_jaw_or_speaks_by_itself() {
        let new = || Mouth { jaw: None, speaks: false, shut: f32::MAX, spoke: 0.0, voice: 0.0, open: 0.0, at: 0.0 };
        let run = |mouth: &mut Mouth, from: f64, jaw: &dyn Fn(f64) -> Option<f32>| -> (f32, f32) {
            let (mut most, mut last) = (0.0f32, 0.0);
            for i in 0..75 {
                let t = from + f64::from(i) * 0.04;
                mouth.jaw = jaw(t);
                last = mouth.step(t);
                most = most.max(last);
            }
            (most, last)
        };
        let mut mouth = new();
        assert_eq!(run(&mut mouth, 1.0, &|_| Some(0.12)).0, 0.0);
        let (most, last) = run(&mut mouth, 4.0, &|t| Some(if t < 5.5 { 0.35 } else { 0.12 }));
        assert!(most > 0.7 && last < 0.05, "{most} {last}");
        let mut mouth = new();
        assert_eq!(run(&mut mouth, 1.0, &|t| Some(0.04 + 0.04 * (t * 3.0).sin() as f32)).0, 0.0);
        mouth.speaks = true;
        assert!(run(&mut mouth, 4.0, &|t| Some(0.065 + 0.065 * (t * 12.0).sin() as f32)).0 > 0.7);
        for jaw in [Some(0.12), None] {
            let mut mouth = new();
            mouth.speaks = true;
            assert!(run(&mut mouth, 1.0, &|_| jaw).0 > 0.3);
            mouth.speaks = false;
            assert_eq!(run(&mut mouth, 4.0, &|_| jaw).1, 0.0);
        }
    }

    fn times(a: &Turn, b: &Turn) -> Turn {
        std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
    }

    fn quaternion(m: &Turn) -> [f32; 4] {
        let q = [
            1.0 + m[0][0] - m[1][1] - m[2][2],
            1.0 - m[0][0] + m[1][1] - m[2][2],
            1.0 - m[0][0] - m[1][1] + m[2][2],
            1.0 + m[0][0] + m[1][1] + m[2][2],
        ];
        let most = (0..4).max_by(|&a, &b| q[a].total_cmp(&q[b])).unwrap();
        let (xy, xz, yz) = (m[0][1] + m[1][0], m[0][2] + m[2][0], m[1][2] + m[2][1]);
        let (wx, wy, wz) = (m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1]);
        let v = [[q[0], xy, xz, wx], [xy, q[1], yz, wy], [xz, yz, q[2], wz], [wx, wy, wz, q[3]]][most];
        v.map(|x| x / (2.0 * q[most].sqrt()))
    }

    #[rustfmt::skip]
    const JASON: [[f32; 3]; 51] = [
        [0.0, 0.0121, 0.0561], [0.0, 0.0189, 0.1180], [0.0, 0.0455, 0.2451], [0.0, 0.0747, 0.4213],
        [0.0, -0.0149, 0.6487], [0.0235, 0.0048, 0.4594], [0.1861, 0.0380, 0.4514], [0.4103, 0.0070, 0.2553],
        [0.5630, -0.1388, 0.1055], [0.0929, -0.0083, -0.0377], [0.1276, 0.0065, -0.4823], [0.1585, 0.0627, -0.9022],
        [0.1642, -0.0823, -0.9634], [0.5473, -0.1688, 0.0972], [0.5502, -0.2180, 0.0787], [0.5546, -0.2451, 0.0616],
        [0.5979, -0.2209, 0.0670], [0.6123, -0.2504, 0.0346], [0.6081, -0.2594, 0.0114], [0.6138, -0.2003, 0.0576],
        [0.6299, -0.2263, 0.0195], [0.6239, -0.2350, -0.0089], [0.6166, -0.1755, 0.0486], [0.6349, -0.1950, 0.0103],
        [0.6319, -0.2049, -0.0170], [0.6167, -0.1522, 0.0394], [0.6294, -0.1613, 0.0045], [0.6306, -0.1679, -0.0163],
        [-0.0235, 0.0048, 0.4594], [-0.1861, 0.0380, 0.4514], [-0.4103, 0.0070, 0.2553], [-0.5630, -0.1388, 0.1055],
        [-0.0929, -0.0083, -0.0377], [-0.1276, 0.0065, -0.4823], [-0.1585, 0.0627, -0.9022], [-0.1642, -0.0823, -0.9634],
        [-0.5473, -0.1688, 0.0972], [-0.5502, -0.2180, 0.0787], [-0.5546, -0.2451, 0.0616], [-0.5979, -0.2209, 0.0670],
        [-0.6123, -0.2504, 0.0346], [-0.6081, -0.2594, 0.0114], [-0.6138, -0.2003, 0.0576], [-0.6299, -0.2263, 0.0195],
        [-0.6239, -0.2350, -0.0089], [-0.6166, -0.1755, 0.0486], [-0.6349, -0.1950, 0.0103], [-0.6319, -0.2049, -0.0170],
        [-0.6167, -0.1522, 0.0394], [-0.6294, -0.1613, 0.0045], [-0.6306, -0.1679, -0.0163],
    ];

    fn posed(rig: &Rig, at: [f32; 3], big: f32, turns: &[(&str, [f32; 3], f32)]) -> Place {
        posed_as(rig, at, &|all| all.iter().map(|b| [b[0] * big, b[1] * big, rig.floor + (b[2] - rig.floor) * big]).collect(), turns)
    }

    fn jason(rig: &Rig, at: [f32; 3], turns: &[(&str, [f32; 3], f32)]) -> Place {
        posed_as(rig, at, &|_| JASON.to_vec(), turns)
    }

    fn posed_as(rig: &Rig, at: [f32; 3], places: &dyn Fn(Vec<[f32; 3]>) -> Vec<[f32; 3]>, turns: &[(&str, [f32; 3], f32)]) -> Place {
        let places = places(rig.bones.iter().map(|b| b.at).collect());
        let mut made: Vec<(Turn, [f32; 3])> = Vec::new();
        for (i, bone) in rig.bones.iter().enumerate() {
            let mut own: Turn = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            for (name, axis, degrees) in turns {
                if joaat(name) == rig.ids[i] {
                    let (s, c) = (degrees.to_radians() / 2.0).sin_cos();
                    own = turn([axis[0] * s, axis[1] * s, axis[2] * s, c]);
                }
            }
            made.push(match bone.parent {
                Some(p) => {
                    let arm = turned(&made[p].0, less(places[i], places[p]));
                    (times(&made[p].0, &own), std::array::from_fn(|k| made[p].1[k] + arm[k]))
                }
                None => (own, places[i]),
            });
        }
        let pose: Vec<[f32; 7]> = made
            .iter()
            .zip(&rig.bones)
            .map(|((t, p), bone)| {
                let q = quaternion(&times(t, &bone.rest[0]));
                [p[0] + at[0], p[1] + at[1], p[2] + at[2], q[0], q[1], q[2], q[3]]
            })
            .collect();
        assert!(whole(&pose, at));
        Place { who: 0, at, heading: std::f32::consts::PI, beside: [0.0; 2], pose: Some(pose.into()), hold: 0.0, hands: 1.0, back: 0.0, goes: 0.0, face: [0.0; GESTURES], arm: 0, tick: 1, told: Instant::now() }
    }

    fn file() -> Option<Vec<u8>> {
        std::env::var("LARP_DIBUJO_MODELO").ok().map(|path| std::fs::read(path).unwrap())
    }

    #[test]
    fn a_pose_moves_the_bones_and_stretches_nothing() {
        let Some(mut rig) = file().map(|f| rig(&f).unwrap()) else { return };
        let thigh = apart(rig.bones[rig.legs[0][0]].at, rig.bones[rig.legs[1][0]].at);
        let hip = rig.bones[rig.legs[0][0]].at[2] - rig.floor;
        let ankle = rig.ids.iter().position(|&id| id == joaat("skel_l_foot")).unwrap();
        let at = [1000.0, -500.0, 20.0];
        let close = |a: [f32; 3], b: [f32; 3], what: &str| assert!(apart(a, b) < 2e-3, "{what}: {a:?} {b:?}");
        let put = |m: &Move, p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3]) };
        for big in [1.0, 1.08] {
            rig.thigh = [thigh * big, thigh * big + 1.0];
            rig.hips = [rig.floor + hip * big; 2];
            let rest = posed(&rig, at, big, &[]);
            let still = rig.palette(&Place { pose: None, ..rest.clone() });
            for (i, m) in rig.palette(&rest).iter().enumerate().take(rig.bones.len()) {
                for p in [rig.bones[i].at, [0.3, -0.2, 0.5]] {
                    close(put(m, p), put(&still[i], p), &format!("rest {big}, bone {i}"));
                    if big == 1.0 {
                        close(put(m, p), p, "as made");
                    }
                }
            }
            let bent = rig.palette(&posed(&rig, at, big, &[("skel_pelvis", [0.0, 0.0, 1.0], 30.0), ("skel_l_calf", [1.0, 0.0, 0.0], 60.0)]));
            for (i, bone) in rig.bones.iter().enumerate() {
                if let Some(p) = bone.parent {
                    close(put(&bent[i], bone.at), put(&bent[p], bone.at), &format!("joint {i}"));
                }
            }
            assert!(apart(put(&bent[ankle], rig.bones[ankle].at), put(&still[ankle], rig.bones[ankle].at)) > 0.3);
        }
        let [shoulders, wrists] = rig.arms.unwrap();
        let hang = |rig: &mut Rig, turns: &[(&str, [f32; 3], f32)]| {
            let place = posed(rig, at, 1.08, turns);
            let arms = rig.arms.take();
            let closed = rig.palette(&place);
            rig.arms = arms;
            (closed, rig.palette(&place))
        };
        let beside = rig.beside.take();
        let (closed, open) = hang(&mut rig, &[("skel_l_upperarm", [0.0, 1.0, 0.0], 42.0), ("skel_r_upperarm", [0.0, 1.0, 0.0], -42.0)]);
        let wrist_at = wrists.map(|w| rig.bones[w].at);
        let wrist = |m: &[Move], a: usize| put(&m[wrists[a]], wrist_at[a]);
        println!("wrists: closed {:?} open {:?}", [0, 1].map(|a| wrist(&closed, a)), [0, 1].map(|a| wrist(&open, a)));
        for a in 0..2 {
            assert!(wrist(&open, a)[0].abs() > wrist(&closed, a)[0].abs() + 0.05 && wrist(&open, a)[0].abs() < CLEAR * rig.size.across + 0.01);
        }
        assert!((wrist(&open, 0)[0] + wrist(&open, 1)[0]).abs() < 0.01);
        for (i, bone) in rig.bones.iter().enumerate() {
            if let Some(p) = bone.parent {
                close(put(&open[i], bone.at), put(&open[p], bone.at), &format!("open joint {i}"));
            }
            let mut above = Some(i);
            while let Some(b) = above.filter(|b| !shoulders.contains(b)) {
                above = rig.bones[b].parent;
            }
            if above.is_none() {
                close(put(&open[i], [0.1, 0.2, 0.3]), put(&closed[i], [0.1, 0.2, 0.3]), &format!("not an arm {i}"));
            }
        }
        let [_, fingers, middles, _, thumbs] = rig.grips.unwrap();
        const LARGE: f32 = 1.25;
        for (name, turns) in [
            ("hanging", &[("skel_r_upperarm", [0.0, 1.0, 0.0], -42.0)][..]),
            ("bent", &[("skel_r_upperarm", [1.0, 0.0, 0.0], -30.0), ("skel_r_forearm", [1.0, 0.0, 0.0], -60.0)][..]),
            ("together", &[("skel_l_upperarm", [0.0, 0.0, 1.0], -75.0), ("skel_r_upperarm", [0.0, 0.0, 1.0], 75.0)][..]),
        ] {
            let free = posed(&rig, at, 1.08, turns);
            let place = Place { hold: 1.0, ..free.clone() };
            let (before, held) = (rig.palette(&free), rig.palette(&place));
            let pose = place.pose.as_deref().unwrap();
            let bone = |b: usize| -> [f32; 3] { std::array::from_fn(|k| pose[b][k] - at[k]) };
            let theirs = |a: usize| bend(bone(fingers[a]), bone(thumbs[a]));
            let of = |m: &[Move], b: usize| put(&m[b], rig.bones[b].at);
            let joint = |m: &[Move], a: usize| bend(of(m, fingers[a]), of(m, thumbs[a]));
            let off = |m: &[Move]| [0, 1].map(|a| apart(joint(m, a), theirs(a)));
            println!("{name}: fingers off {:?} -> {:?}, theirs apart {}", off(&before), off(&held), apart(theirs(0), theirs(1)));
            let bent = less(put(&held[fingers[1]], rig.bones[fingers[1] + 2].at), of(&held, fingers[1]));
            assert!(dot(less(joint(&held, 1), theirs(1)), bent) > 0.0, "{name}: into the hand's back");
            let hers = Place { hands: LARGE, ..place.clone() };
            let to = rig.hands_to(&hers).unwrap();
            let mut given = pose.to_vec();
            for (i, b) in given.iter_mut().enumerate() {
                let mut above = Some(i);
                while let Some(up) = above.filter(|b| !wrists.contains(b)) {
                    above = rig.bones[up].parent;
                }
                if let Some(a) = above.and_then(|w| wrists.iter().position(|&x| x == w)) {
                    (0..3).for_each(|k| b[k] += to[a][k]);
                }
            }
            println!("{name}: hands to {to:?}");
            let given = rig.palette(&Place { pose: Some(given.into()), ..hers });
            for i in [shoulders[1], wrists[1] - 1] {
                close(put(&given[i], [0.1, 0.2, 0.3]), put(&before[i], [0.1, 0.2, 0.3]), &format!("{name}: the arm as it was, {i}"));
            }
            if name == "together" {
                let ([left, right], _) = rig.grips(&bone, 0.0).unwrap();
                close(less(joint(&given, 0), joint(&given, 1)), less(left, right), "both hands on it alike");
            }
            let far = rig.palette(&Place { back: BACK, ..place.clone() });
            let (went, hand) = (less(joint(&far, 1), joint(&held, 1)), less(bone(middles[1]), bone(wrists[1])));
            close(went, along([0.0; 3], unit(hand).unwrap(), -BACK * rig.size.palm), &format!("{name}: held back"));
            let large = rig.palette(&Place { hands: LARGE, ..place.clone() });
            assert!(off(&large)[1] < 0.01, "{name}: larger");
            for a in 0..2 {
                let long = |m: &[Move]| apart(joint(m, a), put(&m[wrists[a]], rig.bones[wrists[a]].at));
                assert!((long(&large) / long(&held) - LARGE).abs() < 1e-3, "{name}: the hand's size");
            }
            assert!(off(&before)[1] > 0.02 && off(&held)[1] < 0.01, "{name}");
            assert_eq!(off(&held)[0] < 0.01, name == "together");
            for (i, m) in held.iter().enumerate().take(rig.bones.len()) {
                let turned_alike = (0..3).all(|r| (0..3).all(|c| (m[r][c] - before[i][r][c]).abs() < 1e-3));
                let mut above = Some(i);
                while let Some(b) = above.filter(|b| !shoulders.contains(b)) {
                    above = rig.bones[b].parent;
                }
                if above.is_none() {
                    close(put(m, [0.1, 0.2, 0.3]), put(&before[i], [0.1, 0.2, 0.3]), "not an arm");
                } else if i == wrists[1] || i == fingers[1] {
                    assert!(turned_alike, "{name}: the hand");
                }
                for r in 0..3 {
                    let long = dot([m[r][0], m[r][1], m[r][2]], [m[r][0], m[r][1], m[r][2]]);
                    assert!((long - 1.0).abs() < 1e-2, "{name}: bone {i} row {r}: {long}");
                }
            }
        }
        let place = posed(&rig, at, 1.08, &[]);
        let head = rig.head.unwrap();
        let whole = rig.palette(&place);
        let theirs = place.pose.as_deref().unwrap()[head];
        for (eye, below, gone) in [
            ([theirs[0], theirs[1] - 0.1, theirs[2] + 0.1], 0.0, true),
            ([theirs[0], theirs[1] + 1.0, theirs[2]], 0.0, false),
            ([theirs[0], theirs[1] - 0.1, theirs[2] - 0.8], 0.9, true),
            ([theirs[0], theirs[1] - 0.1, theirs[2] - 0.8], 0.0, false),
        ] {
            let mut seen = whole.clone();
            rig.without_head(&mut seen, &place, eye, below);
            assert_eq!(seen[head] != whole[head], gone);
            let hair = |i: usize| i.checked_sub(rig.bones.len()).and_then(|i| rig.strands.get(i)).is_some_and(|s| s.root == head);
            assert!((0..seen.len()).all(|i| i == head || hair(i) || seen[i] == whole[i]));
            let own = put(&whole[head], rig.bones[head].at);
            close(put(&seen[head], if gone { [0.3, 0.2, 0.9] } else { rig.bones[head].at }), own, "head");
        }
        let told = place.pose.clone().unwrap();
        let later: Vec<[f32; 7]> = told.iter().map(|b| [b[0] + 0.2, b[1] - 0.1, b[2], b[3], b[4], b[5], b[6]]).collect();
        let moved = moved_to(&place, &later).unwrap();
        close(moved.at, [at[0] + 0.2, at[1] - 0.1, at[2]], "moved");
        for (a, b) in rig.palette(&moved).iter().zip(&whole) {
            close(put(a, [0.1, 0.2, 0.3]), put(b, [0.1, 0.2, 0.3]), "the same pose");
        }
        let mut torn = later.clone();
        torn[5][4] = 3.0;
        assert!(moved_to(&place, &torn).is_none());
        rig.beside = beside;
        let out = |m: &[Move], a: usize| {
            let long = less(wrist(m, a), put(&m[shoulders[a]], rig.bones[shoulders[a]].at));
            long[0].abs().atan2(-long[2])
        };
        for from in [42.0, 30.0, 20.0] {
            let turns = [("skel_l_upperarm", [0.0, 1.0, 0.0], from), ("skel_r_upperarm", [0.0, 1.0, 0.0], -from)];
            let place = posed(&rig, at, 1.08, &turns);
            let (now, was) = (rig.palette(&place), rig.palette(&Place { pose: None, ..place.clone() }));
            println!("arms, {from} degrees in: at rest {:.3}, now {:.3} and {:.3} out, beside {beside:?}, wrists {:.3} m from the middle", out(&was, 0), out(&now, 0), out(&now, 1), wrist(&now, 0)[0].abs());
            assert!((out(&now, 0) - out(&now, 1)).abs() < 0.02);
            let most = beside.unwrap();
            assert!(out(&now, 0) < most + 0.02 || from < 30.0, "farther than it is to be");
        }
        let (closed, open) = hang(&mut rig, &[("skel_l_upperarm", [1.0, 0.0, 0.0], -80.0), ("skel_r_upperarm", [1.0, 0.0, 0.0], -80.0)]);
        for a in 0..2 {
            close(wrist(&open, a), wrist(&closed, a), "raised");
        }
    }

    #[test]
    fn arms_hang_clear_of_what_is_there() {
        let shoulder = [0.11, 0.0, 0.4];
        let angle = |points: &[[f32; 3]]| {
            let patch = points.iter().flat_map(|p| (0..12).map(move |i| [p[0], p[1], p[2] - 0.001 * i as f32]));
            hanging(shoulder, FOUND_WITH.arm, patch)
        };
        let hips = angle(&[[0.16, 0.0, -0.05], [0.16, 0.0, 0.02], [-0.10, 0.0, 0.2]]).unwrap();
        let skirt = angle(&[[0.16, 0.0, -0.05], [-0.25, 0.02, -0.08], [-0.27, 0.02, -0.15]]).unwrap();
        let collar = angle(&[[0.16, 0.0, -0.05], [0.16, 0.0, 0.02], [0.32, 0.0, 0.22]]).unwrap();
        assert!((collar - hips).abs() < 1e-3, "{collar} {hips}");
        let lone = angle(&[[0.16, 0.0, -0.05], [0.16, 0.0, 0.02], [0.30, 0.0, -0.18]]).unwrap();
        assert!(lone < 0.25, "{lone}");
        assert!((0.12..0.25).contains(&hips) && (0.25..0.4).contains(&skirt), "{hips} {skirt}");
        assert!(angle(&[[0.3, 0.2, 0.0], [0.3, 0.0, 0.35], [0.3, 0.0, -0.3]]).is_none());
        assert_eq!(angle(&[[0.01, 0.0, 0.0]]), Some(0.03));
    }

    #[test]
    fn arms_hang_as_near_as_a_cape_lets_them() {
        let limbs = [1.0f32, -1.0].map(|o| [[0.11 * o, 0.0, 0.4], [0.24 * o, 0.0, 0.2], [0.37 * o, 0.0, 0.0]]);
        let hang = |cape: &[[f32; 3]]| under_a_cape(&limbs, 0.045, cape, 0.2, 0.55);
        assert_eq!(hang(&[]), 0.55);
        assert_eq!(hang(&[[0.25, 0.12, 0.1], [-0.25, 0.12, 0.1]]), 0.2);
        for side in [1.0, -1.0] {
            let now = hang(&[[0.2 * side, 0.0, 0.1]]);
            assert!((0.38..0.5).contains(&now), "{now}");
        }
        assert!(hang(&[[0.13, 0.0, 0.3], [0.2, 0.0, 0.1], [0.3, 0.0, 0.05]]) <= 0.55);
    }

    #[test]
    fn poses_for_the_viewer() {
        let (Some(model), Ok(from)) = (file(), std::env::var("LARP_DIBUJO_POSTURAS")) else { return };
        let rigs = [rig(&model).unwrap(), {
            let mut old = rig(&model).unwrap();
            let word = |i: usize| u32::from_le_bytes(model[i * 4..i * 4 + 4].try_into().unwrap());
            let strands = word(21) as usize / 4;
            for (i, s) in old.strands.iter_mut().enumerate() {
                let (pace, damping, air, most, keeps) = match word(strands + i * 8 + 7) {
                    0 => ([16.0, 13.5, 12.0, 11.0][s.deep.min(3)], 0.65, 0.8, [0.28, 0.45, 0.4, 0.4][s.deep.min(3)], 0.7),
                    1 => ([10.5, 10.0, 9.5, 9.0, 8.5][s.deep.min(4)], 0.65, 0.8, 0.38, 0.75),
                    2 => (12.0, 0.65, 0.6, 2.1, 0.7),
                    _ => (13.0, 0.6, 0.4, 0.7, 0.75),
                };
                let takes = [0.16, 0.13, 0.07, 0.16][word(strands + i * 8 + 7).min(3) as usize];
                (s.sway, s.stirs) = (Sway { pace, damping, air, most, keeps, takes }, None);
            }
            old
        }];
        let first = rigs[0].bones.len();
        let read: Vec<f32> = std::fs::read(&from).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let long = 8 + first * 7;
        assert!(!read.is_empty() && read.len() % long == 0, "{} of {long}", read.len());
        let rows = first + rigs[0].strands.len();
        let mut out: Vec<u8> = [rows as u32, first as u32, (read.len() / long) as u32].iter().flat_map(|n| n.to_le_bytes()).collect();
        let (mut last, mut told): (Option<Swung>, _) = (None, Instant::now());
        for (i, one) in read.chunks_exact(long).enumerate() {
            let rig = &rigs[usize::from(one[7] > 0.5)];
            if one[0] < 0.0 {
                last = None;
            }
            told += Duration::from_secs_f32(one[0].abs().min(0.3));
            let at = [one[1], one[2], one[3]];
            let pose: Vec<[f32; 7]> = one[8..].chunks_exact(7).map(|b| b.try_into().unwrap()).collect();
            assert!(whole(&pose, at), "tick {i}");
            let place = Place { who: 5, at, heading: one[4], beside: [0.0; 2], pose: Some(pose.into()), hold: 0.0, hands: 1.0, back: 0.0, goes: one[5], face: [0.0; GESTURES], arm: 0, tick: i as u64 + 1, told };
            blow(5, one[6]);
            let mut palette = rig.palette(&place);
            last = Some(rig.swung(last.as_ref(), &mut palette, &place));
            out.extend(palette[..rows].iter().flatten().flatten().flat_map(|v| v.to_le_bytes()));
        }
        blow(5, 0.0);
        std::fs::write(from + ".pal", out).unwrap();
    }

    impl Rig {
        fn stirred(&self, mut i: usize) -> bool {
            while self.strands[i].stirs.is_none() {
                let Some(above) = self.strands[i].parent.checked_sub(self.bones.len()) else { return false };
                i = above;
            }
            true
        }
    }

    #[test]
    fn the_strands_swing_and_come_to_rest() {
        let Some(rig) = file().map(|f| rig(&f).unwrap()) else { return };
        if rig.strands.is_empty() {
            return;
        }
        let first = rig.bones.len();
        let begun = Instant::now();
        let mut last: Option<Swung> = None;
        let mut at = [-3000.0f32, 1500.0, 30.0];
        let (mut running, mut quiet, mut fastest, mut behind, mut stirred) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for tick in 1..=150u64 {
            let goes = (26..=75).contains(&tick);
            at[1] -= if goes { 0.24 } else { 0.0 };
            let lift = if goes { 40.0 * (tick as f32 * 0.9).sin() } else { 0.0 };
            let turns = [("skel_l_thigh", [1.0, 0.0, 0.0], -lift), ("skel_r_thigh", [1.0, 0.0, 0.0], lift), ("skel_head", [1.0, 0.0, 0.0], lift / 8.0)];
            let place = Place { tick, told: begun + Duration::from_millis(40 * tick), ..posed(&rig, at, 1.08, &turns) };
            let mut palette = rig.palette(&place);
            let still = palette.clone();
            let new = rig.swung(last.as_ref(), &mut palette, &place);
            let mut again = rig.palette(&place);
            rig.swung(last.as_ref(), &mut again, &place);
            assert!(again == palette);
            assert!(palette[..first] == still[..first] && palette[first + rig.strands.len()..] == still[first + rig.strands.len()..]);
            for (i, s) in rig.strands.iter().enumerate() {
                let m = &palette[first + i];
                for r in 0..3 {
                    let long = dot([m[r][0], m[r][1], m[r][2]], [m[r][0], m[r][1], m[r][2]]);
                    assert!((long - 1.0).abs() < 0.02, "tick {tick}, strand {i}: {long}");
                }
                assert!(apart(moved(m, s.at), moved(&palette[s.parent], s.at)) < 2e-3, "tick {tick}, strand {i} is off");
                let off = apart(moved(m, s.tip), moved(&still[first + i], s.tip));
                if (60..=75).contains(&tick) {
                    running = running.max(off);
                    behind += (moved(m, s.tip)[1] - moved(&still[first + i], s.tip)[1]) / (16 * rig.strands.len()) as f32;
                }
                if tick > 140 && !rig.stirred(i) {
                    quiet = quiet.max(off);
                }
                if let Some(l) = &last {
                    let own = |s: &Swung| less(s.tips[i], moved(&s.bones[rig.strands[i].root], rig.strands[i].tip));
                    let most = if rig.stirred(i) { &mut stirred } else { &mut fastest };
                    *most = most.max(apart(own(&new), own(l)));
                }
            }
            last = Some(new);
        }
        println!("what moves of its own: {stirred} m in a tick at most");
        println!("swung {running} m at a run, {quiet} m at rest, {fastest} m of their own in a tick at most, {behind} m behind");
        assert!(behind > 0.015, "{behind}");
        assert!((0.05..1.0).contains(&running), "{running}");
        assert!(quiet < 0.01, "{quiet}");
        assert!(fastest < 0.2, "{fastest}");
    }

    #[test]
    fn a_breeze_moves_the_strands() {
        let Some(rig) = file().map(|f| rig(&f).unwrap()) else { return };
        if rig.strands.is_empty() {
            return;
        }
        let (first, begun, who) = (rig.bones.len(), Instant::now(), MANY - 1);
        let mut before = 0.0f32;
        for much in [0.4f32, 1.0] {
            blow(who, much);
            let mut last: Option<Swung> = None;
            let (mut far, mut fastest) = (vec![0.0f32; rig.strands.len()], 0.0f32);
            for tick in 1..=300u64 {
                let place = Place { who, tick, told: begun + Duration::from_millis(33 * tick), ..posed(&rig, [0.0; 3], 1.08, &[]) };
                let still = rig.palette(&place);
                let (mut palette, mut again) = (still.clone(), still.clone());
                let new = rig.swung(last.as_ref(), &mut palette, &place);
                rig.swung(last.as_ref(), &mut again, &place);
                assert!(again == palette);
                for (i, s) in rig.strands.iter().enumerate() {
                    far[i] = far[i].max(apart(moved(&palette[first + i], s.tip), moved(&still[first + i], s.tip)));
                }
                if let Some(l) = last.as_ref().filter(|_| tick > 60) {
                    let blown = new.tips.iter().zip(&l.tips).enumerate().filter(|(i, _)| !rig.stirred(*i));
                    fastest = blown.map(|(_, (a, b))| apart(*a, *b)).fold(fastest, f32::max);
                }
                last = Some(new);
            }
            blow(who, 0.0);
            let mean = far.iter().sum::<f32>() / far.len() as f32;
            println!("a breeze of {much}: the tips {:.1} cm from their place at most, {:.1} on average, {:.1} cm in a tick", far.iter().copied().fold(0.0, f32::max) * 100.0, mean * 100.0, fastest * 100.0);
            assert!(mean > before.max(0.002) && fastest < 0.06, "{mean}, {fastest}");
            before = mean;
        }
    }

    #[test]
    fn ears_twitch_and_tails_wag_smoothly() {
        for which in TWITCHES {
            assert_eq!((which[0], which[which.len() - 1]), ([0.0; 3], [0.0; 3]));
        }
        for who in 0..MANY {
            let (mut moves, mut seen, mut before) = (0, [f32::MAX, 0.0f32], ([0.0f32; 3], [0.0f32; 5]));
            for i in 0..120 * 300 {
                let t = f64::from(i) / 120.0;
                let ear = twitch(t, who, 0.0);
                let tail: [f32; 5] = std::array::from_fn(|j| wag(t, who, j, 0.0, 0.0).to_degrees());
                moves += u32::from(ear != [0.0; 3]);
                seen = [seen[0].min(tail[0]), seen[1].max(tail[0])];
                if i > 0 {
                    assert!(apart(ear, before.0) < 6.0, "{t}: {:?} to {ear:?}", before.0);
                    assert!((0..5).all(|j| (tail[j] - before.1[j]).abs() < 1.5), "{t}: {:?} to {tail:?}", before.1);
                    assert!((0..5).all(|j| tail[j].abs() < 16.0) && ear.iter().all(|v| v.abs() < 40.0));
                }
                before = (ear, tail);
            }
            let part = f64::from(moves) / (120.0 * 300.0);
            assert!((0.08..0.3).contains(&part), "{who}: {part}");
            assert!(seen[0] < -8.0 && seen[1] > 8.0, "{seen:?}");
        }
    }

    #[test]
    fn ears_and_tail_move_of_their_own() {
        let Some(rig) = file().map(|f| rig(&f).unwrap()) else { return };
        let ears: Vec<usize> = (0..rig.strands.len()).filter(|&i| matches!(rig.strands[i].stirs, Some(Stirs::Ear { .. }))).collect();
        let tail: Vec<usize> = (0..rig.strands.len()).filter(|&i| matches!(rig.strands[i].stirs, Some(Stirs::Tail { .. }))).collect();
        println!("ears {ears:?}, tail {tail:?}");
        assert!(ears.is_empty() == tail.is_empty() && [0, 2].contains(&ears.len()));
        if std::env::var("LARP_DIBUJO_OREJAS").is_ok_and(|v| (v == "1") == ears.is_empty()) {
            panic!("ears where none are, or none where they are");
        }
        if ears.is_empty() {
            return;
        }
        let (first, begun, who) = (rig.bones.len(), Instant::now(), MANY - 1);
        let still = rig.palette(&Place { who, tick: 1, told: begun, ..posed(&rig, [0.0; 3], 1.08, &[]) });
        let place = |i: usize| moved(&still[first + i], rig.strands[i].tip);
        let mut last: Option<Swung> = None;
        let (mut far, mut near, mut fastest) = (vec![0.0f32; rig.strands.len()], vec![f32::MAX; rig.strands.len()], 0.0f32);
        let (mut sides, mut wander, mut settled) = ([0.0f32; 2], vec![0.0f32; rig.strands.len()], Vec::new());
        for tick in 1..=1200u64 {
            let at = Place { who, tick, told: begun + Duration::from_millis(33 * tick), ..posed(&rig, [0.0; 3], 1.08, &[]) };
            let (mut palette, mut again) = (rig.palette(&at), rig.palette(&at));
            let new = rig.swung(last.as_ref(), &mut palette, &at);
            rig.swung(last.as_ref(), &mut again, &at);
            assert!(again == palette);
            for i in 0..rig.strands.len() {
                let off = apart(moved(&palette[first + i], rig.strands[i].tip), place(i));
                far[i] = far[i].max(off);
                if tick > 60 {
                    near[i] = near[i].min(off);
                    wander[i] = wander[i].max(apart(new.tips[i], settled[i]));
                }
            }
            if tick == 60 {
                settled = new.tips.clone();
            }
            let end = *tail.last().unwrap();
            let side = moved(&palette[first + end], rig.strands[end].tip)[0] - place(end)[0];
            sides = [sides[0].min(side), sides[1].max(side)];
            if let Some(l) = last.as_ref().filter(|_| tick > 60) {
                fastest = new.tips.iter().zip(&l.tips).map(|(a, b)| apart(*a, *b)).fold(fastest, f32::max);
            }
            last = Some(new);
        }
        println!("ears {:.1} and {:.1} cm at most, tail {:.0} to {:.0} cm aside, {:.1} cm in a tick", far[ears[0]] * 100.0, far[ears[1]] * 100.0, sides[0] * 100.0, sides[1] * 100.0, fastest * 100.0);
        assert!(ears.iter().all(|&i| far[i] > 0.006 && far[i] < 0.12 && near[i] < 0.002));
        assert!(sides[0] < -0.05 && sides[1] > 0.05 && sides[1] - sides[0] < 0.9 && fastest < 0.12);
        for i in (0..rig.strands.len()).filter(|&i| !rig.stirred(i)) {
            assert!(wander[i] < 0.03, "strand {i}: {}", wander[i]);
        }
    }

    #[test]
    fn a_plain_one_is_not_lit() {
        let who = MANY - 2;
        let all = tried_for(who);
        plain(who, true);
        let now = tried_for(who);
        assert_eq!([now.roughen, now.skin, now.soft, now.vivid, now.rim], [0.0, 0.0, 0.0, 1.0, 0.0]);
        assert_eq!(now.margin, all.margin);
        plain(who, false);
        plain(MANY, true);
        blow(MANY, 1.0);
    }

    fn sized(file: &[u8], by: f32) -> Vec<u8> {
        let mut file = file.to_vec();
        let word = |file: &[u8], i: usize| u32::from_le_bytes(file[i * 4..i * 4 + 4].try_into().unwrap());
        let floor = f32::from_bits(word(&file, 15));
        let (bones, strands) = (word(&file, 12) as usize / 4, word(&file, 21) as usize / 4);
        let places = (0..word(&file, 11) as usize).map(|i| bones + i * 16 + 2);
        let ends = (0..word(&file, 20) as usize).flat_map(|i| [strands + i * 8 + 1, strands + i * 8 + 4]);
        for at in places.chain(ends).collect::<Vec<_>>() {
            for k in 0..3 {
                let from = if k == 2 { floor } else { 0.0 };
                let new = from + (f32::from_bits(word(&file, at + k)) - from) * by;
                file[(at + k) * 4..(at + k) * 4 + 4].copy_from_slice(&new.to_le_bytes());
            }
        }
        file
    }

    fn sizes() -> Option<Vec<(f32, Rig)>> {
        let file = file()?;
        let all = [1.0, 0.85, 1.12].into_iter().map(|by| (by, rig(&sized(&file, by)).unwrap()));
        Some(all.filter(|(by, rig)| *by == 1.0 || (1.10..1.75).contains(&(rig.bones[rig.head.unwrap()].at[2] - rig.floor))).collect())
    }

    fn walking(rig: &Rig, wide: f32, pace: f32) -> Vec<(Place, usize)> {
        let ankles = rig.feet.unwrap()[0];
        let (mut way, mut were) = (0.0, None::<[f32; 2]>);
        let mut all = Vec::new();
        for tick in 0..75u64 {
            let phase = [0.0, 0.5].map(|p| (tick as f32 * 0.04 * pace + p).fract() * std::f32::consts::TAU);
            let thigh = phase.map(|p| -wide * p.cos());
            let knee = phase.map(|p| 8.0 + 2.2 * wide * (-p.sin()).max(0.0));
            let x = [1.0, 0.0, 0.0];
            let place = jason(rig, [0.0; 3], &[
                ("skel_l_thigh", x, thigh[0]), ("skel_l_calf", x, knee[0]), ("skel_l_foot", x, -thigh[0] - knee[0]),
                ("skel_r_thigh", x, thigh[1]), ("skel_r_calf", x, knee[1]), ("skel_r_foot", x, -thigh[1] - knee[1]),
            ]);
            let on = usize::from(phase[0].sin() < 0.0);
            let mut pose = place.pose.as_deref().unwrap().to_vec();
            let now = ankles.map(|a| pose[a][1]);
            way += were.map_or(0.0, |were| were[on] - now[on]);
            were = Some(now);
            let lift = JASON[ankles[on]][2] - pose[ankles[on]][2];
            pose.iter_mut().for_each(|b| (b[1], b[2]) = (b[1] + way, b[2] + lift));
            all.push((Place { at: [0.0, way, 0.0], pose: Some(pose.into()), tick: tick + 1, ..place }, on));
        }
        all
    }

    #[test]
    fn short_arms_reach_what_is_held_before_the_eyes() {
        let Some(file) = file() else { return };
        for by in [0.8, 1.2] {
            let mut rig = rig(&sized(&file, by)).unwrap();
            if rig.size.arm > 0.7 {
                return;
            }
            let thigh = apart(rig.bones[rig.legs[0][0]].at, rig.bones[rig.legs[1][0]].at);
            rig.thigh = [thigh, thigh + 1.0];
            rig.hips = [rig.bones[rig.legs[0][0]].at[2] - rig.floor; 2];
            let ([_, wrists], [_, index, _, _, thumb]) = (rig.arms.unwrap(), rig.grips.unwrap());
            let at = [1000.0, -500.0, 20.0];
            let eyes = rig.floor + 0.85 * by;
            for ahead in [0.35, 0.5, 0.6] {
                let place = posed(&rig, at, 1.0, &[("skel_r_upperarm", [1.0, 0.0, 0.0], -80.0)]);
                let mut pose = place.pose.as_deref().unwrap().to_vec();
                let seen = |pose: &[[f32; 7]]| { let pose = pose.to_vec(); move |b: usize| -> [f32; 3] { std::array::from_fn(|k| pose[b][k] - at[k]) } };
                let to = less([0.04, -ahead, eyes - 0.08], rig.grips(&seen(&pose), BACK).unwrap().0[1]);
                for i in 0..pose.len() {
                    let mut above = Some(i);
                    while let Some(up) = above.filter(|&b| b != wrists[1]) {
                        above = rig.bones[up].parent;
                    }
                    if above.is_some() {
                        (0..3).for_each(|k| pose[i][k] += to[k]);
                    }
                }
                let theirs = rig.grips(&seen(&pose), BACK).unwrap().0[1];
                let held = rig.palette(&Place { pose: Some(pose.into()), hold: 1.0, back: BACK, ..place });
                let put = |b: usize| -> [f32; 3] { std::array::from_fn(|i| (0..3).map(|k| held[b][i][k] * rig.bones[b].at[k]).sum::<f32>() + held[b][i][3]) };
                let off = apart(bend(put(index[1]), put(thumb[1])), theirs);
                println!("{by}: {ahead} m ahead, the hand {off:.4} m off");
                assert!(off < 0.02, "{by}: {ahead} m ahead: {off}");
            }
        }
    }

    #[test]
    fn who_goes_is_told_from_who_stands() {
        let mut was = Place { who: 0, at: [0.0; 3], heading: 0.0, beside: [0.0; 2], pose: None, hold: 0.0, hands: 1.0, back: 0.0, goes: 0.0, face: [0.0; GESTURES], arm: 0, tick: 1, told: Instant::now() };
        let mut go = |by: f32, dt: f32, ticks: u32| {
            let mut most = 0.0f32;
            for _ in 0..ticks {
                let at = [was.at[0] + by, 0.0, 0.0];
                let goes = going(&was, at, dt);
                most = most.max((goes - was.goes).abs());
                was = Place { at, goes, ..was.clone() };
            }
            (was.goes, most)
        };
        assert_eq!(go(0.0, 0.033, 10), (0.0, 0.0));
        let (goes, most) = go(1.5 * 0.033, 0.033, 45);
        assert!(goes > 0.99 && most < 0.2, "{goes}, {most}");
        assert!((go(500.0, 0.033, 1).0 - goes).abs() < 1e-6);
        assert!((go(0.0, 1.5, 1).0 - goes).abs() < 1e-6);
        assert!(go(0.0, 0.0, 1).0.is_finite());
        assert!(go(0.0, 0.033, 60).0 < 0.01);
    }

    #[test]
    fn feet_stay_where_they_are_put() {
        let Some(sizes) = sizes() else { return };
        for (name, mut rig) in sizes {
            let feet = rig.feet.unwrap();
            let long = |of: &dyn Fn(usize) -> [f32; 3]| apart(of(rig.legs[0][0]), of(rig.legs[1][0])) + apart(of(rig.legs[1][0]), of(feet[0][0]));
            let legs = long(&|b| rig.bones[b].at) / long(&|b| JASON[b]);
            println!("{name}: legs {legs:.3} of Jason's");
            let alike = (legs - 1.0).abs() < 0.03;
            for (wide, pace, most) in [(20.0, 1.0, 0.03), (30.0, 1.4, 0.06), (38.0, 1.6, 0.15)] {
                let all = walking(&rig, wide, pace);
                let mut told = Vec::new();
                for (with, goes) in [(false, 0.0), (true, 0.0), (true, 1.0)] {
                    rig.feet = with.then_some(feet);
                    let mut knees: Vec<[f32; 2]> = Vec::new();
                    let (mut slips, mut gone, mut off, mut jump, mut low) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, [f32::MAX, f32::MIN]);
                    let mut last: Option<(Vec<[f32; 3]>, usize, [f32; 3])> = None;
                    for (place, on) in &all {
                        let palette = rig.palette(&Place { goes, ..place.clone() });
                        let now: Vec<[f32; 3]> = rig.bones.iter().zip(&palette).map(|(b, m)| moved(m, b.at)).collect();
                        knees.push([0, 1].map(|leg| {
                            let [a, b, c] = [rig.legs[0][leg], rig.legs[1][leg], feet[0][leg]].map(|b| now[b]);
                            let (u, v) = (unit(less(b, a)).unwrap(), unit(less(c, b)).unwrap());
                            dot(u, v).clamp(-1.0, 1.0).acos().to_degrees()
                        }));
                        for (i, bone) in rig.bones.iter().enumerate() {
                            let Some(p) = bone.parent else { continue };
                            assert!((apart(now[i], now[p]) - apart(bone.at, rig.bones[p].at)).abs() < 1e-3, "{name}: bone {i} is stretched");
                        }
                        let ankle = feet[0][*on];
                        off = off.max((now[ankle][2] - rig.bones[ankle].at[2]).abs());
                        low = [low[0].min(now[0][2]), low[1].max(now[0][2])];
                        if let Some((was, stood, at)) = &last {
                            jump = now.iter().zip(was).fold(jump, |most, (a, b)| most.max(apart(*a, *b)));
                            if stood == on {
                                slips += apart(along(now[ankle], place.at, 1.0), along(was[ankle], *at, 1.0));
                                gone += apart(place.at, *at);
                            }
                        }
                        last = Some((now, *on, place.at));
                    }
                    let mut abrupt: Vec<f32> = knees.windows(3).flat_map(|w| [0, 1].map(|leg| (w[2][leg] - 2.0 * w[1][leg] + w[0][leg]).abs())).collect();
                    abrupt.sort_by(f32::total_cmp);
                    let abrupt = [abrupt[abrupt.len() / 2], abrupt[abrupt.len() * 95 / 100], abrupt[abrupt.len() - 1]];
                    let straight = knees.iter().flatten().fold(f32::MAX, |a, b| a.min(*b));
                    println!("{name}, {wide} degrees, feet {with}, goes {goes}: {:.2} m/s, slip {:.3} m a metre, {off:.4} m off the ground, hips up and down {:.3} m, {jump:.3} m in a tick at most, knees from {straight:.0}, abrupt {abrupt:.1?}", gone / (all.len() as f32 * 0.04), slips / gone, low[1] - low[0]);
                    told.push((slips / gone, off, jump, abrupt));
                }
                if alike {
                    assert_eq!(told[0], told[1], "{name}");
                    assert_eq!(told[0], told[2], "{name}");
                    continue;
                }
                assert!(told[2].0 < most + STEP * (1.0 - legs).max(0.0) + 0.02 && told[2].1 < 0.025, "{name}: slips {:?}", told[2]);
                assert!(told[2].3[2] < told[1].3[2] * 1.1 + 1.0, "{name}: knees {:?}, were {:?}", told[2].3, told[1].3);
                assert!(told[1].0 < most && told[1].1 < 0.01, "{name}: slips {:?}", told[1]);
                assert!(told[1].2 < told[0].2 * 1.35 + 0.01, "{name}: a leg jumps {:?}", told[1]);
            }
            let x = [1.0, 0.0, 0.0];
            for (what, turns) in [
                ("at rest", vec![]),
                ("on the toes", vec![("skel_l_foot", x, 35.0), ("skel_r_foot", x, 35.0)]),
                ("crouching", vec![
                    ("skel_l_thigh", x, -80.0), ("skel_l_calf", x, 110.0), ("skel_l_foot", x, -30.0),
                    ("skel_r_thigh", x, -80.0), ("skel_r_calf", x, 110.0), ("skel_r_foot", x, -30.0),
                ]),
            ] {
                let place = jason(&rig, [0.0; 3], &turns);
                let mut pose = place.pose.as_deref().unwrap().to_vec();
                let lift = feet.iter().map(|f| JASON[f[0]][2] - pose[f[0]][2]).fold(f32::MIN, f32::max);
                pose.iter_mut().for_each(|b| b[2] += lift);
                let place = Place { pose: Some(pose.into()), ..place };
                let sole = |rig: &Rig| {
                    let palette = rig.palette(&place);
                    feet.iter().map(|f| moved(&palette[f[0]], rig.bones[f[0]].at)[2] - rig.bones[f[0]].at[2]).fold(f32::MAX, f32::min)
                };
                rig.feet = None;
                let before = sole(&rig);
                rig.feet = Some(feet);
                println!("{name}, {what}: the lowest of the foot {:.4} m over the ground, was {before:.4}", sole(&rig));
                assert!(if alike { sole(&rig) == before } else { sole(&rig).abs() < 0.012 }, "{name}, {what}");
            }
        }
    }

    #[test]
    fn a_smaller_one_holds_what_the_player_does() {
        let Some(sizes) = sizes() else { return };
        let x = [1.0, 0.0, 0.0];
        for (name, rig) in sizes {
            println!("{name}: {:?} of the first model's, the body's {:?}", [rig.size.arm, rig.size.across, rig.size.palm], rig.body.iter().map(|l| l.thick).collect::<Vec<_>>());
            for (what, turns) in [
                ("aiming", vec![("skel_l_upperarm", [0.0, 0.0, 1.0], -75.0), ("skel_r_upperarm", [0.0, 0.0, 1.0], 75.0), ("skel_l_clavicle", x, -40.0), ("skel_r_clavicle", x, -40.0)]),
                ("up", vec![("skel_r_upperarm", [0.0, 1.0, 0.0], 100.0)]),
                ("low", vec![("skel_r_upperarm", x, -20.0), ("skel_r_forearm", x, -50.0)]),
                ("bent over", vec![("skel_spine1", x, 40.0), ("skel_spine3", x, 30.0), ("skel_r_upperarm", x, -60.0)]),
            ] {
                let place = Place { hold: 1.0, ..jason(&rig, [0.0; 3], &turns) };
                let to = rig.hands_to(&place);
                let palette = rig.palette(&place);
                let ([_, index, _, _, thumb], [_, wrists]) = (rig.grips.unwrap(), rig.arms.unwrap());
                let of = |b: usize| moved(&palette[b], rig.bones[b].at);
                let theirs = |b: usize| -> [f32; 3] { std::array::from_fn(|k| place.pose.as_deref().unwrap()[b][k]) };
                let left = apart(bend(of(index[1]), of(thumb[1])), bend(theirs(index[1]), theirs(thumb[1])));
                println!("{name}, {what}: hands to {to:?}, {:?} m; or her arm to theirs: {left:.3} m short, its wrist at {:.3?}", to.map(|t| dot(t[1], t[1]).sqrt()), of(wrists[1]));
                assert!(to.is_some(), "{name}, {what}: the hands are not taken along");
            }
        }
    }

    #[test]
    fn the_first_model_is_as_it_was() {
        let Some(mut rig) = file().map(|f| rig(&f).unwrap()) else { return };
        rig.beside = None;
        let [ankles, _] = rig.feet.unwrap();
        if rig.strands.len() != 146 || (rig.size.arm - 1.0).abs() > 1e-3 {
            println!("another model: nothing to hold it against");
            return;
        }
        #[rustfmt::skip]
        const WAS: [[[f32; 3]; 6]; 5] = [
            [[0.1359, -0.0179, -0.8939], [-0.1359, -0.0179, -0.8939], [0.0, 0.0087, 0.4744], [-0.5227, -0.1450, 0.1233], [0.1588, 0.0476, -0.0089], [-0.0018, 0.0760, 0.2418]],
            [[0.1359, -0.0179, -0.8939], [-0.1359, -0.0179, -0.8939], [0.0, 0.0087, 0.4744], [-0.2203, -0.1594, -0.0519], [-0.0493, 0.0476, 0.0536], [-0.0018, 0.0760, 0.2418]],
            [[0.1359, -0.0179, -0.8939], [-0.1359, -0.0179, -0.8939], [0.0, -0.0348, 0.4775], [-0.0914, -0.3404, 0.0335], [0.0432, 0.0804, 0.0186], [-0.0018, 0.0617, 0.2519]],
            [[0.1359, -0.3837, -0.8085], [-0.1359, 0.5156, -0.6430], [0.0, 0.0087, 0.4744], [-0.5227, -0.1450, 0.1233], [0.1588, 0.0476, -0.0089], [-0.0018, 0.0644, 0.2474]],
            [[0.1359, -0.2591, -0.5097], [-0.1359, -0.0231, -0.5099], [0.0, 0.0087, 0.4744], [-0.5227, -0.1450, 0.1233], [0.1588, 0.0476, -0.0089], [-0.0009, 0.0755, 0.2439]],
        ];
        let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let poses = [
            vec![],
            vec![("skel_l_upperarm", [0.0, 1.0, 0.0], 42.0), ("skel_r_upperarm", [0.0, 1.0, 0.0], -42.0)],
            vec![("skel_l_upperarm", z, -75.0), ("skel_r_upperarm", z, 75.0), ("skel_spine3", x, 10.0)],
            vec![("skel_l_thigh", x, -25.0), ("skel_r_thigh", x, 20.0), ("skel_r_calf", x, 40.0), ("skel_l_upperarm", x, 30.0)],
            vec![("skel_l_thigh", x, -80.0), ("skel_l_calf", x, 100.0), ("skel_r_thigh", x, -60.0), ("skel_r_calf", x, 110.0)],
        ];
        let begun = Instant::now();
        let mut last: Option<Swung> = None;
        let mut most = 0.0f32;
        for (n, (turns, was)) in poses.iter().zip(&WAS).enumerate() {
            let place = Place { tick: n as u64 + 1, told: begun + Duration::from_millis(40 * n as u64), ..jason(&rig, [10.0, -5.0, 2.0], turns) };
            let mut free = rig.palette(&place);
            last = Some(rig.swung(last.as_ref(), &mut free, &place));
            let holds = rig.palette(&Place { hold: 1.0, back: BACK, ..place.clone() });
            let of = |m: &[Move], b: usize| moved(&m[b], rig.bones[b].at);
            let tips = &last.as_ref().unwrap().tips;
            let middle = std::array::from_fn(|k| tips.iter().map(|t| t[k]).sum::<f32>() / tips.len() as f32);
            let now = [
                of(&free, ankles[0]),
                of(&free, ankles[1]),
                of(&free, rig.head.unwrap()),
                of(&holds, rig.arms.unwrap()[1][1]),
                rig.hands_to(&place).unwrap()[1],
                middle,
            ];
            for (i, (now, was)) in now.iter().zip(was).enumerate() {
                let near = if i == 5 { 0.02 } else { 1e-3 };
                if i != 5 {
                    most = most.max(apart(*now, *was));
                }
                assert!(apart(*now, *was) < near, "pose {n}, point {i}: {now:?}, was {was:?}");
            }
        }
        println!("the first model: {:.2} mm from where it was at most", most * 1000.0);
    }

    #[test]
    fn uneven_ticks_do_not_shake_the_strands() {
        let Some(rig) = file().map(|f| rig(&f).unwrap()) else { return };
        let begun = Instant::now();
        for goes in [0.24f32, 2.0] {
            let mut last: Option<Swung> = None;
            let mut shaken = 0.0f32;
            for tick in 1..=150u64 {
                let told = begun + Duration::from_millis(40 * tick + if tick % 2 == 0 { 6 } else { 0 });
                let place = Place { tick, told, ..posed(&rig, [0.0, -goes * tick as f32, 0.0], 1.08, &[]) };
                let mut palette = rig.palette(&place);
                let new = rig.swung(last.as_ref(), &mut palette, &place);
                if let Some(l) = last.as_ref().filter(|_| tick > 100) {
                    shaken = new.tips.iter().zip(&l.tips).enumerate().filter(|(i, _)| !rig.stirred(*i)).fold(shaken, |most, (_, (a, b))| most.max(apart(*a, *b)));
                }
                last = Some(new);
            }
            println!("{goes} m a tick: shaken {shaken} m");
            assert!(shaken < 0.006, "{goes}: {shaken}");
        }
    }

    #[test]
    fn a_frame_without_a_tick_is_a_frame() {
        let Some(rig) = file().map(|f| rig(&f).unwrap()) else { return };
        let begun = Instant::now();
        let at = |n: u64| [0.0, -0.06 * n as f32, 0.0];
        let when = |n: u64| begun + Duration::from_millis(33 * n);
        let walks = |n: u64, tick: u64| Place { tick, told: when(n), ..posed(&rig, at(n), 1.08, &[]) };
        let made = |n: u64, tick: u64| Posed { pose: walks(n, tick).pose.unwrap(), tick, made: when(n) };
        let missed = untold(&walks(99, 99), &made(99, 99), &made(100, 99)).unwrap();
        assert_eq!((missed.tick, missed.told), (100, when(100)));
        assert!(apart(missed.at, at(100)) < 1e-3, "{:?}", missed.at);
        assert!(apart(missed.pose.as_ref().unwrap()[0][..3].try_into().unwrap(), made(99, 99).pose[0][..3].try_into().unwrap()) == 0.0);
        let goes = |own: bool| {
            let mut last: Option<Swung> = None;
            let mut most = 0.0f32;
            for n in 1..=130u64 {
                let place = match n {
                    100 if own => Place { pose: walks(100, 100).pose, ..missed.clone() },
                    100 => continue,
                    _ => walks(n, n),
                };
                let mut palette = rig.palette(&place);
                let new = rig.swung(last.as_ref(), &mut palette, &place);
                if let Some(l) = last.as_ref().filter(|_| n > 99) {
                    most = new.tips.iter().zip(&l.tips).enumerate().filter(|(i, _)| !rig.stirred(*i)).fold(most, |m, (_, (a, b))| m.max(apart(*a, *b)));
                }
                last = Some(new);
            }
            most
        };
        println!("shaken with a tick of its own {} m", goes(true));
        assert!(goes(true) < 0.003);
        let mut far = made(100, 99);
        far.pose = far.pose.iter().map(|b| [b[0] + 50.0, b[1], b[2], b[3], b[4], b[5], b[6]]).collect();
        assert!(untold(&walks(99, 99), &made(99, 99), &far).is_none());
    }

    #[test]
    fn what_is_kept_of_one_model_is_not_for_the_next() {
        let Some(file) = file() else { return };
        let (one, next) = (rig(&file).unwrap(), rig(&file).unwrap());
        assert_ne!(one.serial, next.serial);
        assert!(!choose(0, "a.dpm", 1.0) && chosen(0) == 0);
    }

    #[test]
    fn who_is_at_the_players_place() {
        let at = [-2000.0f32, 1500.0, 30.0];
        assert!(theirs([-2000.3, 1500.3, 29.0], at));
        assert!(!theirs([-2000.5, 1500.5, 30.0], at));
        assert!(!theirs([-2000.0, 1500.0, 32.0], at));
        assert!(!theirs([0.0; 3], [0.0, 0.1, -0.7]));
        assert_eq!(left_out(), [[0.0; 4]; MANY]);
    }

    #[test]
    fn what_is_tried_begins_as_it_was() {
        for which in 0..TRIALS.len() as i32 {
            assert_eq!(trial(which, 0), 0);
        }
        let before = Tried { roughen: 0.0, margin: 0.5, once: false, listed: true, skin: 0.0, soft: 0.0, vivid: 1.0, rim: 0.0, clean: false };
        assert_eq!(tried(), before);
        assert_eq!([-1, TRIALS.len() as i32, i32::MIN, i32::MAX].map(|which| trial(which, 0)), [-1; 4]);
        for (which, many) in (0i32..).zip(TRIALS) {
            let last = many as i32 - 1;
            for value in 0..=last {
                assert_eq!([trial(which, value), trial(which, -1)], [value; 2]);
            }
            assert_eq!([last + 1, i32::MAX, i32::MIN].map(|value| trial(which, value)), [last; 3]);
        }
        assert_eq!(tried(), Tried { roughen: ROUGHEN[2], margin: MARGIN[2], once: true, listed: false, skin: 1.0, soft: 3.0, vivid: VIVID[2], rim: RIM[2], clean: crate::grano::wanted() });
        for which in 0..TRIALS.len() as i32 {
            assert_eq!(trial(which, 0), 0);
        }
        assert_eq!(tried(), before);
    }

    #[test]
    fn whose_grain_is_cleaned() {
        let into = DrawnInto { targets: [1, 2, 3, 4, 5, 6], size: [1280, 720], frame: 100 };
        assert!([100, 101, 104].into_iter().all(|now| fresh_into(&into, [1280, 720], now)));
        assert!([0, 99, 105, u64::MAX].into_iter().all(|now| !fresh_into(&into, [1280, 720], now)));
        assert!(!fresh_into(&into, [1920, 1080], 100) && !fresh_into(&into, [720, 1280], 100));
        assert_eq!(drawn_into([1280, 720]), None);
        assert!(SOURCE.contains(crate::grano::MARK) && MANY <= 6);
        for (who, listed, clean) in (0..MANY).flat_map(|w| [(w, true, true), (w, false, true), (w, true, false), (w, false, false)]) {
            let word = marked(who, &Tried { listed, clean, ..tried() });
            assert_eq!([word & 1, word >> 1 & 1, word >> 2], [listed.into(), clean.into(), if clean { who as u32 } else { 0 }]);
        }
    }

    #[test]
    fn a_skin_is_put_beside_the_normals() {
        let (file, ..) = small();
        let word = |file: &[u8], i: usize| u32::from_le_bytes(file[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
        let (side, at) = (word(&file, 8), word(&file, 7));
        let skin: Vec<u8> = [&b"PIEL"[..], &512u32.to_le_bytes()].concat().into_iter().chain((0..512 * 512).map(|i| if i % 512 < 256 { 255 } else { 0 })).collect();
        let with = with_skin(file.clone(), &skin).unwrap();
        assert_eq!((with.len(), word(&with, 23), sound(&with)), (file.len(), 1, sound(&file)));
        let (mut level, mut from) = (side, at);
        while level > 1 {
            for (x, y) in [(0, 0), (level / 2 - 1, level - 1), (level / 2, 0), (level - 1, level / 2)] {
                assert_eq!(with[from + (y * level + x) * 4 + 2], if x < level / 2 { 255 } else { 0 }, "{level} {x} {y}");
            }
            from += level * level * 4;
            level /= 2;
        }
        assert_eq!(with[from + 2], 128);
        for (i, (a, b)) in file.iter().zip(&with).enumerate() {
            let normals = i >= at && i < from + 4;
            assert!(a == b || (normals && (i - at) % 4 == 2) || (92..96).contains(&i), "{i}");
        }
        assert!(with_skin(file.clone(), &skin[1..]).is_err() && with_skin(file.clone(), &skin[..skin.len() - 1]).is_err());
        assert!(with_skin(vec![0; 100], &skin).is_err());
    }

    #[test]
    fn what_is_tried_is_what_the_title_does() {
        assert!((ROUGHEN[1] - 0.159_154_94).abs() < 1e-7 && ROUGHEN[2] == 2.0 * ROUGHEN[1]);
        let read = |x: f32| {
            let x = (x * 255.0).round() / 255.0;
            (x * f32::from_bits(0x40b8_4a12) - 2.879_521) * (x * 2.0 - 1.0).abs()
        };
        let [none, some, more] = MARGIN.map(read);
        assert!(none.abs() < 1e-4 && (0.1..0.2).contains(&some) && (0.35..0.5).contains(&more), "{none} {some} {more}");
    }

    #[test]
    fn the_constants_lie_where_the_shader_reads_them() {
        use std::mem::offset_of;
        let at = [
            offset_of!(Constants, centre),
            offset_of!(Constants, bones),
            offset_of!(Constants, centre_before),
            offset_of!(Constants, farther),
            offset_of!(Constants, jitter),
            offset_of!(Constants, vector_scale),
            offset_of!(Constants, lift),
            offset_of!(Constants, roughen),
            offset_of!(Constants, margin),
            offset_of!(Constants, listed),
            offset_of!(Constants, skin),
            offset_of!(Constants, soft),
            offset_of!(Constants, sun),
            offset_of!(Constants, head),
            offset_of!(Constants, vivid),
            offset_of!(Constants, rim),
        ];
        assert_eq!(at, [32, 35, 36, 39, 40, 44, 46, 47, 48, 49, 50, 51, 52, 55, 58, 59].map(|word| word * 4));
    }

    #[test]
    fn the_card_is_given_the_indices_of_the_file() {
        let (file, index, _) = small();
        let list = list_of(&file, sound(&file).unwrap(), 0x1_0000_0000);
        assert_eq!((list.BufferLocation, list.SizeInBytes, list.Format), (0x1_0000_0000 + index as u64, 12, DXGI_FORMAT_R32_UINT));
        let mut askew = file.clone();
        askew[16] += 1;
        assert_eq!(sound(&askew), None);
    }

    #[test]
    fn an_arm_is_taken_to_the_models_hands() {
        let (Ok(model), Ok(arm)) = (std::env::var("LARP_DIBUJO_MODELO"), std::env::var("LARP_DIBUJO_ARMA")) else { return };
        let (own, file) = (rig(&std::fs::read(model).unwrap()).unwrap(), std::fs::read(arm).unwrap());
        let its = rig(&file).unwrap();
        let mut taken = file.clone();
        let (indices, right) = fitted(&mut taken, &own).unwrap();
        assert!(right > 0 && right <= indices);
        let word = |i: usize| u32::from_le_bytes(file[i * 4..i * 4 + 4].try_into().unwrap());
        let (vertices, start) = (word(3) as usize, word(5) as usize);
        let bone = |name: &str| own.ids.iter().position(|&id| id == joaat(name)).unwrap();
        let palm = |rig: &Rig, side: &str| -> [f32; 3] {
            let of = ["finger11", "finger21", "finger41"].map(|name| rig.bones[bone(&format!("skel_{side}_{name}"))].at);
            std::array::from_fn(|k| (of[0][k] + of[1][k] + of[2][k]) / 3.0)
        };
        let at = |file: &[u8], v: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(file[start + v * 40 + k * 4..][..4].try_into().unwrap())) };
        for v in 0..vertices {
            let side = if usize::from(file[start + v * 40 + 32]) == bone("skel_r_hand") { "r" } else { "l" };
            let (before, after) = (palm(&its, side), palm(&own, side));
            let (from, to) = (at(&file, v), at(&taken, v));
            assert!((0..3).all(|k| ((to[k] - after[k]) - (from[k] - before[k])).abs() < 1e-4), "{v}: {from:?} {to:?}");
        }
        let mut same = file.clone();
        fitted(&mut same, &its).unwrap();
        assert!((0..vertices).all(|v| at(&same, v) == at(&file, v)));
        let mut lies = file.clone();
        lies[92..96].copy_from_slice(&(indices + 3).to_le_bytes());
        assert!(fitted(&mut lies, &own).is_err());
        let mut lies = file.clone();
        lies[start + 36..start + 38].copy_from_slice(&[128, 127]);
        assert!(fitted(&mut lies, &own).is_err());
    }

    #[test]
    fn a_picture_of_the_model() {
        let (Ok(folder), Ok(model)) = (std::env::var("LARP_DIBUJO_FOTO"), std::env::var("LARP_DIBUJO_MODELO")) else { return };
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        const SIZE: [u32; 2] = [1280, 1024];
        for (which, value) in (0..).zip(std::env::var("LARP_DIBUJO_PRUEBA").unwrap_or_default().split(',')) {
            if let Ok(value) = value.trim().parse() {
                assert_eq!(trial(which, value), value);
            }
        }
        let bytes = [4u32, 4, 4, 4, 4, 4];
        // SAFETY: a device, queue and list of the test's own; the wait below
        // ends their use before anything is read or dropped.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let made = make(&device, &model_file(&model).unwrap()).unwrap();
            if let Ok(arm) = std::env::var("LARP_DIBUJO_ARMA") {
                let arm = arm_for(&device, &mut std::fs::read(arm).unwrap(), &made.rig).unwrap();
                *held(&made.arm) = Some(Arc::new(arm));
            }
            let heap = |kind| {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 6, ..Default::default() };
                device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc).unwrap()
            };
            let (targets, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
            let resource = |kind, desc: &D3D12_RESOURCE_DESC, state| {
                let mut made: Option<ID3D12Resource> = None;
                let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made).unwrap();
                made.unwrap()
            };
            let texture = |format, flags, state| {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: SIZE[0].into(),
                    Height: SIZE[1],
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT(format),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: flags,
                    ..Default::default()
                };
                resource(D3D12_HEAP_TYPE_DEFAULT, &desc, state)
            };
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
            let first = targets.GetCPUDescriptorHandleForHeapStart();
            let handles: [D3D12_CPU_DESCRIPTOR_HANDLE; 6] = std::array::from_fn(|i| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: first.ptr + i * step });
            let planes: Vec<ID3D12Resource> = (0..6)
                .map(|i| {
                    let t = texture(FORMATS[i], D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    device.CreateRenderTargetView(&t, None, handles[i]);
                    t
                })
                .collect();
            let depth = texture(DEPTH_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE);
            let depth_handle = depths.GetCPUDescriptorHandleForHeapStart();
            device.CreateDepthStencilView(&depth, None, depth_handle);
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            l.OMSetRenderTargets(6, Some(handles.as_ptr()), false, Some(&depth_handle));
            for h in handles {
                l.ClearRenderTargetView(h, &[0.0; 4], None);
            }
            l.ClearDepthStencilView(depth_handle, D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, 0.0, 0, None);
            let mut w = vec![0f32; VIEW_WORDS];
            for (i, row) in [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]].iter().enumerate() {
                for j in 0..3 {
                    w[i * 4 + j] = row[j];
                    w[32 + j * 4 + i] = row[j];
                }
            }
            (w[15], w[47], w[16], w[21], w[27], w[30], w[51]) = (1.0, 1.0, 2.0 * 0.8, 2.0, -1.0, 0.05, 1.0);
            (w[48], w[49], w[50]) = (-1.2, 6.0, 0.1);
            let eye = Eye::of(&w.iter().map(|v| v.to_bits()).collect::<Vec<_>>()).unwrap();
            *held(&SUNLIT) = Some((unit([0.5, -0.5, 0.8]).unwrap(), Instant::now()));
            let x = [1.0, 0.0, 0.0];
            let walk = [
                ("skel_l_thigh", x, -35.0),
                ("skel_l_calf", x, 15.0),
                ("skel_r_thigh", x, 20.0),
                ("skel_r_calf", x, 45.0),
                ("skel_l_upperarm", [0.0, 1.0, 0.0], 35.0),
                ("skel_r_upperarm", [0.0, 1.0, 0.0], -35.0),
                ("skel_head", [0.0, 0.0, 1.0], 30.0),
            ];
            let aim = [
                ("skel_spine3", x, 12.0),
                ("skel_l_upperarm", [0.0, 0.0, 1.0], -70.0),
                ("skel_r_upperarm", [0.0, 0.0, 1.0], 70.0),
                ("skel_l_thigh", x, -60.0),
                ("skel_l_calf", x, 80.0),
            ];
            let mut side = walk.to_vec();
            side.push(("skel_pelvis", [0.0, 0.0, 1.0], 90.0));
            let at = [0.0; 3];
            let none = Place { who: 0, at, heading: std::f32::consts::PI, beside: [0.0; 2], pose: None, hold: 0.0, hands: 1.0, back: 0.0, goes: 0.0, face: [0.0; GESTURES], arm: 2, tick: 1, told: Instant::now() };
            let mut places = [none, posed(&made.rig, at, 1.08, &walk), posed(&made.rig, at, 1.08, &aim), posed(&made.rig, at, 1.08, &side)];
            for (place, gesture) in places.iter_mut().zip([2, CLOSE, 7, LOOK[0]]) {
                place.face[gesture] = 1.0;
                place.arm = 2;
            }
            for (i, place) in places.iter().enumerate() {
                let mut palette = made.rig.palette(place);
                let mut last: Option<Swung> = None;
                for tick in 1..=30 {
                    let run = Place { tick, told: place.told + Duration::from_millis(40 * tick), at: [0.0, -0.2 * tick as f32, 0.0], ..place.clone() };
                    palette = made.rig.palette(place);
                    last = Some(made.rig.swung(last.as_ref(), &mut palette, &run));
                }
                let palette: Arc<[Move]> = palette.into();
                let bones = made.palettes.put(&palette, &palette);
                let stand = Stand { at: [3.0 - 1.3 * i as f32, 0.0, 0.0] };
                let before = Stand { at: [stand.at[0] - 0.1, 0.0, 0.0] };
                record(&l, &made, &Shot { of: made.rig.serial, eye, stand, palette, before: (eye, before), bones, place: place.clone(), own: true, joined: false, lists: Vec::new(), sent: false }, SIZE, [1.0, 1.0], [0.0, 1.0]);
            }
            let row = SIZE[0] * 4;
            let mut backs = Vec::new();
            for (i, plane) in planes.iter().enumerate() {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(row * SIZE[1]),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let back = resource(D3D12_HEAP_TYPE_READBACK, &desc, D3D12_RESOURCE_STATE_COPY_DEST);
                l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            pResource: std::mem::transmute_copy(plane),
                            Subresource: 0,
                            StateBefore: D3D12_RESOURCE_STATE_RENDER_TARGET,
                            StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                        }),
                    },
                    ..Default::default()
                }]);
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&back),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT(FORMATS[i]),
                                Width: SIZE[0],
                                Height: SIZE[1],
                                Depth: 1,
                                RowPitch: SIZE[0] * bytes[i],
                            },
                        },
                    },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(plane),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                backs.push(back);
            }
            const MAP: u32 = 1280;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: MAP.into(),
                Height: MAP * 4,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT(SHADE_FORMAT),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                ..Default::default()
            };
            let map = resource(D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_DEPTH_WRITE);
            let map_handle = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: depth_handle.ptr + device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_DSV) as usize };
            device.CreateDepthStencilView(&map, None, map_handle);
            l.OMSetRenderTargets(0, None, false, Some(&map_handle));
            l.ClearDepthStencilView(map_handle, D3D12_CLEAR_FLAG_DEPTH, 1.0, 0, None);
            l.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: MAP as f32, Width: MAP as f32, Height: MAP as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
            l.RSSetScissorRects(&[RECT { left: 0, top: MAP as i32, right: MAP as i32, bottom: MAP as i32 * 2 }]);
            let z = unit([0.5, -0.5, 0.8]).unwrap();
            let x = unit([z[1], -z[0], 0.0]).unwrap();
            let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
            let (wide, deep) = (0.125, -0.0064);
            let mut clip = [[0.0f32; 4]; 4];
            for i in 0..3 {
                clip[i] = [x[i] * wide, y[i] * wide, z[i] * deep, 0.0];
            }
            clip[3] = [0.0, 0.0, 0.74, 1.0];
            for (i, place) in places.iter().enumerate() {
                let rows = whole_rows(&made.rig, place);
                let bones = made.palettes.put(&rows, &rows);
                record_shade(&l, &made, bones, [3.0 - 1.3 * i as f32, 0.0, 0.0], &Sun { clip, at: [1.0, 0.0, 0.0], scale: wide }, 2);
            }
            let map_back = {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(MAP * 2 * MAP * 4),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let back = resource(D3D12_HEAP_TYPE_READBACK, &desc, D3D12_RESOURCE_STATE_COPY_DEST);
                l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            pResource: std::mem::transmute_copy(&map),
                            Subresource: 0,
                            StateBefore: D3D12_RESOURCE_STATE_DEPTH_WRITE,
                            StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                        }),
                    },
                    ..Default::default()
                }]);
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&back),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R16_TYPELESS, Width: MAP, Height: MAP * 4, Depth: 1, RowPitch: MAP * 2 },
                        },
                    },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&map),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                back
            };
            l.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&l).unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
            device.GetDeviceRemovedReason().unwrap();
            {
                let mut at = std::ptr::null_mut();
                map_back.Map(0, None, Some(&mut at)).unwrap();
                let read = std::slice::from_raw_parts(at.cast::<u16>(), (MAP * MAP * 4) as usize);
                let each: Vec<usize> = read.chunks((MAP * MAP) as usize).map(|m| m.iter().filter(|&&d| d != u16::MAX).count()).collect();
                println!("shadow texels in each map: {each:?}");
                std::fs::write(format!("{folder}/sombra.bin"), std::slice::from_raw_parts(at.cast::<u8>(), (MAP * MAP * 8) as usize)).unwrap();
                map_back.Unmap(0, None);
                assert!(each[0] == 0 && each[2] == 0 && each[3] == 0 && (4_000..40_000).contains(&each[1]), "{each:?}");
            }
            for (i, back) in backs.iter().enumerate() {
                let mut at = std::ptr::null_mut();
                back.Map(0, None, Some(&mut at)).unwrap();
                let read = std::slice::from_raw_parts(at.cast::<u8>(), (row * SIZE[1]) as usize);
                std::fs::write(format!("{folder}/plano{i}.bin"), read).unwrap();
                back.Unmap(0, None);
            }
        }
    }

    #[test]
    fn a_larger_one_stands_on_the_same_ground() {
        assert!(grown(vec![0; 100], 1.06).is_err());
        let Some(file) = file() else { return };
        assert!(grown(file.clone(), 1.0).unwrap() == file);
        let word = |i: usize| u32::from_le_bytes(file[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
        let mut torn = file.clone();
        torn[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(grown(torn, 1.06).is_err());
        let floor = f32::from_bits(word(15) as u32);
        let three = |file: &[u8], at: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(file[at + k * 4..at + k * 4 + 4].try_into().unwrap())) };
        let places = (0..word(3)).map(|i| word(5) + i * 40);
        let places = places.chain((0..word(11)).map(|i| word(12) + i * 64 + 8));
        let places: Vec<usize> = places.chain((0..word(20)).flat_map(|i| [word(21) + i * 32 + 4, word(21) + i * 32 + 16])).collect();
        let ways: Vec<usize> = (0..word(19) * word(16)).map(|i| word(18) + i * 24).collect();
        let ends = |file: &[u8], palette: &[Move]| {
            (0..word(3)).fold([f32::MAX, f32::MIN], |[low, high], v| {
                let at = word(5) + v * 40;
                let p = three(file, at);
                let z: f32 = (0..4).map(|i| moved(&palette[usize::from(file[at + 32 + i])], p)[2] * f32::from(file[at + 36 + i]) / 255.0).sum();
                [low.min(z), high.max(z)]
            })
        };
        let was = rig(&file).unwrap();
        for by in [1.06f32, 0.8, 1.25] {
            let new = grown(file.clone(), by).unwrap();
            assert_eq!((new.len(), sound(&new)), (file.len(), sound(&file)));
            let mut lengths = vec![false; file.len() / 4];
            for (all, from) in [(&places, [0.0, 0.0, floor]), (&ways, [0.0; 3])] {
                for &at in all {
                    let (a, b) = (three(&file, at), three(&new, at));
                    assert!((0..3).all(|k| (b[k] - from[k] - (a[k] - from[k]) * by).abs() < 1e-5), "{at}: {a:?} {b:?}");
                    lengths[at / 4..at / 4 + 3].fill(true);
                }
            }
            assert!(file.chunks(4).zip(new.chunks(4)).zip(&lengths).all(|((a, b), length)| *length || a == b), "{by}: more than lengths");
            let now = rig(&new).unwrap();
            assert_eq!((now.floor, now.thigh, now.hips, now.strands.len()), (was.floor, was.thigh, was.hips, was.strands.len()));
            for (i, (a, b)) in was.bones.iter().zip(&now.bones).enumerate() {
                let Some(p) = a.parent else { continue };
                assert!((apart(b.at, now.bones[p].at) - apart(a.at, was.bones[p].at) * by).abs() < 1e-5, "bone {i}");
            }
            for (a, b) in was.strands.iter().zip(&now.strands) {
                assert!((apart(b.at, b.tip) - apart(a.at, a.tip) * by).abs() < 1e-5);
            }
            if by == 1.06 {
                assert!([(was.size.arm, now.size.arm), (was.size.across, now.size.across)].iter().all(|(a, b)| (b - (a * by).min(1.5)).abs() < 1e-4));
            }
            let stands = jason(&was, [0.0; 3], &[]);
            for (what, place) in [("as made", Place { pose: None, ..stands.clone() }), ("as Jason stands", stands)] {
                let ([low, high], [low_now, high_now]) = (ends(&file, &was.palette(&place)), ends(&new, &now.palette(&place)));
                println!("{by}, {what}: soles {:.4} -> {:.4} m from the ground, {:.4} -> {:.4} m tall", low - floor, low_now - floor, high - low, high_now - low_now);
                let near = if place.pose.is_none() { 1e-3 } else { 0.03 };
                assert!((low_now - floor - (low - floor) * by).abs() < near && ((high_now - low_now) / (high - low) - by).abs() < near, "{by}, {what}");
            }
        }
    }

    static NOW: [Mutex<Vec<[f32; 7]>>; MANY] = [const { Mutex::new(Vec::new()) }; MANY];
    unsafe extern "C" fn reads(who: u32, to: *mut f32, room: i32) -> i32 {
        let pose = held(&NOW[who as usize]);
        if pose.len() > room as usize {
            return 0;
        }
        // SAFETY: room for as many.
        unsafe { std::ptr::copy_nonoverlapping(pose.as_ptr(), to.cast(), pose.len()) };
        pose.len() as i32
    }

    #[test]
    fn several_are_drawn_each_as_if_alone() {
        let (true, Ok(one), Ok(other)) = (on(), std::env::var("LARP_DIBUJO_MODELO"), std::env::var("LARP_DIBUJO_OTRO")) else { return };
        const SIZE: [u32; 2] = [1280, 1024];
        const MAP: u32 = 1280;
        let put = |who: usize, path: &str, by: f32| {
            assert!(choose(who, path, by));
            while chosen(who) == 1 {
                std::thread::sleep(Duration::from_millis(5));
            }
            chosen(who)
        };
        assert!(!choose(MANY, &one, 1.0) && chosen(MANY) == 0 && !choose(1, &one, f32::NAN) && !place(MANY, 0.0, 0.0, 0.0, 0.0, &[]));
        assert_eq!([put(0, &one, 1.0), put(1, &other, 1.0), put(2, &one, 1.06), put(3, &one, 1.0), put(4, "none.dpm", 1.0)], [2, 2, 2, 2, 4]);
        let before = made(1).unwrap();
        assert!(put(1, "none.dpm", 1.0) == 3 && Arc::ptr_eq(&before, &made(1).unwrap()) && made(4).is_none() && [0, 2, 3].iter().all(|&who| chosen(who) == 2));
        drop(before);
        let models: [Arc<Made>; 4] = std::array::from_fn(|who| made(who).unwrap());
        use windows::core::Interface;
        assert!(models[0]._model.as_raw() == models[3]._model.as_raw() && models[0]._model.as_raw() != models[2]._model.as_raw());
        assert!((0..4).all(|a| (0..a).all(|b| models[a].rig.serial != models[b].rig.serial && models[a].palettes.address != models[b].palettes.address)));

        reader_of(Some(reads));
        *held(&SUNLIT) = Some((unit([0.5, -0.5, 0.8]).unwrap(), Instant::now()));
        let x = [1.0, 0.0, 0.0];
        let turns: [&[(&str, [f32; 3], f32)]; 4] = [
            &[("skel_l_thigh", x, -35.0), ("skel_r_calf", x, 45.0)],
            &[("skel_spine3", x, 12.0), ("skel_r_thigh", x, -60.0), ("skel_r_calf", x, 80.0)],
            &[("skel_head", [0.0, 0.0, 1.0], 30.0)],
            &[],
        ];
        let ats: [[f32; 3]; 4] = std::array::from_fn(|who| [3.0 - 1.5 * who as f32, 0.0, 0.0]);
        let poses: [Vec<[f32; 7]>; 4] = std::array::from_fn(|who| jason(&models[who].rig, ats[who], turns[who]).pose.unwrap().to_vec());
        let tell = |who: usize| {
            *held(&NOW[who]) = poses[who].clone();
            assert!(place(who, ats[who][0], ats[who][1], ats[who][2], std::f32::consts::PI, &poses[who]));
        };
        let eye = |aside: f32| {
            let mut w = vec![0f32; VIEW_WORDS];
            for (i, row) in [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]].iter().enumerate() {
                for j in 0..3 {
                    w[i * 4 + j] = row[j];
                    w[32 + j * 4 + i] = row[j];
                }
            }
            (w[15], w[47], w[16], w[21], w[27], w[30], w[51]) = (1.0, 1.0, 2.0 * 0.8, 2.0, -1.0, 0.05, 1.0);
            (w[48], w[49], w[50]) = (-0.75 + aside, 6.0, 0.1);
            Eye::of(&w.iter().map(|v| v.to_bits()).collect::<Vec<_>>()).unwrap()
        };
        let sun = {
            let z = unit([0.5, -0.5, 0.8]).unwrap();
            let x = unit([z[1], -z[0], 0.0]).unwrap();
            let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
            let mut clip = [[0.0f32; 4]; 4];
            for i in 0..3 {
                clip[i] = [x[i] * 0.125, y[i] * 0.125, z[i] * -0.0064, 0.0];
            }
            clip[3] = [0.0, 0.0, 0.74, 1.0];
            Sun { clip, at: [0.75, 0.0, 0.0], scale: 0.125 }
        };

        let device = &crate::host::host().unwrap().device;
        // SAFETY: as in the test above.
        let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }.unwrap();
        let picture = |drawn: &dyn Fn(&ID3D12GraphicsCommandList), shades: &dyn Fn(&ID3D12GraphicsCommandList), then: &dyn Fn(usize)| -> (Vec<Vec<u8>>, Duration) {
            // SAFETY: as in the test above.
            unsafe {
                let heap = |kind| device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 6, ..Default::default() }).unwrap();
                let (targets, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
                let resource = |kind, desc: &D3D12_RESOURCE_DESC, state| {
                    let mut made: Option<ID3D12Resource> = None;
                    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
                    device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made).unwrap();
                    made.unwrap()
                };
                let texture = |[width, height]: [u32; 2], format, flags, state| {
                    let desc = D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                        Width: width.into(),
                        Height: height,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        Format: DXGI_FORMAT(format),
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Flags: flags,
                        ..Default::default()
                    };
                    resource(D3D12_HEAP_TYPE_DEFAULT, &desc, state)
                };
                let next = |heap: &ID3D12DescriptorHeap, kind, i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i * device.GetDescriptorHandleIncrementSize(kind) as usize };
                let handles: [D3D12_CPU_DESCRIPTOR_HANDLE; 6] = std::array::from_fn(|i| next(&targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, i));
                let mut planes: Vec<ID3D12Resource> = (0..6).map(|i| texture(SIZE, FORMATS[i], D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET)).collect();
                for (plane, handle) in planes.iter().zip(handles) {
                    device.CreateRenderTargetView(plane, None, handle);
                }
                let (depth, map) = (texture(SIZE, DEPTH_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE), texture([MAP; 2], SHADE_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE));
                let [depth_handle, map_handle] = [0, 1].map(|i| next(&depths, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, i));
                device.CreateDepthStencilView(&depth, None, depth_handle);
                device.CreateDepthStencilView(&map, None, map_handle);
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let l: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                l.OMSetRenderTargets(6, Some(handles.as_ptr()), false, Some(&depth_handle));
                for h in handles {
                    l.ClearRenderTargetView(h, &[0.0; 4], None);
                }
                l.ClearDepthStencilView(depth_handle, D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, 0.0, 0, None);
                drawn(&l);
                l.OMSetRenderTargets(0, None, false, Some(&map_handle));
                l.ClearDepthStencilView(map_handle, D3D12_CLEAR_FLAG_DEPTH, 1.0, 0, None);
                l.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: MAP as f32, Height: MAP as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
                l.RSSetScissorRects(&[RECT { left: 0, top: 0, right: MAP as i32, bottom: MAP as i32 }]);
                shades(&l);
                planes.push(map);
                let backs: Vec<(ID3D12Resource, usize)> = planes
                    .iter()
                    .enumerate()
                    .map(|(i, plane)| {
                        let (size, format, texel, state) = if i < 6 { (SIZE, DXGI_FORMAT(FORMATS[i]), 4, D3D12_RESOURCE_STATE_RENDER_TARGET) } else { ([MAP; 2], DXGI_FORMAT_R16_TYPELESS, 2, D3D12_RESOURCE_STATE_DEPTH_WRITE) };
                        let long = size[0] * size[1] * texel;
                        let desc = D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: long.into(),
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        };
                        let back = resource(D3D12_HEAP_TYPE_READBACK, &desc, D3D12_RESOURCE_STATE_COPY_DEST);
                        l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                                    pResource: std::mem::transmute_copy(plane),
                                    Subresource: 0,
                                    StateBefore: state,
                                    StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                                }),
                            },
                            ..Default::default()
                        }]);
                        let to = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&back),
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: size[0], Height: size[1], Depth: 1, RowPitch: size[0] * texel } },
                            },
                        };
                        let from = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(plane),
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                        };
                        l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                        (back, long as usize)
                    })
                    .collect();
                l.Close().unwrap();
                then(l.as_raw() as usize);
                let begun = Instant::now();
                queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                queue.Signal(&fence, 1).unwrap();
                fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
                let took = begun.elapsed();
                device.GetDeviceRemovedReason().unwrap();
                let read = |(back, long): &(ID3D12Resource, usize)| {
                    let mut at = std::ptr::null_mut();
                    back.Map(0, None, Some(&mut at)).unwrap();
                    std::slice::from_raw_parts(at.cast::<u8>(), *long).to_vec()
                };
                (backs.iter().map(read).collect(), took)
            }
        };
        let of = |eye: Eye, whose: &[usize], then: &dyn Fn(usize)| {
            let drawn = |l: &ID3D12GraphicsCommandList| whose.iter().for_each(|&who| assert!(draw_of(who, l, eye, SIZE, None), "{who}"));
            let shades = |l: &ID3D12GraphicsCommandList| whose.iter().for_each(|&who| assert!(shade_of(who, l, &sun).is_some(), "{who}"));
            picture(&drawn, &shades, then).0
        };
        let nothing = |_: usize| {};
        let texel = |plane: usize| if plane < 6 { 4 } else { 2 };
        let bare = |plane: usize| if plane < 6 { vec![0u8; 4] } else { vec![0xFF; 2] };
        let together = |alone: &[&Vec<Vec<u8>>], all: &[Vec<u8>], what: &str| {
            for plane in 0..7 {
                let (n, clear) = (texel(plane), bare(plane));
                let (mut wrong, mut shared) = (0, 0);
                for (i, t) in all[plane].chunks(n).enumerate() {
                    let theirs: Vec<&[u8]> = alone.iter().map(|a| &a[plane][i * n..i * n + n]).filter(|t| *t != clear).collect();
                    shared += usize::from(theirs.len() > 1);
                    wrong += usize::from(if theirs.is_empty() { t != clear } else { !theirs.contains(&t) });
                }
                println!("{what}, plane {plane}: {wrong} texels otherwise than alone, {shared} of more than one");
                assert!(wrong == 0 && shared < 2000, "{what}, plane {plane}");
            }
        };

        let sure = models[0].rig.bones.len();
        tell(0);
        assert!((1..MANY).all(|who| shot(who, eye(0.0), &models[who.min(3)]).is_none()));
        let first = shot(0, eye(0.0), &models[0]).unwrap();
        (0..4).for_each(&tell);
        let again = shot(0, eye(0.001), &models[0]).unwrap();
        let bits = |m: &Move| m.map(|row| row.map(f32::to_bits));
        assert!(first.palette[..sure].iter().zip(&again.palette[..sure]).all(|(a, b)| bits(a) == bits(b)));

        let one_eye = eye(0.002);
        let alone: Vec<Vec<Vec<u8>>> = (0..4).map(|who| of(one_eye, &[who], &nothing)).collect();
        for (who, a) in alone.iter().enumerate() {
            let columns: Vec<usize> = a[0].chunks(4).enumerate().filter(|(_, t)| *t != [0; 4]).map(|(i, _)| i % SIZE[0] as usize).collect();
            let middle = columns.iter().sum::<usize>() as f32 / columns.len() as f32;
            let wanted = 640.0 + (ats[who][0] - 0.75) * 1.6 / 6.0 * 640.0;
            println!("{who}: {} texels, middle at column {middle:.0}, stands at {wanted:.0}", columns.len());
            assert!(columns.len() > 5000 && (middle - wanted).abs() < 50.0);
        }
        let parts: Vec<&Vec<Vec<u8>>> = alone.iter().collect();
        together(&parts, &of(one_eye, &[0, 1, 2, 3], &nothing), "all four");
        assert!(!SHOTS.iter().take(4).any(|s| held(s).0.is_empty()) && held(&SHOTS[4]).0.is_empty());

        (0..4).for_each(&tell);
        let late_eye = eye(0.003);
        let alone: Vec<Vec<Vec<u8>>> = [0, 2, 3].map(|who| of(late_eye, &[who], &nothing)).into();
        let was = of(late_eye, &[1], &nothing);
        (0..4).for_each(&tell);
        let late_eye_2 = eye(0.004);
        let changed = jason(&models[1].rig, ats[1], &[("skel_l_thigh", x, -80.0)]).pose.unwrap();
        let after = of(late_eye_2, &[0, 1, 2, 3], &|list| {
            crate::propio::posed(1, &changed);
            sending([list].into_iter());
        });
        let calm: Vec<Vec<Vec<u8>>> = [0, 2, 3].map(|who| of(late_eye_2, &[who], &nothing)).into();
        let moved_one = of(late_eye_2, &[1], &nothing);
        let differ = was[0].chunks(4).zip(moved_one[0].chunks(4)).filter(|(a, b)| (**a == [0; 4]) != (**b == [0; 4])).count();
        println!("posed late: {differ} texels of its outline changed");
        assert!(differ > 1000);
        drop(alone);
        let parts: Vec<&Vec<Vec<u8>>> = [&calm[0], &moved_one, &calm[1], &calm[2]].into();
        together(&parts, &after, "one posed late");

        (0..4).for_each(&tell);
        let gone_eye = eye(0.005);
        let alone: Vec<Vec<Vec<u8>>> = (0..4).map(|who| of(gone_eye, &[who], &nothing)).collect();
        drop(models);
        let all = of(gone_eye, &[0, 1, 2, 3], &|_| assert_eq!([put(3, "", 1.0), put(1, &one, 0.9)], [0, 2]));
        let parts: Vec<&Vec<Vec<u8>>> = alone.iter().collect();
        together(&parts, &all, "two let go of meanwhile");
        assert!(made(3).is_none() && !held(&CHOICE[3]).gone.is_empty() && held(&CHOICE[0]).gone.is_empty());
        let now = of(gone_eye, &[0, 2], &nothing);
        together(&[&alone[0], &alone[2]], &now, "the others after it");
        picture(&|l| assert!(!draw_of(3, l, gone_eye, SIZE, None) && !draw_of(5, l, gone_eye, SIZE, None)), &|l| assert!(shade_of(3, l, &sun).is_none()), &nothing);

        for who in [0, 2] {
            let model = made(who).unwrap();
            let mut took = Duration::ZERO;
            for i in 0..50 {
                std::thread::sleep(Duration::from_millis(40));
                let begun = Instant::now();
                tell(who);
                shot(who, eye(0.01 + 0.001 * (i + who * 200) as f32), &model).unwrap();
                took += begun.elapsed();
            }
            println!("{who}: {:?} a tick and frame, of {} strands", took / 50, model.rig.strands.len());
        }
        let many = |whose: &[usize]| {
            whose.iter().for_each(|&who| tell(who));
            let e = eye(0.9 + (whose.len() + whose.iter().sum::<usize>()) as f32 * 0.01);
            let drawn = |l: &ID3D12GraphicsCommandList| (0..200).for_each(|_| whose.iter().for_each(|&who| assert!(draw_of(who, l, e, SIZE, None))));
            let shades = |l: &ID3D12GraphicsCommandList| (0..80).for_each(|_| whose.iter().for_each(|&who| assert!(shade_of(who, l, &sun).is_some())));
            (0..8).map(|_| picture(&drawn, &shades, &nothing).1).min().unwrap() / 20
        };
        for whose in [&[][..], &[0], &[2], &[0, 2]] {
            println!("the card, ten passes and four maps of {whose:?}: {:?}", many(whose));
        }

        std::thread::sleep(STALE + Duration::from_millis(100));
        picture(&|l| (0..4).for_each(|who| assert!(!draw_of(who, l, eye(2.0), SIZE, None))), &|l| (0..4).for_each(|who| assert!(shade_of(who, l, &sun).is_none())), &nothing);
        reader_of(None);
    }

    #[test]
    fn as_many_threads_as_characters() {
        let (true, Ok(path)) = (on(), std::env::var("LARP_DIBUJO_MODELO")) else { return };
        for who in 0..MANY {
            assert!(choose(who, &path, 1.0));
        }
        while (0..MANY).any(|who| chosen(who) == 1) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!((0..MANY).all(|who| chosen(who) == 2));
        const TIMES: usize = 20_000;
        let rig = made(0).unwrap().rig.clone();
        let at = |who: usize| [20.0 * who as f32, 0.0, 0.0];
        let base: [Vec<[f32; 7]>; MANY] = std::array::from_fn(|who| jason(&rig, at(who), &[]).pose.unwrap().to_vec());
        let base = &base;
        let variant = |who: usize, i: usize| -> Vec<[f32; 7]> { base[who].iter().map(|b| [b[0], b[1], b[2] + 0.001 * (i % 50) as f32, b[3], b[4], b[5], b[6]]).collect() };
        let theirs = |who: usize, pose: &[[f32; 7]]| {
            let up = pose[0][2] - base[who][0][2];
            pose.len() == base[who].len() && pose.iter().zip(&base[who]).all(|(p, b)| p[0] == b[0] && p[1] == b[1] && (p[2] - b[2] - up).abs() < 1e-5)
        };
        for who in 0..MANY {
            *held(&NOW[who]) = base[who].clone();
            assert!(place(who, at(who)[0], 0.0, 0.0, 0.0, &base[who]));
        }
        let (over, drawn, read) = (AtomicBool::new(false), AtomicU32::new(0), AtomicU32::new(0));
        let begun = Instant::now();
        std::thread::scope(|s| {
            let tellers: Vec<_> = (0..MANY)
                .map(|who| {
                    let (variant, theirs) = (&variant, &theirs);
                    s.spawn(move || {
                        for i in 0..TIMES {
                            let pose = variant(who, i);
                            if i % 4 == 0 {
                                *held(&NOW[who]) = pose.clone();
                                assert!(place(who, at(who)[0], 0.0, 0.0, 0.0, &pose));
                            }
                            crate::propio::posed(who, &pose);
                            mouth(who, Some(who as f32), false);
                            assert!(held(&POSED[who]).last().is_some_and(|p| *p.pose == *pose), "{who}, {i}");
                            assert!(held(&TICKS[who]).iter().all(|p| p.who == who && theirs(who, p.pose.as_deref().unwrap())), "{who}, {i}");
                            assert!(held(&MOUTH[who]).jaw == Some(who as f32));
                        }
                    })
                })
                .collect();
            for k in 0..2 {
                let (over, drawn, read, theirs) = (&over, &drawn, &read, &theirs);
                s.spawn(move || {
                    let mut i = 0;
                    while !over.load(Relaxed) {
                        i += 1;
                        for who in 0..MANY {
                            let eye = Eye { clip: [[0.0; 4]; 4], jitter: [0.0; 2], at: [50.0 + k as f32, 1e-3 * (i % 5000) as f32, 1.0] };
                            let Some(made) = made(who) else { continue };
                            let Some(shot) = shot(who, eye, &made) else { continue };
                            assert!(shot.place.who == who && theirs(who, shot.place.pose.as_deref().unwrap()), "{who}");
                            drawn.fetch_add(1, Relaxed);
                            let mut pose = vec![[0.0; 7]; base[who].len()];
                            if let Some(got) = read_of(who, &mut pose) {
                                assert!(got as usize == pose.len() && theirs(who, &pose), "{who}");
                                read.fetch_add(1, Relaxed);
                            }
                        }
                    }
                });
            }
            let over_too = &over;
            s.spawn(move || {
                while !over_too.load(Relaxed) {
                    reader_of(Some(reads));
                    std::thread::sleep(Duration::from_millis(3));
                    reader_of(None);
                }
            });
            std::thread::sleep(Duration::from_millis(50));
            assert!(choose(5, "", 1.0) && choose(5, &path, 1.1) && choose(4, "none.dpm", 1.0));
            let failed: Vec<bool> = tellers.into_iter().map(|t| t.join().is_err()).collect();
            over.store(true, Relaxed);
            assert!(!failed.contains(&true), "{failed:?}");
        });
        while chosen(5) == 1 || chosen(4) == 1 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!([chosen(4), chosen(5)], [3, 2]);
        println!("{MANY} threads, {TIMES} poses each in {:?}, {} shots and {} readings meanwhile", begun.elapsed(), drawn.load(Relaxed), read.load(Relaxed));
        assert!(drawn.load(Relaxed) > 100 && read.load(Relaxed) > 100);

        static AT_IT: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn slow(who: u32, to: *mut f32, room: i32) -> i32 {
            if who == 2 {
                AT_IT.store(true, SeqCst);
                std::thread::sleep(Duration::from_millis(400));
                AT_IT.store(false, SeqCst);
            }
            // SAFETY: as this.
            unsafe { reads(who, to, room) }
        }
        reader_of(Some(slow));
        for who in 0..MANY {
            assert!(place(who, at(who)[0], 0.0, 0.0, 0.0, &base[who]));
        }
        let newest = |who: usize| held(&TICKS[who]).last().cloned().unwrap();
        std::thread::scope(|s| {
            let long = s.spawn(|| now(&newest(2)).is_some());
            while !AT_IT.load(SeqCst) {
                std::thread::yield_now();
            }
            let begun = Instant::now();
            for who in 0..MANY {
                assert!(place(who, at(who)[0], 0.0, 0.0, 0.0, &base[who]));
                crate::propio::posed(who, &base[who]);
                assert!(who == 2 || now(&newest(who)).is_some());
            }
            println!("all six while one is read slowly: {:?}", begun.elapsed());
            assert!(begun.elapsed() < Duration::from_millis(200) && AT_IT.load(SeqCst));
            reader_of(None);
            assert!(!AT_IT.load(SeqCst));
            assert!(long.join().unwrap());
        });
        assert!(now(&newest(1)).is_none());
    }

    #[test]
    fn the_shaders_compile() {
        crate::host::compile(SOURCE, windows::core::s!("corner"), windows::core::s!("vs_5_1")).expect("vertex shader");
        crate::host::compile(SOURCE, windows::core::s!("texel"), windows::core::s!("ps_5_1")).expect("pixel shader");
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub world_to_view: [[f32; 4]; 4],
    pub view_to_world: [[f32; 4]; 4],
    pub position: [f32; 3],
    pub scale: [f32; 2],
}

fn view_of_constants(words: &[u32]) -> Option<View> {
    if words.len() < 51 {
        return None;
    }
    let w = |i: usize| f32::from_bits(words[i]);
    let block = |at: usize| -> [[f32; 4]; 4] { std::array::from_fn(|r| std::array::from_fn(|c| w(at + r * 4 + c))) };
    let (rotation, inverse) = (block(0), block(32));
    let dot = |a: &[f32; 4], b: &[f32; 4]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let rotation_rows = (0..3).all(|i| {
        (0..3).all(|j| (dot(&rotation[i], &rotation[j]) - f32::from(u8::from(i == j))).abs() < 1e-3) && rotation[i][3] == 0.0
    });
    let no_translation = rotation[3] == [0.0, 0.0, 0.0, 1.0] && inverse[3] == [0.0, 0.0, 0.0, 1.0];
    let transposed = (0..3).all(|i| (0..3).all(|j| (rotation[i][j] - inverse[j][i]).abs() < 1e-4));
    let scale = [w(16), w(21)].map(|s| if s.is_finite() && s > 0.0 { s } else { 0.0 });
    if !(rotation_rows && no_translation && transposed) {
        return None;
    }
    let position = [w(48), w(49), w(50)];
    if !position.iter().all(|p| p.is_finite()) {
        return None;
    }
    let mut world_to_view = rotation;
    for j in 0..3 {
        world_to_view[3][j] = -(position[0] * rotation[0][j] + position[1] * rotation[1][j] + position[2] * rotation[2][j]);
    }
    world_to_view[3][3] = 1.0;
    Some(View { world_to_view, view_to_world: inverse, position, scale })
}

pub(crate) fn setting(name: &str) -> Option<String> {
    if let Ok(said) = std::env::var(format!("LARP_DIBUJO_{name}")) {
        return Some(said);
    }
    static FILE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let lines = FILE.get_or_init(|| {
        let Some(mods) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("mods"))) else {
            return Vec::new();
        };
        let file = mods.join("dibujo.ini");
        let Some(text) = std::fs::metadata(&file)
            .ok()
            .filter(|about| about.is_file() && about.len() <= SETTINGS_MOST)
            .and_then(|_| std::fs::read_to_string(&file).ok())
        else {
            return Vec::new();
        };
        let lines = settings_of(&text, &mods);
        tracing::info!(file = %file.display(), lines = lines.len(), "dibujo propio: settings read from the file");
        lines
    });
    lines.iter().find(|(key, _)| key == name).map(|(_, said)| said.clone())
}

const SETTINGS_MOST: u64 = 64 << 10;

fn settings_of(text: &str, mods: &std::path::Path) -> Vec<(String, String)> {
    let mut lines: Vec<(String, String)> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, said)) = line.split_once('=') else { continue };
        let (key, said) = (key.trim().to_ascii_uppercase(), said.trim());
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') || lines.iter().any(|(k, _)| *k == key) {
            continue;
        }
        let said = match key.as_str() {
            "MODELO" | "ARMA" if !said.is_empty() && !std::path::Path::new(said).has_root() => {
                mods.join(said).to_string_lossy().into_owned()
            }
            _ => said.to_owned(),
        };
        lines.push((key, said));
    }
    lines
}

#[cfg(test)]
mod settings_tests {
    use super::settings_of;
    use std::path::Path;

    #[test]
    fn a_file_says_what_its_lines_say() {
        let mods = Path::new("C:\\juego\\mods");
        let said = settings_of("\u{feff}# ours\r\n propio = 1 \r\n;no\r\nGRANO=0\r\nsin igual\r\nPROPIO=0\r\nMal Dicho=3\r\n=4\r\n", mods);
        assert_eq!(said, [("PROPIO".to_owned(), "1".to_owned()), ("GRANO".to_owned(), "0".to_owned())]);
    }

    #[test]
    fn a_model_not_rooted_is_inside_mods() {
        let mods = Path::new("C:\\juego\\mods");
        let said = settings_of("MODELO=Modelos\\a.dpm\nARMA=D:\\b.dpm\nOTRO=c.dpm\nPRUEBA=\n", mods);
        assert_eq!(said[0].1, mods.join("Modelos\\a.dpm").to_string_lossy());
        assert_eq!(said[1].1, "D:\\b.dpm");
        assert_eq!(said[2].1, "c.dpm");
        assert_eq!(said[3].1, "");
    }

    #[test]
    fn nothing_readable_says_nothing() {
        assert!(settings_of("", Path::new("mods")).is_empty());
        assert!(settings_of("\0\0\0\n====\n[seccion]\n", Path::new("mods")).is_empty());
    }
}
