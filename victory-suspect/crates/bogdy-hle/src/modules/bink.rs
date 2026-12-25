//! Skipping the title's intro videos (`VICTORY_SKIP_INTRO`, off unless
//! asked for). The title plays its videos through its own Bink DLL
//! (`Bink2Scarlett.dll`, Bink 2 with the title's own file callbacks: the
//! videos are read out of `movies.rpf` by the title, so no host path names
//! them). The DLL stays loaded and opens every video as before; only the
//! videos whose name is in the intro list are skipped, every other one
//! (TV, phone, cutscenes, menu backgrounds) plays untouched.
//!
//! A skipped video is put on its last frame before its first one is shown
//! and no frame of it is decoded, so the title's own end-of-video check
//! ends it at once (the way the console build's skip-by-button does). The
//! name is the one the title passes to `BinkOpenWithOptions`. A listed
//! video that loops (looked at on the first call after its open, once
//! `BinkSetWillLoop` has had its say) plays: it would never end.
//!
//! Which videos are the intro ones cannot be read from the title's data
//! without running it (`movies.rpf`'s table is encrypted and the executable
//! builds the names, `movies/` + `%s.bk2`, from data). So the intro list is
//! a switch, `VICTORY_SKIP_INTRO_LIST` (names separated by `,` `;` or
//! spaces; a name matches the video's file name without folder and
//! extension, or its whole name, case-insensitively; a trailing `*`
//! matches every name that starts so; `#WIDTHxHEIGHTxFRAMES` matches a
//! video of that size and length), with [`DEFAULT_INTRO`] used while it is
//! unset. While the skip is on, every video opened is logged with its name,
//! its shape key and whether it was skipped.
//!
//! The title opens its videos without a readable name (V2.1 logs: every
//! open is `(no name)`), so the default list keys the intro by its shape:
//! the boot sequence opens a 3840x2160 video of 450 frames (15 s at 30
//! fps) up to four times in its first seconds, and no video of that shape
//! was opened later in any of 61 logged sessions.
//!
//! Only the exports a player loop calls on an open video are wrapped, and
//! the opening (for the name); they all take at most four integer or
//! pointer arguments, so a wrapper passes the four argument registers on
//! unchanged. The wrappers are bound at load time whatever the switch says
//! (the settings file is read later); while no video is skipped each of
//! them only forwards to the DLL. Frame buffers, sound and the decoding
//! threads go straight to the DLL.
//!
//! The skip itself is the one VIctory Bogdy beta22 carried as
//! `VICTORY_SKIP_BINK`, keyed here by name or shape instead of by looping
//! flag so videos the game itself plays stay.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use bogdy_loader::{ImportResolver, Provenance, Resolution};
use bogdy_pe::ImportSymbol;

/// The switch: `1` (or `on`, `true`, `yes`) skips the intro videos.
pub const SWITCH: &str = "VICTORY_SKIP_INTRO";
/// The intro videos' names (see the module comment).
pub const LIST_SWITCH: &str = "VICTORY_SKIP_INTRO_LIST";

/// The intro videos while [`LIST_SWITCH`] is unset: the boot sequence's
/// 3840x2160, 450-frame video, by shape (the title gives no name).
pub const DEFAULT_INTRO: &[&str] = &["#3840x2160x450"];

/// Whether a switch value turns the skip on.
fn on(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

/// The list's names, lower case, without a `.bk2` extension.
fn parse_list(value: &str) -> Vec<String> {
    value
        .split([',', ';', ' ', '\t', '\r', '\n'])
        .map(|n| n.trim().trim_matches('"').to_ascii_lowercase())
        .map(|n| n.strip_suffix(".bk2").map(str::to_owned).unwrap_or(n))
        .filter(|n| !n.is_empty())
        .collect()
}

/// The video's file name without folder and extension, lower case
/// (`movies:/intro/studio_logo.bk2` -> `studio_logo`).
fn stem(name: &str) -> String {
    let file = name.rsplit(['/', '\\', ':']).next().unwrap_or(name);
    let file = match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("bk2") || ext.eq_ignore_ascii_case("bik") => {
            stem
        }
        _ => file,
    };
    file.trim().to_ascii_lowercase()
}

/// A video's shape key, `#WIDTHxHEIGHTxFRAMES`.
fn shape(width: u32, height: u32, frames: u32) -> String {
    format!("#{width}x{height}x{frames}")
}

/// Whether the video `name` is one of `list`'s.
fn listed(list: &[String], name: &str) -> bool {
    let whole = name.trim().to_ascii_lowercase();
    let whole = whole.strip_suffix(".bk2").unwrap_or(&whole);
    let stem = stem(name);
    list.iter().any(|entry| match entry.strip_suffix('*') {
        Some(prefix) => stem.starts_with(prefix) || whole.starts_with(prefix),
        None => *entry == stem || entry == whole,
    })
}

/// A switch's value (the test's own, on a test's thread: the settings'
/// values are global, and other tests change them).
fn switch(name: &str) -> Option<String> {
    #[cfg(test)]
    {
        tests::SWITCHES.with(|s| {
            s.borrow()
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        })
    }
    #[cfg(not(test))]
    bogdy_core::switches::var(name)
}

/// The skip's settings as the switches give them now: `None` while off,
/// else the intro list.
fn config() -> Option<Vec<String>> {
    if !on(switch(SWITCH).as_deref()) {
        return None;
    }
    Some(match switch(LIST_SWITCH) {
        Some(list) => parse_list(&list),
        None => DEFAULT_INTRO
            .iter()
            .map(|n| n.to_ascii_lowercase())
            .collect(),
    })
}

/// The start of Bink's video structure (`HBINK` points at it).
#[repr(C)]
#[allow(dead_code)] // the layout; not every field is read
struct Movie {
    width: u32,
    height: u32,
    frames: u32,
    /// The frame shown now, from 1.
    frame_num: u32,
    last_frame_num: u32,
    frame_rate: u32,
    frame_rate_div: u32,
    read_error: u32,
    open_flags: u32,
}
const _: () = assert!(std::mem::offset_of!(Movie, open_flags) == 0x20);

/// `open_flags`: the video starts over after its last frame.
const WILL_LOOP: u32 = 0x80;
/// `BinkOpen` flags under which the name is no text: a file handle, or the
/// video's bytes in memory.
const FILE_HANDLE: u32 = 0x0080_0000;
const FROM_MEMORY: u32 = 0x0400_0000;

/// The wrapped exports, in the order of [`WRAPPERS`].
const NAMES: [&str; 10] = [
    "BinkOpenWithOptions",
    "BinkClose",
    "BinkWait",
    "BinkShouldSkip",
    "BinkDoFrame",
    "BinkDoFrameAsync",
    "BinkDoFrameAsyncMulti",
    "BinkDoFrameAsyncWait",
    "BinkNextFrame",
    "BinkGoto",
];
const OPEN: usize = 0;
const CLOSE: usize = 1;

type Export = extern "system" fn(usize, usize, usize, usize) -> usize;

const WRAPPERS: [Export; 10] = [
    open,
    close,
    wait,
    should_skip,
    do_frame,
    do_frame_async,
    do_frame_async_multi,
    do_frame_async_wait,
    next_frame,
    goto,
];

/// The DLL's own address of each wrapped export (0 until bound).
static ORIGINALS: [AtomicUsize; 10] = [const { AtomicUsize::new(0) }; 10];
/// An open video that is skipped.
struct Skip {
    name: String,
    /// Its looping flag was looked at (on the first wrapped call after the
    /// open, when `BinkSetWillLoop` has had its say).
    checked: bool,
}

/// Open videos that are skipped (by handle), and their count: a wrapper
/// with none to skip only forwards.
static SKIPPED: Mutex<Option<HashMap<usize, Skip>>> = Mutex::new(None);
static SKIPPED_COUNT: AtomicUsize = AtomicUsize::new(0);

fn skipped_videos() -> MutexGuard<'static, Option<HashMap<usize, Skip>>> {
    SKIPPED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The address an import of `dll!name` found at `address` is bound to: a
/// wrapper when it is a wrapped Bink export.
pub fn wrap(dll: &str, name: &str, address: usize) -> usize {
    let is_bink = dll
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("bink"));
    if !is_bink || address == 0 {
        return address;
    }
    let Some(i) = NAMES.iter().position(|&n| n == name) else {
        return address;
    };
    // One Bink DLL: the wrappers call the first one's exports.
    let first = ORIGINALS[i].compare_exchange(0, address, Ordering::AcqRel, Ordering::Acquire);
    if first.is_err_and(|bound| bound != address) {
        tracing::warn!(dll, name, "a second Bink DLL: its videos are never skipped");
        return address;
    }
    WRAPPERS[i] as usize
}

/// Calls the DLL's own export `i`.
fn forward(i: usize, a: usize, b: usize, c: usize, d: usize) -> usize {
    let address = ORIGINALS[i].load(Ordering::Acquire);
    // SAFETY: only a wrapper calls this, and a wrapper is only bound once
    // its original is stored; every wrapped export takes at most four
    // integer or pointer arguments and returns an integer, a pointer or
    // nothing (see the module comment).
    let original: Export = unsafe { std::mem::transmute::<usize, Export>(address) };
    original(a, b, c, d)
}

/// The text at `name`, if it is a readable, NUL-terminated name of at most
/// 511 printable characters.
fn read_name(name: usize) -> Option<String> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
        PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
        PAGE_WRITECOPY, VirtualQuery,
    };
    const MAX: usize = 512;
    // `PAGE_EXECUTE` alone (and 0) is not readable.
    const READABLE: u32 = PAGE_READONLY
        | PAGE_READWRITE
        | PAGE_WRITECOPY
        | PAGE_EXECUTE_READ
        | PAGE_EXECUTE_READWRITE
        | PAGE_EXECUTE_WRITECOPY;
    if name < 0x10000 {
        return None;
    }
    // Readable up to where? Each region the bytes may lie in is asked.
    let mut readable_end = name;
    while readable_end < name + MAX {
        // SAFETY: an all-zero MEMORY_BASIC_INFORMATION is valid.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: asks about an address; writes only `info`.
        let n = unsafe {
            VirtualQuery(
                readable_end as *const _,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if n == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0
            || info.Protect & READABLE == 0
        {
            break;
        }
        readable_end = info.BaseAddress as usize + info.RegionSize;
    }
    let len = readable_end.saturating_sub(name).min(MAX);
    if len == 0 {
        return None;
    }
    // SAFETY: committed, readable bytes, as just asked.
    let bytes = unsafe { std::slice::from_raw_parts(name as *const u8, len) };
    let end = bytes.iter().position(|&b| b == 0)?;
    let text = &bytes[..end];
    (!text.is_empty() && text.iter().all(|&b| (0x20..0x7F).contains(&b) || b >= 0x80))
        .then(|| String::from_utf8_lossy(text).into_owned())
}

/// In place of `BinkOpenWithOptions(name, options, flags)`.
extern "system" fn open(name: usize, options: usize, flags: usize, d: usize) -> usize {
    let movie = forward(OPEN, name, options, flags, d);
    if movie == 0 {
        return movie;
    }
    let Some(list) = config() else {
        return movie;
    };
    let flags = flags as u32;
    let text = if flags & (FILE_HANDLE | FROM_MEMORY) == 0 {
        read_name(name)
    } else {
        None
    };
    // SAFETY: the DLL opened it; the handle points at the video structure.
    let m = unsafe { &*(movie as *const Movie) };
    let key = shape(m.width, m.height, m.frames);
    let skip = text.as_deref().is_some_and(|t| listed(&list, t)) || list.contains(&key);
    tracing::info!(
        name = text.as_deref().unwrap_or("(no name)"),
        key = text.as_deref().map(stem).unwrap_or_default(),
        shape = key,
        frames = m.frames,
        width = m.width,
        height = m.height,
        fps = format_args!(
            "{:.2}",
            f64::from(m.frame_rate) / f64::from(m.frame_rate_div.max(1))
        ),
        looping = m.open_flags & WILL_LOOP != 0,
        skip,
        "intro skip: video opened ({LIST_SWITCH} takes its key)"
    );
    if skip && m.frames > 0 {
        skipped_videos().get_or_insert_with(HashMap::new).insert(
            movie,
            Skip {
                name: text.unwrap_or_default(),
                checked: false,
            },
        );
        SKIPPED_COUNT.fetch_add(1, Ordering::Release);
    }
    movie
}

/// Whether `movie` is skipped; a skipped video is (kept) on its last frame.
fn skipped(movie: usize) -> bool {
    if movie == 0 || SKIPPED_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    let mut videos = skipped_videos();
    let Some(videos) = videos.as_mut() else {
        return false;
    };
    let Some(skip) = videos.get_mut(&movie) else {
        return false;
    };
    if !skip.checked {
        // A looping video never ends on its last frame: it would stay
        // there, undecoded, for good. Played instead (as beta22's skip
        // left looping videos alone).
        // SAFETY: the title passes the handle the DLL opened.
        let looping = unsafe { (*(movie as *const Movie)).open_flags } & WILL_LOOP != 0;
        if looping {
            if let Some(skip) = videos.remove(&movie) {
                SKIPPED_COUNT.fetch_sub(1, Ordering::Release);
                tracing::warn!(
                    name = skip.name,
                    "intro skip: listed video loops, so it plays (not skipped)"
                );
            }
            return false;
        }
        skip.checked = true;
    }
    // SAFETY: the title passes the handle the DLL opened; the DLL does not
    // run for this video any more (except to close it), the title reads
    // these fields.
    unsafe {
        let m = movie as *mut Movie;
        let frames = (*m).frames;
        (*m).frame_num = frames;
        (*m).last_frame_num = frames;
    }
    true
}

extern "system" fn close(movie: usize, a: usize, b: usize, c: usize) -> usize {
    if SKIPPED_COUNT.load(Ordering::Acquire) != 0
        && let Some(skip) = skipped_videos().as_mut().and_then(|s| s.remove(&movie))
    {
        SKIPPED_COUNT.fetch_sub(1, Ordering::Release);
        tracing::debug!(name = skip.name, "intro skip: skipped video closed");
    }
    forward(CLOSE, movie, a, b, c)
}

/// Generates the wrapper of export `$i` (in [`NAMES`]): it answers
/// `$skipped` for a skipped video and calls the DLL for any other.
macro_rules! wrapper {
    ($name:ident, $i:literal, $skipped:expr) => {
        extern "system" fn $name(movie: usize, a: usize, b: usize, c: usize) -> usize {
            if skipped(movie) {
                return $skipped;
            }
            forward($i, movie, a, b, c)
        }
    };
}

// No waiting for the frame's time; nothing to skip; decoding done at once
// (a started asynchronous decode is reported started and finished); no
// advancing or seeking off the last frame.
wrapper!(wait, 2, 0);
wrapper!(should_skip, 3, 0);
wrapper!(do_frame, 4, 0);
wrapper!(do_frame_async, 5, 1);
wrapper!(do_frame_async_multi, 6, 1);
wrapper!(do_frame_async_wait, 7, 1);
wrapper!(next_frame, 8, 0);
wrapper!(goto, 9, 0);

/// Resolves through `inner`, binding the title's Bink exports to the
/// wrappers above.
pub struct SkipIntro<'a> {
    pub inner: &'a dyn ImportResolver,
}

impl ImportResolver for SkipIntro<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        match (self.inner.resolve(dll, symbol), symbol) {
            (
                Resolution::Found {
                    address,
                    provenance: Provenance::Title,
                },
                ImportSymbol::Name { name, .. },
            ) => Resolution::Found {
                address: wrap(dll, name, address),
                provenance: Provenance::Title,
            },
            (found, _) => found,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The switches [`switch`] gives on this thread.
        pub(super) static SWITCHES: std::cell::RefCell<Vec<(&'static str, String)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn set(name: &'static str, value: Option<&str>) {
        SWITCHES.with(|s| {
            let mut s = s.borrow_mut();
            s.retain(|(n, _)| *n != name);
            if let Some(v) = value {
                s.push((name, v.to_owned()));
            }
        });
    }

    #[test]
    fn switch_values() {
        assert!(!on(None));
        assert!(!on(Some("")));
        assert!(!on(Some("0")));
        assert!(!on(Some("off")));
        assert!(on(Some("1")));
        assert!(on(Some(" ON ")));
        assert!(on(Some("true")));
    }

    #[test]
    fn list_and_names() {
        let list = parse_list(" Studio_Logo.bk2 ; legal,  intro_* \"studio\" ");
        assert_eq!(list, ["studio_logo", "legal", "intro_*", "studio"]);
        assert!(listed(&list, "movies:/studio_logo.bk2"));
        assert!(listed(&list, r"platform:\movies\LEGAL.bk2"));
        assert!(listed(&list, "movies/intro_part2.bk2"));
        assert!(listed(&list, "studio"));
        assert!(!listed(&list, "movies/tv_show_01.bk2"));
        assert!(!listed(&list, "movies/legal_tv.bk2"));
        assert!(!listed(&[], "movies/studio_logo.bk2"));
        assert_eq!(stem("a:/b/c/Name.BK2"), "name");
        assert_eq!(stem("plain"), "plain");
        assert!(parse_list("  ").is_empty());
    }

    #[test]
    fn reads_only_text_names() {
        let name = b"movies/intro.bk2\0";
        assert_eq!(
            read_name(name.as_ptr() as usize).as_deref(),
            Some("movies/intro.bk2")
        );
        assert_eq!(read_name(b"\x01\x02\0".as_ptr() as usize), None);
        assert_eq!(read_name(b"\0".as_ptr() as usize), None);
        assert_eq!(read_name(0), None);
        assert_eq!(read_name(0x1000), None);
    }

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static CLOSED: AtomicUsize = AtomicUsize::new(0);

    fn movie(frames: u32) -> usize {
        Box::into_raw(Box::new(Movie {
            width: 1920,
            height: 1080,
            frames,
            frame_num: 1,
            last_frame_num: 0,
            frame_rate: 30,
            frame_rate_div: 1,
            read_error: 0,
            open_flags: 0,
        })) as usize
    }
    fn at(movie: usize) -> &'static Movie {
        // SAFETY: a test video, leaked.
        unsafe { &*(movie as *const Movie) }
    }

    /// The DLL's open: a new video of 300 frames for any name.
    extern "system" fn dll_open(_: usize, _: usize, _: usize, _: usize) -> usize {
        movie(300)
    }
    extern "system" fn dll_wait(_: usize, _: usize, _: usize, _: usize) -> usize {
        CALLS.fetch_add(1, Ordering::Relaxed);
        7
    }
    extern "system" fn dll_next(movie: usize, _: usize, _: usize, _: usize) -> usize {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the test's own video.
        unsafe { (*(movie as *mut Movie)).frame_num += 1 };
        0
    }
    extern "system" fn dll_close(_: usize, _: usize, _: usize, _: usize) -> usize {
        CLOSED.fetch_add(1, Ordering::Relaxed);
        0
    }

    // The wrappers' state is global, so all of it in one test.
    #[test]
    fn skips_listed_videos_only() {
        let bind = |name: &str, f: Export| -> Export {
            let address = wrap("Bink2Scarlett.dll", name, f as usize);
            // SAFETY: either `f` or a wrapper of the same type.
            unsafe { std::mem::transmute::<usize, Export>(address) }
        };
        // Other DLLs and exports that are not wrapped stay as they are.
        assert_eq!(wrap("game.dll", "BinkWait", 0x1000), 0x1000);
        assert_eq!(wrap("Bink2Scarlett.dll", "BinkGetRects", 0x1000), 0x1000);

        let open = bind("BinkOpenWithOptions", dll_open);
        let wait = bind("BinkWait", dll_wait);
        let next = bind("BinkNextFrame", dll_next);
        let close = bind("BinkClose", dll_close);
        let do_async = bind("BinkDoFrameAsyncMulti", dll_wait);
        assert_ne!(wait as usize, dll_wait as *const () as usize);
        // A second Bink DLL keeps its own exports.
        assert_eq!(wrap("bink2other.dll", "BinkWait", 0x2000), 0x2000);

        let intro = b"movies:/studio_logo.bk2\0".as_ptr() as usize;
        let tv = b"movies:/tv_show.bk2\0".as_ptr() as usize;

        // Off (the default): every video plays, listed or not.
        set(LIST_SWITCH, Some("studio_logo"));
        let v = open(intro, 0, 0, 0);
        assert_eq!(wait(v, 0, 0, 0), 7);
        next(v, 0, 0, 0);
        assert_eq!(at(v).frame_num, 2);
        close(v, 0, 0, 0);
        assert_eq!(CALLS.load(Ordering::Relaxed), 2);

        // On: the listed video is on its last frame at its first wait, and
        // stays there; the DLL is not called until it is closed.
        set(SWITCH, Some("1"));
        let v = open(intro, 0, 0, 0);
        assert_eq!(wait(v, 0, 0, 0), 0);
        assert_eq!((at(v).frame_num, at(v).last_frame_num), (300, 300));
        assert_eq!(do_async(v, 0, 0, 0), 1);
        assert_eq!(next(v, 0, 0, 0), 0);
        assert_eq!(at(v).frame_num, 300);
        assert_eq!(CALLS.load(Ordering::Relaxed), 2);

        // A video not listed plays, so does a name passed as a handle.
        let other = open(tv, 0, 0, 0);
        assert_eq!(wait(other, 0, 0, 0), 7);
        let handle = open(intro, 0, FILE_HANDLE as usize, 0);
        assert_eq!(wait(handle, 0, 0, 0), 7);
        assert_eq!(CALLS.load(Ordering::Relaxed), 4);

        // A listed video set to loop after its open plays: it would never
        // end on its last frame.
        let looping = open(intro, 0, 0, 0);
        assert_eq!(SKIPPED_COUNT.load(Ordering::Relaxed), 2);
        // SAFETY: the test's own video.
        unsafe { (*(looping as *mut Movie)).open_flags |= WILL_LOOP };
        assert_eq!(wait(looping, 0, 0, 0), 7);
        assert_eq!(SKIPPED_COUNT.load(Ordering::Relaxed), 1);
        next(looping, 0, 0, 0);
        assert_eq!(at(looping).frame_num, 2);
        assert_eq!(CALLS.load(Ordering::Relaxed), 6);
        // The already skipped one stays skipped.
        assert_eq!(wait(v, 0, 0, 0), 0);

        close(v, 0, 0, 0);
        close(other, 0, 0, 0);
        close(handle, 0, 0, 0);
        close(looping, 0, 0, 0);
        assert_eq!(CLOSED.load(Ordering::Relaxed), 5);
        assert_eq!(SKIPPED_COUNT.load(Ordering::Relaxed), 0);
        assert!(skipped_videos().as_ref().unwrap().is_empty());
        // A null handle (a failed open) goes to the DLL.
        assert_eq!(wait(0, 0, 0, 0), 7);

        // On with no list given: the default list (the boot video's shape)
        // leaves this 1920x1080, 300-frame video alone.
        set(LIST_SWITCH, None);
        let v = open(intro, 0, 0, 0);
        assert_eq!(wait(v, 0, 0, 0), 7);
        close(v, 0, 0, 0);
        assert_eq!(SKIPPED_COUNT.load(Ordering::Relaxed), 0);

        // A shape key skips a video the title opens without a name.
        set(LIST_SWITCH, Some("#1920x1080x300"));
        let unnamed = open(0, 0, 0, 0);
        assert_eq!(wait(unnamed, 0, 0, 0), 0);
        assert_eq!(at(unnamed).frame_num, 300);
        close(unnamed, 0, 0, 0);
        assert_eq!(SKIPPED_COUNT.load(Ordering::Relaxed), 0);
        assert_eq!(DEFAULT_INTRO, ["#3840x2160x450"]);
        assert_eq!(shape(3840, 2160, 450), DEFAULT_INTRO[0]);
    }
}
