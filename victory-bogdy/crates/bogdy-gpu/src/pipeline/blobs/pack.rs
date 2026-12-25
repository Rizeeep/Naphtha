//! V2.7 (AMD): the entries of [`super`] also kept together in one file, read
//! whole at the start.
//!
//! On the reference PC (Radeon of 16 GB, a nearly full QLC NVMe SSD, Windows
//! Defender on) a start opened 107,890 entry files of about 1 KB each: 880 s
//! of reads summed over the 12 pipeline workers, and the start screen waited
//! about 2 min 20 s for them. Offline, the first pass over such files read
//! 500 to 1,100 a second with 12 threads (945 with 48); the same 107 MB in
//! one file were read in 0.3 to 0.8 s without the system's cache
//! (`backups/v27-research/loadbench`).
//!
//! - `pack-v1.bin` in the entries' folder, beside the `<xx>/` folders: a
//!   header ([`FILE_MAGIC`], [`VERSION`]), then records: [`REC_MAGIC`], the
//!   entry's 16-byte name, the blob's length (u32, little-endian) and the
//!   first 16 bytes of its blake3 hash, then the blob, the same bytes as the
//!   loose entry's.
//! - Only appended. A record cut short (a crash, a full disk) ends the file
//!   as read: what follows is ignored, and cut by the next writer. A later
//!   record of a name replaces an earlier one.
//! - The loose entries stay and are still written: the pack only copies
//!   them. A name the pack lacks, a record whose hash does not match and a
//!   blob the host refuses are taken from the loose entry as before, so the
//!   names and the blobs the host is given are the same as without it
//!   (runtime only, no PREPARE).
//! - Filled as a start goes: a blob read from its loose entry that the host
//!   took, and a blob compiled now, are appended by a thread of its own.
//! - One writer at a time across processes: `pack-v1.lock`, opened with no
//!   sharing and held while the process lives (PREPARE and a game at once:
//!   the second appends nothing). Readers share everything and check each
//!   record's hash.
//! - Rewritten (into a temporary file, flushed to disk, then renamed over
//!   it) when the last run whose start queue drained used less than half of
//!   a pack of 64 MiB or more, so entries of older translations do not pile
//!   up. The names a run used, to its end, are written at its end
//!   (`pack-v1.used`, a few MB at most); the rewrite runs at the start of the
//!   next run, once the pack was read, on the appender's thread at a below
//!   normal priority: not when the world starts. A name it dropped that this
//!   run takes from the copy in memory is appended again.
//! - Held in memory until the start's queue drains, then let go (its names
//!   kept, so nothing is appended twice); later reads go to the loose entries.
//! - `BOGDY_PIPELINE_PACK=0`: off, exactly as V2.6.0. Only on AMD cards.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// The switch: `0`, `off`, `false` or `no` turn the pack off.
pub(super) const SWITCH: &str = "BOGDY_PIPELINE_PACK";
pub(super) const FILE_NAME: &str = "pack-v1.bin";
const LOCK_NAME: &str = "pack-v1.lock";
const FILE_MAGIC: &[u8; 8] = b"VICPACK1";
const VERSION: u32 = 1;
const FILE_HEADER: usize = 32;
const REC_MAGIC: &[u8; 4] = b"VPK1";
const REC_HEADER: usize = 4 + 16 + 4 + 16;
/// A record that says it is longer is taken as the end of the file.
const MAX_BLOB: usize = 64 << 20;
/// A pack larger than this is not read (the loose entries are, and the
/// next start rewrites it with what the last run used).
const LOAD_MAX: u64 = 2 << 30;
/// The names the last run used, written at its end for the next start's rewrite.
const USED_NAME: &str = "pack-v1.used";
const USED_MAGIC: &[u8; 8] = b"VICUSED1";
/// Blobs waiting for the appender; past this a blob is not appended (it is
/// on disk as a loose entry anyway).
const QUEUE: usize = 16_384;
/// The smallest pack a start rewrites.
const COMPACT_MIN: u64 = 64 << 20;
/// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
/// `FILE_FLAG_SEQUENTIAL_SCAN`.
const SEQUENTIAL_SCAN: u32 = 0x0800_0000;

type Key = [u8; 16];

/// Whether the pack is used: on an AMD card unless the switch says no (the
/// card is not asked then).
fn wanted(value: Option<&str>, amd: impl FnOnce() -> bool) -> bool {
    !matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    ) && amd()
}

#[cfg(not(test))]
fn card_is_amd() -> bool {
    crate::vendor::card_vendor() == Some(crate::vendor::AMD)
}

/// The unit tests of [`super`] list no card (the pack's own tests use
/// [`Appender`] and [`load`] directly).
#[cfg(test)]
fn card_is_amd() -> bool {
    false
}

/// Whether this run uses the pack (decided once).
pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = super::entries().is_some() && wanted(std::env::var(SWITCH).ok().as_deref(), card_is_amd);
        if on {
            tracing::info!(
                "pipeline blobs: the entries are also kept in one file read whole at the start, the loose ones \
                 kept and read for what it lacks ({SWITCH}=0: the loose entries only, as V2.6)"
            );
        }
        on
    })
}

fn file_header() -> [u8; FILE_HEADER] {
    let mut header = [0u8; FILE_HEADER];
    header[..8].copy_from_slice(FILE_MAGIC);
    header[8..12].copy_from_slice(&VERSION.to_le_bytes());
    header
}

fn header_ok(bytes: &[u8]) -> bool {
    bytes.len() >= FILE_HEADER && &bytes[..8] == FILE_MAGIC && bytes[8..12] == VERSION.to_le_bytes()
}

fn hash16(blob: &[u8]) -> [u8; 16] {
    let mut hash = [0u8; 16];
    hash.copy_from_slice(&blake3::hash(blob).as_bytes()[..16]);
    hash
}

fn record_header(key: &Key, blob: &[u8]) -> [u8; REC_HEADER] {
    let mut header = [0u8; REC_HEADER];
    header[..4].copy_from_slice(REC_MAGIC);
    header[4..20].copy_from_slice(key);
    header[20..24].copy_from_slice(&(blob.len() as u32).to_le_bytes());
    header[24..].copy_from_slice(&hash16(blob));
    header
}

/// A record's name and blob length, if `header` is one.
fn parse_record(header: &[u8]) -> Option<(Key, usize)> {
    if header.len() < REC_HEADER || &header[..4] != REC_MAGIC {
        return None;
    }
    let key: Key = header[4..20].try_into().ok()?;
    let len = u32::from_le_bytes(header[20..24].try_into().ok()?) as usize;
    (len > 0 && len <= MAX_BLOB).then_some((key, len))
}

/// Each name's last record (its offset) and where the whole records end.
struct Scanned {
    at: HashMap<Key, usize>,
    end: usize,
}

/// The records of a pack's bytes; `None` if they are not a pack.
fn scan(bytes: &[u8]) -> Option<Scanned> {
    if !header_ok(bytes) {
        return None;
    }
    let mut at = HashMap::new();
    let mut pos = FILE_HEADER;
    while let Some((key, len)) = bytes.get(pos..pos + REC_HEADER).and_then(parse_record) {
        let next = pos + REC_HEADER + len;
        if next > bytes.len() {
            break;
        }
        at.insert(key, pos);
        pos = next;
    }
    Some(Scanned { at, end: pos })
}

/// The blob of the record at `pos`, if it is whole and its hash matches.
fn blob_at(bytes: &[u8], pos: usize) -> Option<&[u8]> {
    let (_, len) = parse_record(bytes.get(pos..pos + REC_HEADER)?)?;
    let blob = bytes.get(pos + REC_HEADER..pos + REC_HEADER + len)?;
    (bytes[pos + 24..pos + REC_HEADER] == hash16(blob)).then_some(blob)
}

/// Fills `buf` unless the stream ends first: the bytes read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// [`scan`] of a file read as a stream, by the appender: each name's last
/// record (offset and blob length) and the end of the whole records; `None`
/// without a pack header.
type Streamed = (HashMap<Key, (u64, usize)>, u64);

fn scan_stream(r: impl Read) -> io::Result<Option<Streamed>> {
    let mut r = BufReader::with_capacity(1 << 20, r);
    let mut head = [0u8; FILE_HEADER];
    if read_full(&mut r, &mut head)? != FILE_HEADER || !header_ok(&head) {
        return Ok(None);
    }
    let mut at = HashMap::new();
    let mut pos = FILE_HEADER as u64;
    let mut rec = [0u8; REC_HEADER];
    loop {
        if read_full(&mut r, &mut rec)? != REC_HEADER {
            break;
        }
        let Some((key, len)) = parse_record(&rec) else {
            break;
        };
        if io::copy(&mut (&mut r).take(len as u64), &mut io::sink())? != len as u64 {
            break;
        }
        at.insert(key, (pos, len));
        pos += (REC_HEADER + len) as u64;
    }
    Ok(Some((at, pos)))
}

/// A pack read whole.
struct Loaded {
    bytes: Vec<u8>,
    at: HashMap<Key, usize>,
}

impl Loaded {
    fn empty() -> Self {
        Loaded {
            bytes: Vec::new(),
            at: HashMap::new(),
        }
    }
}

enum State {
    /// Not read yet.
    Unread,
    /// Not used this run.
    Off,
    Loaded(Arc<Loaded>),
    /// Let go once the start's queue drained: its names, so none is
    /// appended twice.
    LetGo(Arc<HashSet<Key>>),
}

static STATE: RwLock<State> = RwLock::new(State::Unread);

/// Names whose pack record must not be used this run: refused by the host,
/// damaged, or compiled again.
static SUPERSEDED: Mutex<Option<HashSet<Key>>> = Mutex::new(None);
static ANY_SUPERSEDED: AtomicBool = AtomicBool::new(false);
/// Names this run took from the pack or appended to it (what a rewrite keeps).
static USED: Mutex<Option<HashSet<Key>>> = Mutex::new(None);
/// The start's queue drained this run: only then are its names written at
/// its end (a run ended at the start screen would drop most of the pack).
static DRAINED: AtomicBool = AtomicBool::new(false);
/// Names this start's rewrite left out: still in the copy in memory, so
/// taking one appends it again ([`took`]).
static DROPPED: Mutex<Option<HashSet<Key>>> = Mutex::new(None);
static ANY_DROPPED: AtomicBool = AtomicBool::new(false);

fn dropped(key: &Key) -> bool {
    ANY_DROPPED.load(Relaxed)
        && DROPPED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|s| s.contains(key))
}

fn used_now() -> HashSet<Key> {
    USED.lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

struct Stats {
    read_entries: AtomicU64,
    read_bytes: AtomicU64,
    read_us: AtomicU64,
    hits: AtomicU64,
    damaged: AtomicU64,
    refused: AtomicU64,
    from_loose_after_refusal: AtomicU64,
    appended: AtomicU64,
    appended_bytes: AtomicU64,
    not_appended: AtomicU64,
    write_failed: AtomicU64,
    rewrites: AtomicU64,
}

static STATS: Stats = Stats {
    read_entries: AtomicU64::new(0),
    read_bytes: AtomicU64::new(0),
    read_us: AtomicU64::new(0),
    hits: AtomicU64::new(0),
    damaged: AtomicU64::new(0),
    refused: AtomicU64::new(0),
    from_loose_after_refusal: AtomicU64::new(0),
    appended: AtomicU64::new(0),
    appended_bytes: AtomicU64::new(0),
    not_appended: AtomicU64::new(0),
    write_failed: AtomicU64::new(0),
    rewrites: AtomicU64::new(0),
};

/// Reads the pack in `dir` whole. A pack that is missing, unreadable, too
/// large or not of this version is taken as empty: every entry is then read
/// loose, as without it.
fn load(dir: &Path) -> Loaded {
    let path = dir.join(FILE_NAME);
    let began = Instant::now();
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .custom_flags(SEQUENTIAL_SCAN)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) => {
            if e.kind() == io::ErrorKind::NotFound {
                tracing::info!("pipeline blobs: no pack yet, it is filled as this start goes");
            } else {
                tracing::warn!(error = %e, "pipeline blobs: the pack could not be opened, the loose entries are read");
            }
            return Loaded::empty();
        }
    };
    let len = file.metadata().map_or(0, |m| m.len());
    if len > LOAD_MAX {
        tracing::warn!(
            mb = len >> 20,
            "pipeline blobs: the pack is too large to read whole, the loose entries are read (the next start rewrites it with what this run used)"
        );
        return Loaded::empty();
    }
    let mut bytes = Vec::new();
    if let Err(e) = bytes.try_reserve_exact(len as usize) {
        tracing::warn!(
            mb = len >> 20,
            error = %e,
            "pipeline blobs: no memory to read the pack whole, the loose entries are read"
        );
        return Loaded::empty();
    }
    if let Err(e) = (&file).take(len).read_to_end(&mut bytes) {
        tracing::warn!(error = %e, "pipeline blobs: the pack could not be read, the loose entries are read");
        return Loaded::empty();
    }
    drop(file);
    let Some(scanned) = scan(&bytes) else {
        tracing::warn!(
            "pipeline blobs: the pack is not one of this version, the loose entries are read and it is written again"
        );
        return Loaded::empty();
    };
    let cut = bytes.len() - scanned.end;
    bytes.truncate(scanned.end);
    let took = began.elapsed();
    STATS.read_entries.store(scanned.at.len() as u64, Relaxed);
    STATS.read_bytes.store(bytes.len() as u64, Relaxed);
    STATS.read_us.store(took.as_micros() as u64, Relaxed);
    tracing::info!(
        entries = scanned.at.len(),
        mb = format_args!("{:.1}", bytes.len() as f64 / 1e6),
        ms = format_args!("{:.1}", took.as_secs_f64() * 1e3),
        cut_bytes = cut,
        "pipeline blobs: the pack read whole (cut_bytes: the end of a record cut short, ignored)"
    );
    Loaded {
        bytes,
        at: scanned.at,
    }
}

/// The pack read whole, read now by the first caller (the others wait for
/// it, rather than read the loose entries meanwhile); `None` when off or let go.
fn current() -> Option<Arc<Loaded>> {
    {
        let state = STATE.read().unwrap_or_else(|e| e.into_inner());
        match &*state {
            State::Loaded(pack) => return Some(Arc::clone(pack)),
            State::Off | State::LetGo(_) => return None,
            State::Unread => {}
        }
    }
    let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
    if let State::Unread = *state {
        *state = match super::entries() {
            Some(dir) if enabled() => {
                let pack = load(dir);
                rewrite_from_last_run(dir);
                State::Loaded(Arc::new(pack))
            }
            _ => State::Off,
        };
    }
    match &*state {
        State::Loaded(pack) => Some(Arc::clone(pack)),
        _ => None,
    }
}

fn superseded(key: &Key) -> bool {
    ANY_SUPERSEDED.load(Relaxed)
        && SUPERSEDED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|s| s.contains(key))
}

/// The pack's record of `key` is not to be used again this run.
pub(super) fn supersede(key: Key) {
    SUPERSEDED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(key);
    ANY_SUPERSEDED.store(true, Relaxed);
}

fn mark_used(key: Key) {
    USED.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(key);
}

/// What the pack holds for a name.
pub(super) enum Lookup {
    Miss,
    Hit(Arc<[u8]>),
    /// A record whose hash does not match (counted; the loose entry is read).
    Damaged,
}

/// The pack's blob for `key`.
pub(super) fn get(key: &Key) -> Lookup {
    if !enabled() || superseded(key) {
        return Lookup::Miss;
    }
    let Some(pack) = current() else {
        return Lookup::Miss;
    };
    let Some(&pos) = pack.at.get(key) else {
        return Lookup::Miss;
    };
    match blob_at(&pack.bytes, pos) {
        Some(blob) => {
            STATS.hits.fetch_add(1, Relaxed);
            Lookup::Hit(Arc::from(blob))
        }
        None => {
            STATS.damaged.fetch_add(1, Relaxed);
            supersede(*key);
            Lookup::Damaged
        }
    }
}

/// Whether the pack, read and still held, has a record of `key` (for
/// `super::on_disk`; it never reads the pack).
pub(super) fn holds(key: &Key) -> bool {
    if !enabled() {
        return false;
    }
    let held = match &*STATE.read().unwrap_or_else(|e| e.into_inner()) {
        State::Loaded(pack) => pack.at.contains_key(key),
        _ => false,
    };
    held && !superseded(key)
}

/// The blob of `key` in the copy of the pack still held in memory.
fn held_blob(key: &Key) -> Option<Vec<u8>> {
    match &*STATE.read().unwrap_or_else(|e| e.into_inner()) {
        State::Loaded(pack) => blob_at(&pack.bytes, *pack.at.get(key)?).map(<[u8]>::to_vec),
        _ => None,
    }
}

fn in_pack(key: &Key) -> bool {
    let held = match &*STATE.read().unwrap_or_else(|e| e.into_inner()) {
        State::Loaded(pack) => pack.at.contains_key(key),
        State::LetGo(keys) => keys.contains(key),
        State::Unread | State::Off => false,
    };
    held && !dropped(key)
}

/// The host took the pack's blob of `key` (`blob`, from the copy in memory):
/// counted as used, and appended again if this start's rewrite dropped it.
pub(super) fn took(key: Key, blob: &Arc<[u8]>) {
    if !enabled() {
        return;
    }
    if dropped(&key) {
        append(key, Arc::clone(blob));
    } else {
        mark_used(key);
    }
}

/// The host refused the pack's blob of `key`; `from_loose`: the loose entry's
/// differed and was taken.
pub(super) fn refused(key: Key, from_loose: bool) {
    STATS.refused.fetch_add(1, Relaxed);
    if from_loose {
        STATS.from_loose_after_refusal.fetch_add(1, Relaxed);
    }
    supersede(key);
}

/// What the appender is given.
enum Job {
    Add(Key, Arc<[u8]>),
    /// At the start: rewrite the pack with the names the last run used (and
    /// this one so far), if they hold less than half of it.
    Rewrite,
    /// At the end of a run whose start drained: write the names it used.
    Record(Arc<HashSet<Key>>),
    /// Answers once everything given before it is written.
    Flush(SyncSender<()>),
}

/// The appender's queue, once started ([`sender`]).
static SENDER: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();

/// The appender's queue, starting it on first use.
fn sender() -> Option<&'static SyncSender<Job>> {
    SENDER
        .get_or_init(|| {
            let dir = super::entries()?.to_path_buf();
            let (sender, jobs) = sync_channel(QUEUE);
            match std::thread::Builder::new().name("bogdy-pipeline-pack".into()).spawn(move || run(dir, jobs)) {
                Ok(_) => Some(sender),
                Err(error) => {
                    tracing::warn!(%error, "pipeline blobs: the pack's appender did not start, nothing is appended");
                    None
                }
            }
        })
        .as_ref()
}

/// Appends `blob` as the entry of `key` (taken by the host, or compiled
/// now), unless the pack has it already. Never waits: with the appender's
/// queue full the blob is only on disk as a loose entry.
pub(super) fn append(key: Key, blob: Arc<[u8]>) {
    if !enabled() {
        return;
    }
    mark_used(key);
    if !superseded(&key) && in_pack(&key) {
        return;
    }
    let sent = sender().is_some_and(|sender| match sender.try_send(Job::Add(key, blob)) {
        Ok(()) => true,
        Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
    });
    if !sent {
        STATS.not_appended.fetch_add(1, Relaxed);
    }
}

/// At the start, once the pack was read: if the last run left the names it
/// used, the appender rewrites the pack with them (on its own thread, below
/// normal priority; nothing waits for it).
fn rewrite_from_last_run(dir: &Path) {
    if !dir.join(USED_NAME).is_file() {
        return;
    }
    if let Some(sender) = sender()
        && sender.try_send(Job::Rewrite).is_err()
    {
        tracing::debug!(
            "pipeline blobs: the pack's appender is busy, it is not rewritten this run"
        );
    }
}

/// The start's queue drained: the pack is let go from memory, and the names
/// this run uses are written at its end ([`ended`]).
pub(super) fn drained() {
    if !enabled() {
        return;
    }
    DRAINED.store(true, Relaxed);
    let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
    if let State::Loaded(pack) = &*state {
        let keys: HashSet<Key> = pack.at.keys().copied().collect();
        *state = State::LetGo(Arc::new(keys));
    }
}

/// The run ends: if its start drained, the names it used (to its end) are
/// given to the appender, for the next start's rewrite ([`flush`] waits).
pub(super) fn ended() {
    if !enabled() || !DRAINED.load(Relaxed) {
        return;
    }
    if let Some(sender) = sender()
        && sender.try_send(Job::Record(Arc::new(used_now()))).is_err()
    {
        tracing::debug!(
            "pipeline blobs: the pack's appender is busy, the names this run used are not written"
        );
    }
}

/// Waits up to `wait` for what was given to the appender to be written.
pub(super) fn flush(wait: Duration) {
    if !enabled() {
        return;
    }
    // Not started: nothing was given to it.
    let Some(Some(sender)) = SENDER.get() else {
        return;
    };
    let deadline = Instant::now() + wait;
    let (ack, done) = sync_channel(1);
    let mut job = Job::Flush(ack);
    loop {
        match sender.try_send(job) {
            Ok(()) => break,
            Err(TrySendError::Disconnected(_)) => return,
            Err(TrySendError::Full(back)) => {
                if Instant::now() >= deadline {
                    return;
                }
                job = back;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    let _ = done.recv_timeout(deadline.saturating_duration_since(Instant::now()));
}

/// The pack's line, beside the counts' line (`super::say`).
pub(super) fn say(at: &str) {
    if !enabled() {
        return;
    }
    let n = |a: &AtomicU64| a.load(Relaxed);
    tracing::info!(
        at,
        read_entries = n(&STATS.read_entries),
        read_mb = format_args!("{:.1}", n(&STATS.read_bytes) as f64 / 1e6),
        read_ms = format_args!("{:.1}", n(&STATS.read_us) as f64 / 1e3),
        hits = n(&STATS.hits),
        damaged = n(&STATS.damaged),
        refused = n(&STATS.refused),
        from_loose_after_refusal = n(&STATS.from_loose_after_refusal),
        appended = n(&STATS.appended),
        appended_mb = format_args!("{:.1}", n(&STATS.appended_bytes) as f64 / 1e6),
        not_appended = n(&STATS.not_appended),
        write_failed = n(&STATS.write_failed),
        rewrites = n(&STATS.rewrites),
        "pipeline blobs: the pack since the start: entries read with it and how long, blobs taken from it, records \
         damaged, blobs of it the host refused (and how many the loose entry gave instead), blobs appended, not \
         appended (queue full or another process writing), failed writes and rewrites"
    );
}

/// The appender's loop: each burst of jobs, then a commit.
fn run(dir: PathBuf, jobs: Receiver<Job>) {
    // SAFETY: lowers only this thread's priority: its appends and the start's
    // rewrite never take CPU time from the title's or the pipeline workers' threads.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let mut appender = Appender::new(dir);
    while let Ok(job) = jobs.recv() {
        appender.handle(job);
        while let Ok(job) = jobs.try_recv() {
            appender.handle(job);
        }
        appender.commit();
    }
    appender.commit();
}

/// Writes the pack of one folder, holding its lock.
struct Appender {
    dir: PathBuf,
    lock: Option<File>,
    out: Option<BufWriter<File>>,
    /// The pack's length as last flushed: what a failed write is cut back to.
    end: u64,
    /// Bytes given to `out` since.
    pending: u64,
    added: HashSet<Key>,
    /// No more writing this run (no lock, or a write failed).
    dead: bool,
}

impl Appender {
    fn new(dir: PathBuf) -> Self {
        Appender {
            dir,
            lock: None,
            out: None,
            end: 0,
            pending: 0,
            added: HashSet::new(),
            dead: false,
        }
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Add(key, blob) => self.add(key, &blob),
            Job::Rewrite => {
                self.commit();
                // What this run used so far: taken or appended before this
                // job, so kept as well.
                match self.rewrite_from_last_run(&used_now()) {
                    Ok(Some(dropped)) => {
                        STATS.rewrites.fetch_add(1, Relaxed);
                        if !dropped.is_empty() {
                            *DROPPED.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(dropped.clone());
                            ANY_DROPPED.store(true, Relaxed);
                            // Taken from memory while the rewrite ran: back in.
                            for key in used_now().intersection(&dropped) {
                                if let Some(blob) = held_blob(key) {
                                    self.add(*key, &blob);
                                }
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(error = %e, "pipeline blobs: the pack was not rewritten (it is kept as it was)")
                    }
                }
            }
            Job::Record(used) => {
                self.commit();
                if let Err(e) = self.record(&used) {
                    tracing::debug!(error = %e, "pipeline blobs: the names this run used were not written");
                }
            }
            Job::Flush(ack) => {
                self.commit();
                let _ = ack.send(());
            }
        }
    }

    /// Opens the pack for appending if it is not: whether it is.
    fn ready(&mut self) -> bool {
        if self.dead {
            return false;
        }
        if self.out.is_some() {
            return true;
        }
        match self.open() {
            Ok(()) => true,
            Err(e) => {
                self.dead = true;
                if self.lock.is_none() {
                    tracing::info!(
                        error = %e,
                        "pipeline blobs: another process writes the pack (PREPARE or a second game), this one appends nothing"
                    );
                } else {
                    STATS.write_failed.fetch_add(1, Relaxed);
                    tracing::warn!(error = %e, "pipeline blobs: the pack could not be opened for writing, nothing is appended");
                }
                false
            }
        }
    }

    /// Takes the writers' lock if this appender does not hold it.
    fn lock(&mut self) -> io::Result<()> {
        if self.lock.is_none() {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(self.dir.join(LOCK_NAME))?;
            self.lock = Some(lock);
            self.clear_temporaries();
        }
        Ok(())
    }

    fn open(&mut self) -> io::Result<()> {
        self.lock()?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(SHARE_ALL)
            .open(self.dir.join(FILE_NAME))?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(0))?;
        let end = match scan_stream(&mut file)? {
            Some((_, end)) => end,
            None => {
                file.set_len(0)?;
                file.seek(SeekFrom::Start(0))?;
                file.write_all(&file_header())?;
                FILE_HEADER as u64
            }
        };
        if end < len {
            // The end of a record cut short.
            file.set_len(end)?;
        }
        file.seek(SeekFrom::Start(end))?;
        self.end = end;
        self.pending = 0;
        self.out = Some(BufWriter::with_capacity(1 << 20, file));
        Ok(())
    }

    /// Temporary files a rewrite left (its process ended first).
    fn clear_temporaries(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if (name.starts_with(&format!("{FILE_NAME}."))
                || name.starts_with(&format!("{USED_NAME}.")))
                && name.ends_with(".tmp")
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn add(&mut self, key: Key, blob: &[u8]) {
        // A blob a reader would take as the end of the file (or an empty one)
        // stays a loose entry only.
        if blob.is_empty() || blob.len() > MAX_BLOB {
            STATS.not_appended.fetch_add(1, Relaxed);
            return;
        }
        if self.added.contains(&key) || !self.ready() {
            return;
        }
        let Some(out) = self.out.as_mut() else { return };
        let written = out
            .write_all(&record_header(&key, blob))
            .and_then(|()| out.write_all(blob));
        match written {
            Ok(()) => {
                self.added.insert(key);
                self.pending += (REC_HEADER + blob.len()) as u64;
                STATS.appended.fetch_add(1, Relaxed);
                STATS.appended_bytes.fetch_add(blob.len() as u64, Relaxed);
            }
            Err(e) => self.fail(&e),
        }
    }

    /// Hands what is buffered to the file.
    fn commit(&mut self) {
        let Some(out) = self.out.as_mut() else { return };
        match out.flush() {
            Ok(()) => {
                self.end += self.pending;
                self.pending = 0;
            }
            Err(e) => self.fail(&e),
        }
    }

    /// A write failed (a full disk, say): the pack is cut back to its last
    /// whole length and nothing more is appended this run.
    fn fail(&mut self, e: &io::Error) {
        if STATS.write_failed.fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %e,
                "pipeline blobs: the pack could not be written (a full disk?), this run appends no more; the loose \
                 entries are written as always"
            );
        }
        if let Some(out) = self.out.take() {
            let (file, _) = out.into_parts();
            let _ = file.set_len(self.end);
        }
        self.pending = 0;
        self.dead = true;
    }

    /// Rewrites the pack with the last record of each name in `keep`, if
    /// they hold less than half of a pack of [`COMPACT_MIN`] or more: if it
    /// was rewritten, the names left out. Into a temporary file, flushed to
    /// disk, renamed over the pack; on any failure the pack stays as it was.
    fn compact(&mut self, keep: &HashSet<Key>) -> io::Result<Option<HashSet<Key>>> {
        if !self.ready() {
            return Ok(None);
        }
        let path = self.dir.join(FILE_NAME);
        let open_read = || {
            OpenOptions::new()
                .read(true)
                .share_mode(SHARE_ALL)
                .open(&path)
        };
        let file = open_read()?;
        let len = file.metadata()?.len();
        if len < COMPACT_MIN {
            return Ok(None);
        }
        let Some((at, end)) = scan_stream(&file)? else {
            return Ok(None);
        };
        drop(file);
        let live: u64 = at
            .iter()
            .filter(|(key, _)| keep.contains(*key))
            .map(|(_, &(_, blob))| (REC_HEADER + blob) as u64)
            .sum();
        if live.saturating_mul(2) >= len {
            return Ok(None);
        }
        let tmp = self
            .dir
            .join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
        let mut dropped: HashSet<Key> = at.keys().copied().collect();
        let written = (|| -> io::Result<(u64, u64)> {
            let mut out = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
            out.write_all(&file_header())?;
            let mut r = BufReader::with_capacity(1 << 20, open_read()?);
            let mut head = [0u8; FILE_HEADER];
            r.read_exact(&mut head)?;
            let (mut pos, mut kept, mut bytes) = (FILE_HEADER as u64, 0u64, FILE_HEADER as u64);
            let (mut rec, mut blob) = ([0u8; REC_HEADER], Vec::new());
            while pos < end {
                r.read_exact(&mut rec)?;
                let Some((key, blob_len)) = parse_record(&rec) else {
                    break;
                };
                blob.resize(blob_len, 0);
                r.read_exact(&mut blob)?;
                let last = at.get(&key).is_some_and(|&(p, _)| p == pos);
                if last && keep.contains(&key) && rec[24..] == hash16(&blob) {
                    out.write_all(&rec)?;
                    out.write_all(&blob)?;
                    kept += 1;
                    dropped.remove(&key);
                    bytes += (REC_HEADER + blob_len) as u64;
                }
                pos += (REC_HEADER + blob_len) as u64;
            }
            let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
            file.sync_all()?;
            Ok((kept, bytes))
        })();
        let (kept, bytes) = match written {
            Ok(done) => done,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        // Our own handle is closed first; nothing is buffered (committed above).
        drop(self.out.take());
        let renamed = std::fs::rename(&tmp, &path);
        if renamed.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        let reopened = self.open();
        renamed?;
        if let Err(e) = reopened {
            self.dead = true;
            return Err(e);
        }
        tracing::info!(
            before_mb = format_args!("{:.1}", len as f64 / 1e6),
            after_mb = format_args!("{:.1}", bytes as f64 / 1e6),
            kept,
            dropped = dropped.len(),
            "pipeline blobs: the pack rewritten at the start with the entries the last run used (less than half of it)"
        );
        Ok(Some(dropped))
    }

    /// Writes `used`, the names this run used, for the next start's rewrite:
    /// into a temporary file renamed over the last one. Only by the writer
    /// (the lock's holder), and only beside a pack a rewrite could take on;
    /// a missing or damaged list only means no rewrite.
    fn record(&mut self, used: &HashSet<Key>) -> io::Result<()> {
        if self.dead {
            return Ok(());
        }
        self.lock()?;
        let path = self.dir.join(USED_NAME);
        let len = std::fs::metadata(self.dir.join(FILE_NAME)).map_or(0, |m| m.len());
        if len < COMPACT_MIN {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(16 + used.len() * 16);
        bytes.extend_from_slice(USED_MAGIC);
        bytes.extend_from_slice(&(used.len() as u64).to_le_bytes());
        for key in used {
            bytes.extend_from_slice(key);
        }
        let tmp = self
            .dir
            .join(format!("{USED_NAME}.{}.tmp", std::process::id()));
        let written = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    /// At the start: the names the last run wrote ([`Self::record`]), taken
    /// (the list is removed), with `now` (this run's so far), kept by a
    /// rewrite ([`Self::compact`]). `Ok(None)`: no list, or no rewrite.
    fn rewrite_from_last_run(&mut self, now: &HashSet<Key>) -> io::Result<Option<HashSet<Key>>> {
        let path = self.dir.join(USED_NAME);
        if !path.is_file() || !self.ready() {
            return Ok(None);
        }
        let bytes = std::fs::read(&path);
        let _ = std::fs::remove_file(&path);
        let Some(mut keep) = parse_used(&bytes?) else {
            tracing::debug!(
                "pipeline blobs: the names the last run used could not be read, the pack is kept"
            );
            return Ok(None);
        };
        keep.extend(now.iter().copied());
        self.compact(&keep)
    }
}

/// The names of a list [`Appender::record`] wrote; `None` if it is not one.
fn parse_used(bytes: &[u8]) -> Option<HashSet<Key>> {
    if bytes.len() < 16 || &bytes[..8] != USED_MAGIC {
        return None;
    }
    let count = usize::try_from(u64::from_le_bytes(bytes[8..16].try_into().ok()?)).ok()?;
    let keys = &bytes[16..];
    if keys.len() != count.checked_mul(16)? {
        return None;
    }
    Some(
        keys.chunks_exact(16)
            .filter_map(|k| Key::try_from(k).ok())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(label: &str) -> PathBuf {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir =
            std::env::temp_dir().join(format!("bogdy-pack-{label}-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn key(n: u8) -> Key {
        [n; 16]
    }

    fn blob(n: u8, len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(n))
            .collect()
    }

    fn pack_bytes(records: &[(Key, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = file_header().to_vec();
        for (key, blob) in records {
            bytes.extend_from_slice(&record_header(key, blob));
            bytes.extend_from_slice(blob);
        }
        bytes
    }

    fn read_back(dir: &Path) -> Scanned {
        scan(&std::fs::read(dir.join(FILE_NAME)).unwrap()).expect("a pack")
    }

    #[test]
    fn should_be_on_only_on_amd_unless_switched_off() {
        assert!(wanted(None, || true));
        assert!(wanted(Some("1"), || true));
        assert!(wanted(Some(" on "), || true));
        for off in ["0", "off", "FALSE", " no "] {
            assert!(
                !wanted(Some(off), || panic!(
                    "the card is not asked when switched off"
                )),
                "{off}"
            );
        }
        assert!(!wanted(None, || false));
        assert!(!wanted(Some("1"), || false));
    }

    #[test]
    fn should_find_each_name_and_take_the_last_record_of_a_name() {
        let bytes = pack_bytes(&[
            (key(1), blob(1, 900)),
            (key(2), blob(2, 1)),
            (key(1), blob(3, 700)),
        ]);
        let scanned = scan(&bytes).unwrap();
        assert_eq!(scanned.end, bytes.len());
        assert_eq!(scanned.at.len(), 2);
        assert_eq!(
            blob_at(&bytes, scanned.at[&key(1)]),
            Some(&blob(3, 700)[..])
        );
        assert_eq!(blob_at(&bytes, scanned.at[&key(2)]), Some(&blob(2, 1)[..]));
    }

    #[test]
    fn should_end_at_a_record_cut_short_or_a_tail_of_zeros() {
        let whole = pack_bytes(&[(key(1), blob(1, 500)), (key(2), blob(2, 600))]);
        let first_end = FILE_HEADER + REC_HEADER + 500;
        for cut in [first_end + 3, first_end + REC_HEADER, whole.len() - 1] {
            let scanned = scan(&whole[..cut]).unwrap();
            assert_eq!(scanned.end, first_end, "cut at {cut}");
            assert_eq!(scanned.at.len(), 1);
        }
        // A crash that left the file longer than its data reads zeros there.
        let mut zeros = whole.clone();
        zeros.extend_from_slice(&[0u8; 4096]);
        assert_eq!(scan(&zeros).unwrap().end, whole.len());
        // Not a pack, or another version.
        assert!(scan(b"VICPACK1").is_none());
        let mut other = whole;
        other[8] = 2;
        assert!(scan(&other).is_none());
    }

    #[test]
    fn should_refuse_a_record_whose_blob_does_not_match_its_hash() {
        let mut bytes = pack_bytes(&[(key(7), blob(7, 300))]);
        let pos = scan(&bytes).unwrap().at[&key(7)];
        assert!(blob_at(&bytes, pos).is_some());
        let last = bytes.len() - 1;
        bytes[last] ^= 0x40;
        assert!(blob_at(&bytes, pos).is_none());
    }

    #[test]
    fn should_append_after_cutting_a_torn_tail_and_keep_what_was_whole() {
        let dir = fixture("torn");
        let mut bytes = pack_bytes(&[(key(1), blob(1, 400))]);
        let whole = bytes.len();
        // A crash during the next record's write.
        bytes.extend_from_slice(&record_header(&key(2), &blob(2, 400))[..30]);
        std::fs::write(dir.join(FILE_NAME), &bytes).unwrap();

        let mut appender = Appender::new(dir.clone());
        appender.add(key(3), &blob(3, 250));
        appender.add(key(3), &blob(4, 250)); // a name is appended once a run
        appender.commit();
        assert_eq!(appender.end, (whole + REC_HEADER + 250) as u64);
        drop(appender);

        let scanned = read_back(&dir);
        let bytes = std::fs::read(dir.join(FILE_NAME)).unwrap();
        assert_eq!(scanned.end, bytes.len());
        assert_eq!(
            blob_at(&bytes, scanned.at[&key(1)]),
            Some(&blob(1, 400)[..])
        );
        assert_eq!(
            blob_at(&bytes, scanned.at[&key(3)]),
            Some(&blob(3, 250)[..])
        );
        assert!(!scanned.at.contains_key(&key(2)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_leave_a_blob_over_the_cap_or_empty_loose_and_keep_appending() {
        let dir = fixture("cap");
        let mut appender = Appender::new(dir.clone());
        appender.add(key(1), &vec![7u8; MAX_BLOB + 1]);
        appender.add(key(2), &[]);
        appender.add(key(3), &blob(3, 64));
        appender.commit();
        assert!(!appender.dead);
        drop(appender);
        let scanned = read_back(&dir);
        let names: Vec<_> = scanned.at.keys().map(|k| k[0]).collect();
        assert_eq!(
            names,
            [3],
            "only the blob within the cap is in the pack, and it is read"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_start_a_pack_over_a_file_that_is_not_one() {
        let dir = fixture("foreign");
        std::fs::write(dir.join(FILE_NAME), b"not a pack at all").unwrap();
        let mut appender = Appender::new(dir.clone());
        appender.add(key(5), &blob(5, 64));
        appender.commit();
        drop(appender);
        let scanned = read_back(&dir);
        assert_eq!(scanned.at.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_let_one_process_write_at_a_time() {
        let dir = fixture("lock");
        let mut first = Appender::new(dir.clone());
        first.add(key(1), &blob(1, 32));
        first.commit();
        let mut second = Appender::new(dir.clone());
        second.add(key(2), &blob(2, 32));
        second.commit();
        assert!(second.dead, "the second writer must not get the lock");
        // A reader still reads what the first wrote, while it holds the lock.
        let pack = load(&dir);
        assert_eq!(pack.at.len(), 1);
        assert!(blob_at(&pack.bytes, pack.at[&key(1)]).is_some());
        drop(first);
        let mut third = Appender::new(dir.clone());
        third.add(key(3), &blob(3, 32));
        third.commit();
        assert!(!third.dead, "the lock is free once its holder is gone");
        drop(third);
        assert_eq!(read_back(&dir).at.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_cut_back_a_failed_write_and_stop_appending() {
        let dir = fixture("fail");
        let mut appender = Appender::new(dir.clone());
        appender.add(key(1), &blob(1, 100));
        appender.commit();
        let whole = appender.end;
        // Something half written when the disk filled up.
        if let Some(out) = appender.out.as_mut() {
            out.write_all(&[0xAB; 77]).unwrap();
            out.flush().unwrap();
        }
        appender.fail(&io::Error::other("disk full"));
        assert!(appender.dead);
        appender.add(key(2), &blob(2, 100));
        assert_eq!(std::fs::metadata(dir.join(FILE_NAME)).unwrap().len(), whole);
        drop(appender);
        assert_eq!(read_back(&dir).at.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_rewrite_only_a_mostly_unused_pack_and_keep_the_used_entries() {
        let dir = fixture("compact");
        let big = 1 << 20;
        let mut appender = Appender::new(dir.clone());
        for n in 0..70u8 {
            appender.add(key(n), &blob(n, big));
        }
        appender.commit();
        // Most of it used: kept as it is.
        let most: HashSet<Key> = (0..60u8).map(key).collect();
        assert!(appender.compact(&most).unwrap().is_none());
        // A few used: rewritten with those only, and still appendable.
        let few: HashSet<Key> = [key(3), key(9), key(200)].into_iter().collect();
        let dropped = appender.compact(&few).unwrap().expect("rewritten");
        assert_eq!(dropped.len(), 68);
        assert!(!dropped.contains(&key(3)) && dropped.contains(&key(4)));
        appender.added.clear();
        appender.add(key(201), &blob(201, 10));
        appender.commit();
        drop(appender);
        let bytes = std::fs::read(dir.join(FILE_NAME)).unwrap();
        let scanned = scan(&bytes).unwrap();
        assert_eq!(scanned.end, bytes.len());
        let mut names: Vec<_> = scanned.at.keys().map(|k| k[0]).collect();
        names.sort_unstable();
        assert_eq!(names, [3, 9, 201]);
        assert_eq!(
            blob_at(&bytes, scanned.at[&key(9)]),
            Some(&blob(9, big)[..])
        );
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The rewrite no longer runs when the start drains: the names a run used
    /// to its end are written then, and the next start rewrites with them
    /// (and with what it used so far); the list is taken once.
    #[test]
    fn should_rewrite_at_the_next_start_with_the_names_the_last_run_used_to_its_end() {
        let dir = fixture("next-start");
        let big = 1 << 20;
        let mut run1 = Appender::new(dir.clone());
        for n in 0..70u8 {
            run1.add(key(n), &blob(n, big));
        }
        run1.commit();
        // Used at the start (3) and only later in the run (40): both recorded.
        let used: HashSet<Key> = [key(3), key(40)].into_iter().collect();
        run1.record(&used).unwrap();
        let before = std::fs::metadata(dir.join(FILE_NAME)).unwrap().len();
        drop(run1);
        assert_eq!(
            std::fs::metadata(dir.join(FILE_NAME)).unwrap().len(),
            before,
            "nothing is rewritten in the run that records"
        );
        assert!(dir.join(USED_NAME).is_file());

        let mut run2 = Appender::new(dir.clone());
        let now: HashSet<Key> = [key(7)].into_iter().collect();
        let dropped = run2
            .rewrite_from_last_run(&now)
            .unwrap()
            .expect("rewritten");
        assert_eq!(dropped.len(), 67);
        assert!(!dir.join(USED_NAME).exists(), "the list is taken once");
        assert!(run2.rewrite_from_last_run(&now).unwrap().is_none());
        drop(run2);
        let mut names: Vec<_> = read_back(&dir).at.keys().map(|k| k[0]).collect();
        names.sort_unstable();
        assert_eq!(names, [3, 7, 40]);
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_record_no_names_beside_a_small_pack_and_read_back_what_it_wrote() {
        let dir = fixture("record-small");
        let mut appender = Appender::new(dir.clone());
        appender.add(key(1), &blob(1, 100));
        appender.commit();
        std::fs::write(dir.join(USED_NAME), b"stale").unwrap();
        appender.record(&[key(1)].into_iter().collect()).unwrap();
        assert!(
            !dir.join(USED_NAME).exists(),
            "a pack under the rewrite size needs no list"
        );
        drop(appender);
        let _ = std::fs::remove_dir_all(dir);

        let mut bytes = USED_MAGIC.to_vec();
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&key(5));
        bytes.extend_from_slice(&key(6));
        let names = parse_used(&bytes).unwrap();
        assert!(names.contains(&key(5)) && names.contains(&key(6)) && names.len() == 2);
        assert!(parse_used(&bytes[..bytes.len() - 1]).is_none(), "cut short");
        assert!(parse_used(b"VICUSED2\0\0\0\0\0\0\0\0").is_none());
    }

    #[test]
    fn should_clear_a_rewrite_left_half_done_by_an_ended_process() {
        let dir = fixture("leftover");
        let stale = dir.join(format!("{FILE_NAME}.4242.tmp"));
        std::fs::write(&stale, b"half").unwrap();
        let mut appender = Appender::new(dir.clone());
        appender.add(key(1), &blob(1, 10));
        appender.commit();
        assert!(!stale.exists());
        drop(appender);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Offline, on a real cache (read only): `PACK_BENCH_LOOSE` = an
    /// entries folder (`...\pipelines\blobs`), `PACK_BENCH_OUT` = an
    /// empty folder for the pack, `PACK_BENCH_COUNT` = entries (default
    /// all). Packs them with [`Appender`], reads the pack back with [`load`]
    /// and checks every blob against its loose entry.
    #[test]
    #[ignore = "reads a real pipeline cache; set PACK_BENCH_LOOSE and PACK_BENCH_OUT"]
    fn bench_pack_of_a_real_cache() {
        let loose = PathBuf::from(std::env::var("PACK_BENCH_LOOSE").expect("PACK_BENCH_LOOSE"));
        let out = PathBuf::from(std::env::var("PACK_BENCH_OUT").expect("PACK_BENCH_OUT"));
        let count: usize = std::env::var("PACK_BENCH_COUNT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(usize::MAX);
        assert!(
            !out.join(FILE_NAME).exists(),
            "the output folder must hold no pack"
        );
        let mut files = Vec::new();
        for bucket in std::fs::read_dir(&loose).unwrap().flatten() {
            let Some(prefix) = bucket
                .file_name()
                .to_str()
                .and_then(super::super::parse_hex::<1>)
            else {
                continue;
            };
            for entry in std::fs::read_dir(bucket.path()).unwrap().flatten() {
                let Some(rest) = entry
                    .file_name()
                    .to_str()
                    .and_then(super::super::parse_hex::<15>)
                else {
                    continue;
                };
                let mut key = [0u8; 16];
                key[0] = prefix[0];
                key[1..].copy_from_slice(&rest);
                files.push((key, entry.path()));
            }
        }
        files.truncate(count);
        let began = Instant::now();
        // Read as the pipeline workers do: 12 threads.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let read: Vec<Mutex<Option<Vec<u8>>>> = files.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Relaxed);
                        let Some((_, path)) = files.get(i) else { break };
                        let blob = std::fs::read(path)
                            .ok()
                            .and_then(|b| super::super::validated_payload(&b).map(<[u8]>::to_vec));
                        *read[i].lock().unwrap() = blob;
                    }
                });
            }
        });
        let loose_s = began.elapsed().as_secs_f64();
        let mut appender = Appender::new(out.clone());
        let mut expected = HashMap::new();
        for ((key, _), blob) in files.iter().zip(read) {
            let Some(blob) = blob.into_inner().unwrap() else {
                continue;
            };
            appender.add(*key, &blob);
            expected.insert(*key, blob);
        }
        println!("loose_read_s={loose_s:.2}");
        appender.commit();
        assert!(!appender.dead);
        drop(appender);
        let packed = began.elapsed();
        let began = Instant::now();
        let pack = load(&out);
        let loaded = began.elapsed();
        let began = Instant::now();
        for (key, blob) in &expected {
            assert_eq!(blob_at(&pack.bytes, pack.at[key]), Some(&blob[..]));
        }
        println!(
            "entries={} pack_mb={:.1} pack_s={:.2} load_s={:.3} check_all_s={:.3}",
            expected.len(),
            pack.bytes.len() as f64 / 1e6,
            packed.as_secs_f64(),
            loaded.as_secs_f64(),
            began.elapsed().as_secs_f64()
        );
        let _ = std::fs::remove_file(out.join(FILE_NAME));
        let _ = std::fs::remove_file(out.join(LOCK_NAME));
    }

    #[test]
    fn should_read_a_missing_or_foreign_pack_as_empty() {
        let dir = fixture("load");
        assert!(load(&dir).at.is_empty());
        std::fs::write(dir.join(FILE_NAME), b"garbage").unwrap();
        assert!(load(&dir).at.is_empty());
        let records = [(key(1), blob(1, 10)), (key(2), blob(2, 20))];
        let mut bytes = pack_bytes(&records);
        bytes.extend_from_slice(&[1, 2, 3]);
        std::fs::write(dir.join(FILE_NAME), &bytes).unwrap();
        let pack = load(&dir);
        assert_eq!(pack.at.len(), 2);
        assert_eq!(pack.bytes.len(), bytes.len() - 3);
        let _ = std::fs::remove_dir_all(dir);
    }
}
