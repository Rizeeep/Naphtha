//! The decoded-result store: the bytes a BCPack or zlib request with a file
//! source decoded to (zlib alone: `SUSPECT_DSTORAGE_STORE_ZLIB`), kept across
//! runs so that the same request again is a read of the store and a copy,
//! with no inflate and no BCPack decode.
//!
//! An entry is keyed by what decides its bytes: the file as the title
//! opened it (its path, size and modification time), the source offset and
//! size, the size between the zlib and BCPack stages (with zlib), the
//! options' decoding bits and the destination size. A request from a
//! memory source is never served, and a decode that failed is never
//! stored.
//!
//! Two files in `dstorage` of the cache: `data.bin`, records appended one
//! after another (magic, path length, key, path, decoded bytes), and
//! `index.bin`, one fixed record per entry (key, where its data record
//! starts, its lengths, the decoded bytes' CRC-32, the record's own CRC-32),
//! written after the data record. Both start with the store's identity: a
//! magic and the BLAKE3 of the store's format, the BCPack decoder's source
//! and tables, and its BC7 reading mode. Another identity empties both.
//! At the start the index is read whole: a record whose CRC fails or that
//! points past the data is ignored, a torn record at the end and data no
//! record names (a run killed while writing) are cut off. A hit reads the
//! record and checks its magic, key, path and CRC before it is served; one
//! that fails is dropped from the index and decoded again.
//!
//! Entries are written by one thread from a queue of at most 256 MiB of
//! decoded bytes; a result that does not fit is not stored (counted). The
//! store stops taking entries at `SUSPECT_DSTORAGE_CACHE_GB` of data
//! (256 by default), or sooner when storing more would leave its drive with
//! less than `SUSPECT_DSTORAGE_KEEP_FREE_GB` free (10 by default, 0: no
//! reserve; [`Room`]). Neither deletes anything: the store only stops
//! growing for the rest of the run, and says so once.
//!
//! With `SUSPECT_DSTORAGE_STORE_ZLIB` (on by default as VODKA 0.7.7; `0` turns it off) plain
//! zlib requests whose destination is [`ZLIB_STORE_MIN_BYTES`] or more are
//! kept too, in the same two files. They have a budget of their own,
//! `SUSPECT_DSTORAGE_ZLIB_CAP_MB` (8192 by default), which takes nothing from
//! BCPack's; the drive's reserve holds for both. An INFO line counts their
//! lookups, hits, bytes and entries ([`Store::count_zlib_lookup`]). Adapted
//! from Mandy 2.1.0 (GPL-3.0, d1b0c8bc).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

use super::scratch::{RETAIN_CAP, Scratch};
use super::{BCPACK, MEMORY_SOURCE, Request, ZLIB};

/// `SUSPECT_DSTORAGE_CACHE_CHECK=1`, diagnostics builds: a hit is decoded
/// as well and the two compared.
pub(crate) fn check() -> bool {
    static CHECK: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "diagnostics")
        && *CHECK.get_or_init(|| std::env::var_os("SUSPECT_DSTORAGE_CACHE_CHECK").is_some_and(|v| v == "1"))
}

const MAGIC: &[u8; 16] = b"bogdy dstorage\0\0";
/// The layout of the two files.
const FORMAT: u32 = 1;
/// Magic and identity.
const HEADER: u64 = 48;
const KEY: usize = 48;
/// Key, data offset, path length, decoded length, decoded CRC, own CRC.
const INDEX_RECORD: usize = KEY + 8 + 4 + 4 + 4 + 4;
const RECORD_MAGIC: u32 = u32::from_le_bytes(*b"LDSR");
/// Magic, path length, key.
const RECORD_HEAD: usize = 4 + 4 + KEY;
/// Decoded bytes waiting for the writer.
const QUEUE_BYTES: u64 = 256 << 20;
const DEFAULT_CAP_GB: u64 = 256;
/// Plain zlib requests below this destination size are not kept: a lookup
/// and a larger read can cost more than inflating the source.
const ZLIB_STORE_MIN_BYTES: u32 = 16 << 10;
/// `SUSPECT_DSTORAGE_ZLIB_CAP_MB`: most bytes of plain zlib records.
const DEFAULT_ZLIB_CAP_MB: u64 = 8192;
/// `SUSPECT_DSTORAGE_KEEP_FREE_GB`: what the store leaves free on its drive.
/// The rest of the cache, the logs and a page file on the same drive need
/// room too, and a full drive fails far from the store (Mandy 2.1.0's
/// `KEEP_FREE`).
const DEFAULT_KEEP_FREE_GB: u64 = 10;
/// Bytes stored between two looks at the drive's free space.
const LOOK_EVERY: u64 = 256 << 20;
/// Payloads up to this size are merged with their record header into one write.
const WRITE_MERGE_MAX: usize = 64 << 10;
/// Group adjacent records in writer scratch (@fantastic-candy, #2826).
/// A single record header and its merged payload can exceed this.
const WRITE_GROUP_BYTES: usize = 256 << 10;
/// Maximum entries and payload bytes coalesced into one index write.
const WRITE_BATCH_MAX: usize = 32;
const WRITE_BATCH_BYTES: usize = 16 << 20;
/// Records read per chunk when loading `index.bin` at startup (~64 KiB).
const INDEX_CHUNK_RECORDS: usize = (64 << 10) / INDEX_RECORD;

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;

/// Once installed in STORE, the store is being read, serving, or failed
/// to open (nothing served or stored).
const LOADING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

// Counts since the last report and the current end of the data file.
static HITS: AtomicU64 = AtomicU64::new(0);
static HIT_BYTES: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static BAD: AtomicU64 = AtomicU64::new(0);
// Otherwise eligible BCPack and large plain zlib requests from memory.
static MEMORY: AtomicU64 = AtomicU64::new(0);
static UNREADY: AtomicU64 = AtomicU64::new(0);
static UNKNOWN_FILE: AtomicU64 = AtomicU64::new(0);
static STORED: AtomicU64 = AtomicU64::new(0);
static STORED_BYTES: AtomicU64 = AtomicU64::new(0);
static DUPLICATES: AtomicU64 = AtomicU64::new(0);
static CHECKED: AtomicU64 = AtomicU64::new(0);
static DIFFERENT: AtomicU64 = AtomicU64::new(0);
static DATA_END: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

// A growing map only stalls readers of the same shard. Adapted from
// @fantastic-candy (skuza-oss/vodka#2181) for the batched writer.
const SHARD_BITS: u32 = 4;
const INDEX_SHARDS: usize = 1 << SHARD_BITS;
type IndexMap = HashMap<Key, Loc, BuildHasherDefault<KeyHasher>>;

/// Plain zlib requests (`SUSPECT_DSTORAGE_STORE_ZLIB`) since the start, never
/// reset: looked up, served from the store and their bytes, stored and their
/// bytes, and not stored for room (a cap or the drive's reserve) or because
/// the writer's queue was full.
#[derive(Default)]
struct ZlibCounts {
    lookups: AtomicU64,
    served: AtomicU64,
    served_bytes: AtomicU64,
    stored: AtomicU64,
    stored_bytes: AtomicU64,
    over_cap: AtomicU64,
    queue_full: AtomicU64,
}

/// Whether the plain zlib line is due at the `n`th lookup: the first, then
/// each power of two from 1024 (Mandy 2.1.0's `count_zlib_lookup`).
fn zlib_line_due(n: u64) -> bool {
    n == 1 || n >= 1024 && n.is_power_of_two()
}

struct Store {
    data: PathBuf,
    /// Most bytes of BCPack records, the files' header included.
    cap: u64,
    /// Most bytes of plain zlib records.
    zlib_cap: u64,
    /// Bytes of plain zlib records in the data file, superseded ones
    /// included (their bytes stay in the file). Only the writer adds to it;
    /// a producer reads it to skip the copy of a record that cannot fit, and
    /// the writer checks again.
    zlib_bytes: AtomicU64,
    /// The zlib cap was reached (said once).
    zlib_full: AtomicBool,
    zlib: ZlibCounts,
    /// What the store leaves free on its drive (0: no reserve).
    keep_free: u64,
    state: AtomicU8,
    /// By the exact 48-byte request key: where the entry's data record is.
    index: [RwLock<IndexMap>; INDEX_SHARDS],
    entries: AtomicU64,
    #[cfg(test)]
    checksummed_bytes: AtomicU64,
    queue: Mutex<VecDeque<Entry>>,
    wake: Condvar,
    writing: AtomicBool,
    /// Nothing more is taken: the cap or the drive's reserve was reached.
    full: AtomicBool,
    /// The drive's reserve was reached (said once).
    reserve_reached: AtomicBool,
    pending: AtomicU64,
    dropped: AtomicU64,
    over_cap: AtomicU64,
}

impl Store {
    fn new(dir: &Path, cap: u64) -> Self {
        Self {
            data: dir.join("data.bin"),
            cap,
            zlib_cap: DEFAULT_ZLIB_CAP_MB << 20,
            zlib_bytes: AtomicU64::new(0),
            zlib_full: AtomicBool::new(false),
            zlib: ZlibCounts::default(),
            keep_free: DEFAULT_KEEP_FREE_GB << 30,
            state: AtomicU8::new(LOADING),
            index: std::array::from_fn(|_| RwLock::new(IndexMap::default())),
            entries: AtomicU64::new(0),
            #[cfg(test)]
            checksummed_bytes: AtomicU64::new(0),
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            writing: AtomicBool::new(true),
            full: AtomicBool::new(false),
            reserve_reached: AtomicBool::new(false),
            pending: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            over_cap: AtomicU64::new(0),
        }
    }

    /// The folder the store's files are in.
    fn dir(&self) -> &Path {
        self.data.parent().unwrap_or(Path::new(""))
    }

    /// Publishes where the data ends and how much of it is plain zlib.
    fn publish_usage(&self, data_end: u64, zlib_bytes: u64) {
        self.zlib_bytes.store(zlib_bytes, Relaxed);
        DATA_END.store(data_end, Relaxed);
    }

    /// Whether a record of `len` bytes under `key` fits its kind's budget,
    /// with the data ending at `end` and `zlib_bytes` of it plain zlib:
    /// plain zlib within `zlib_cap`, the rest within `cap` without them.
    fn fits(&self, key: &Key, len: u64, end: u64, zlib_bytes: u64) -> bool {
        if key.plain_zlib() {
            zlib_bytes.saturating_add(len) <= self.zlib_cap
        } else {
            end.saturating_sub(zlib_bytes).saturating_add(len) <= self.cap
        }
    }

    /// Says once that plain zlib entries reached their cap.
    fn zlib_cap_reached(&self, zlib_bytes: u64) {
        if !self.zlib_full.swap(true, Relaxed) {
            tracing::info!(
                zlib_mb = zlib_bytes >> 20,
                zlib_cap_mb = self.zlib_cap >> 20,
                "dstorage store: plain zlib entries reached SUSPECT_DSTORAGE_ZLIB_CAP_MB; no more are stored \
                 (BCPack ones still are)"
            );
        }
    }

    /// Counts a plain zlib lookup, with an INFO line at the first and then
    /// at each power of two from 1024.
    fn count_zlib_lookup(&self) {
        let z = &self.zlib;
        let n = z.lookups.fetch_add(1, Relaxed) + 1;
        if zlib_line_due(n) {
            tracing::info!(
                lookups = n,
                served = z.served.load(Relaxed),
                served_mb = z.served_bytes.load(Relaxed) >> 20,
                stored = z.stored.load(Relaxed),
                stored_mb = z.stored_bytes.load(Relaxed) >> 20,
                over_cap = z.over_cap.load(Relaxed),
                writer_queue_full = z.queue_full.load(Relaxed),
                in_store_mb = self.zlib_bytes.load(Relaxed) >> 20,
                "dstorage store: plain zlib requests so far (SUSPECT_DSTORAGE_STORE_ZLIB)"
            );
        }
    }

    fn shard(&self, key: &Key) -> &RwLock<IndexMap> {
        &self.index[key.shard()]
    }

    fn lookup(&self, key: &Key) -> Option<Loc> {
        self.shard(key)
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .copied()
    }

    fn evict(&self, key: &Key, bad: Loc) {
        let mut index = self.shard(key).write().unwrap_or_else(|e| e.into_inner());
        // A delayed failure must not remove a newer replacement.
        if index.get(key) == Some(&bad) {
            index.remove(key);
            self.entries.fetch_sub(1, Relaxed);
        }
    }

    fn payload_crc(&self, bytes: &[u8]) -> u32 {
        #[cfg(test)]
        self.checksummed_bytes
            .fetch_add(bytes.len() as u64, Relaxed);
        zlib_rs::crc32::crc32(0, bytes)
    }

    fn stop_writing(&self) {
        // Serialize closure with put's last admission check. Free potentially
        // large payloads only after releasing the queue lock.
        let discarded = {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            self.writing.store(false, Release);
            std::mem::take(&mut *queue)
        };
        drop(discarded);
    }

    fn fail_startup(&self) {
        self.stop_writing();
        self.state.store(FAILED, Release);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Loc {
    offset: u64,
    path_len: u32,
    len: u32,
    crc: u32,
}

impl Loc {
    fn record_len(&self) -> u64 {
        (RECORD_HEAD + self.path_len as usize + self.len as usize) as u64
    }
}

struct Entry {
    key: Key,
    path: Box<str>,
    bytes: Kept,
}

static STORE: OnceLock<Store> = OnceLock::new();

fn parse_cap_bytes(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_CAP_GB)
        .saturating_mul(1 << 30)
}

/// `SUSPECT_DSTORAGE_KEEP_FREE_GB` in bytes: 10 GiB when unset or not a
/// number, 0 for no reserve.
fn parse_keep_free_bytes(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_KEEP_FREE_GB)
        .saturating_mul(1 << 30)
}

/// `SUSPECT_DSTORAGE_ZLIB_CAP_MB` in bytes: 8192 MiB when unset or not a number.
fn parse_zlib_cap_bytes(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_ZLIB_CAP_MB)
        .saturating_mul(1 << 20)
}

static STORE_ZLIB: AtomicBool = AtomicBool::new(false);

/// Keeps decoded results in `dir` (a folder of the cache) across runs. The
/// store is read on a thread of its own; until it is, nothing is served.
pub(crate) fn open(dir: PathBuf) {
    // On unless turned off, as VODKA 0.7.7 (2475487); the drive's reserve still holds.
    let zlib = std::env::var("SUSPECT_DSTORAGE_STORE_ZLIB")
        .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
    let cap = parse_cap_bytes(std::env::var("SUSPECT_DSTORAGE_CACHE_GB").ok().as_deref());
    let mut store = Store::new(&dir, cap);
    store.keep_free = parse_keep_free_bytes(std::env::var("SUSPECT_DSTORAGE_KEEP_FREE_GB").ok().as_deref());
    store.zlib_cap = parse_zlib_cap_bytes(std::env::var("SUSPECT_DSTORAGE_ZLIB_CAP_MB").ok().as_deref());
    if STORE.set(store).is_err() {
        return;
    }
    STORE_ZLIB.store(zlib, Relaxed);
    let Some(store) = STORE.get() else { return };
    let started = std::thread::Builder::new()
        .name("dstorage store".into())
        .spawn(move || match load(store, &dir) {
            Ok(files) => {
                store.state.store(READY, Release);
                write(store, files);
            }
            Err(error) => {
                store.fail_startup();
                tracing::warn!(dir = %dir.display(), %error, "dstorage store: cannot be opened; nothing is stored or served");
            }
        });
    if started.is_err() {
        store.fail_startup();
    }
}

/// The store's identity: its format and the decoder (its source and
/// tables), which fix an entry's bytes. A change to what a key means or
/// to the stages before the decoder (`super::unpacked_source`) raises
/// [`FORMAT`].
fn identity() -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(&FORMAT.to_le_bytes());
    for part in bogdy_formats::bcpack::IDENTITY {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    // the A/B switch changes what the decoder writes for BC7
    hash.update(&[u8::from(bogdy_formats::bcpack::old_bc7_reading())]);
    *hash.finalize().as_bytes()
}

/// The open data and index files and where each ends.
struct Files {
    data: std::fs::File,
    index: std::fs::File,
    data_end: u64,
    index_end: u64,
}

/// How far the data may grow and still leave the drive its reserve
/// (`SUSPECT_DSTORAGE_KEEP_FREE_GB`), as of the last look at its free space;
/// looked at again once [`LOOK_EVERY`] more is stored. A drive whose free
/// space cannot be asked takes nothing more. With no reserve it never looks.
/// Adapted from Mandy 2.1.0's `Room` (GPL-3.0): the free space is asked
/// through `free`, which the tests fake.
struct Room<F> {
    keep_free: u64,
    /// Where the data may end.
    limit: u64,
    /// Where the data ends when the free space is looked at again.
    look_at: u64,
    /// The drive's free bytes, `None` when they cannot be asked.
    free: F,
    /// What the last look found.
    last_free: Option<u64>,
}

impl<F: FnMut() -> Option<u64>> Room<F> {
    /// Nothing looked at yet: the first entry looks.
    fn new(keep_free: u64, free: F) -> Self {
        Self {
            keep_free,
            limit: 0,
            look_at: 0,
            free,
            last_free: None,
        }
    }

    /// Whether `len` more bytes after `end` leave the drive its reserve.
    fn allows(&mut self, end: u64, len: u64) -> bool {
        if self.keep_free == 0 {
            return true;
        }
        let after = end.saturating_add(len);
        if after > self.look_at {
            self.last_free = (self.free)();
            self.limit = self
                .last_free
                .map_or(end, |free| end.saturating_add(free.saturating_sub(self.keep_free)));
            self.look_at = end.saturating_add(LOOK_EVERY);
        }
        after <= self.limit
    }
}

#[cfg(test)]
impl Room<fn() -> Option<u64>> {
    /// No reserve: never looks.
    fn off() -> Self {
        Room::new(0, || None)
    }
}

pub(super) fn read_all_at(file: &std::fs::File, mut out: &mut [u8], mut at: u64) -> std::io::Result<()> {
    while !out.is_empty() {
        match file.seek_read(out, at)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => {
                out = &mut out[n..];
                at += n as u64;
            }
        }
    }
    Ok(())
}

fn write_all_at(file: &std::fs::File, mut bytes: &[u8], mut at: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        match file.seek_write(bytes, at)? {
            0 => return Err(std::io::ErrorKind::WriteZero.into()),
            n => {
                bytes = &bytes[n..];
                at += n as u64;
            }
        }
    }
    Ok(())
}

/// Opens the two files (emptied if another identity made them) and reads
/// the index.
fn load(store: &Store, dir: &Path) -> std::io::Result<Files> {
    std::fs::create_dir_all(dir)?;
    let open = |name: &str| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            // A second process does not write the same store.
            .share_mode(FILE_SHARE_READ)
            .open(dir.join(name))
    };
    let (data, index) = (open("data.bin")?, open("index.bin")?);
    let mut header = [0u8; HEADER as usize];
    header[..16].copy_from_slice(MAGIC);
    header[16..].copy_from_slice(&identity());
    let ours = |file: &std::fs::File| {
        let mut found = [0u8; HEADER as usize];
        read_all_at(file, &mut found, 0).is_ok() && found == header
    };
    if !(ours(&data) && ours(&index)) {
        let had = data.metadata()?.len();
        data.set_len(0)?;
        index.set_len(0)?;
        write_all_at(&data, &header, 0)?;
        write_all_at(&index, &header, 0)?;
        tracing::info!(
            dir = %dir.display(),
            emptied_mb = had >> 20,
            cap_gb = store.cap >> 30,
            zlib = STORE_ZLIB.load(Relaxed),
            zlib_cap_mb = store.zlib_cap >> 20,
            keep_free_gb = store.keep_free >> 30,
            drive_free_gb = crate::modules::storage::disk_free_known(dir).map(|b| b >> 30),
            "dstorage store: new (another decoder, format or none before)"
        );
        store.publish_usage(HEADER, 0);
        return Ok(Files {
            data,
            index,
            data_end: HEADER,
            index_end: HEADER,
        });
    }
    let data_len = data.metadata()?.len();
    let index_len = index.metadata()?.len();
    let whole = (index_len - HEADER) as usize / INDEX_RECORD;
    let mut maps: [IndexMap; INDEX_SHARDS] = std::array::from_fn(|_| {
        IndexMap::with_capacity_and_hasher(whole / INDEX_SHARDS, Default::default())
    });
    let (mut data_end, mut bad, mut zlib_bytes) = (HEADER, 0u64, 0u64);
    let mut chunk = vec![0u8; INDEX_CHUNK_RECORDS.min(whole.max(1)) * INDEX_RECORD];
    let mut remaining = whole;
    let mut at = HEADER;
    while remaining > 0 {
        let take = remaining.min(INDEX_CHUNK_RECORDS);
        let bytes = take * INDEX_RECORD;
        read_all_at(&index, &mut chunk[..bytes], at)?;
        for record in chunk[..bytes].chunks_exact(INDEX_RECORD) {
            let word = |off: usize| u32::from_le_bytes(record[off..off + 4].try_into().unwrap_or_default());
            let own = word(INDEX_RECORD - 4);
            let loc = Loc {
                offset: u64::from_le_bytes(record[KEY..KEY + 8].try_into().unwrap_or_default()),
                path_len: word(KEY + 8),
                len: word(KEY + 12),
                crc: word(KEY + 16),
            };
            if zlib_rs::crc32::crc32(0, &record[..INDEX_RECORD - 4]) != own
                || loc.offset < HEADER
                || loc.offset.saturating_add(loc.record_len()) > data_len
            {
                bad += 1;
                continue;
            }
            let key = Key(record[..KEY].try_into().unwrap_or([0; KEY]));
            // Count even superseded records: their bytes remain on disk.
            if key.plain_zlib() {
                zlib_bytes = zlib_bytes.saturating_add(loc.record_len());
            }
            // A later record of a key (one stored again after a bad read) wins.
            maps[key.shard()].insert(key, loc);
            data_end = data_end.max(loc.offset + loc.record_len());
        }
        remaining -= take;
        at += bytes as u64;
    }
    let index_end = HEADER + (whole * INDEX_RECORD) as u64;
    if index_len > index_end {
        index.set_len(index_end)?;
    }
    if data_len > data_end {
        data.set_len(data_end)?;
    }
    let entries: usize = maps.iter().map(IndexMap::len).sum();
    store.entries.store(entries as u64, Relaxed);
    DATA_END.store(data_end, Relaxed);
    store.zlib_bytes.store(zlib_bytes, Relaxed);
    tracing::info!(
        dir = %dir.display(),
        entries,
        mb = data_end >> 20,
        cap_gb = store.cap >> 30,
        zlib = STORE_ZLIB.load(Relaxed),
        zlib_mb = zlib_bytes >> 20,
        zlib_cap_mb = store.zlib_cap >> 20,
        keep_free_gb = store.keep_free >> 30,
        drive_free_gb = crate::modules::storage::disk_free_known(dir).map(|b| b >> 30),
        bad_records = bad,
        torn_index_bytes = index_len - index_end,
        unindexed_data_bytes = data_len - data_end,
        "dstorage store: read"
    );
    // open() publishes READY only after all shards are populated.
    for (shard, map) in store.index.iter().zip(maps) {
        *shard.write().unwrap_or_else(|e| e.into_inner()) = map;
    }
    Ok(Files {
        data,
        index,
        data_end,
        index_end,
    })
}

#[cfg(test)]
enum WriteOutcome {
    Stored,
    Duplicate,
}

/// Use the production writer for single-record round-trip fixtures too.
#[cfg(test)]
fn append_entry(
    store: &Store,
    files: &mut Files,
    entry: &Entry,
    write_buf: &mut Vec<u8>,
) -> std::io::Result<WriteOutcome> {
    let before = files.index_end;
    append_batch(
        store,
        files,
        std::slice::from_ref(entry),
        write_buf,
        &mut Vec::new(),
        &mut Room::off(),
    )?;
    assert!(store.lookup(&entry.key).is_some());
    Ok(if files.index_end == before {
        WriteOutcome::Duplicate
    } else {
        WriteOutcome::Stored
    })
}

/// Appends a batch of entries to `files` and publishes them into `store.index`
/// with one `index.bin` write and one write lock per affected shard.
/// Data records always land before their index records for crash recovery.
/// An entry over the cap or the drive's reserve (`room`) is left out.
fn append_batch(
    store: &Store,
    files: &mut Files,
    batch: &[Entry],
    write_buf: &mut Vec<u8>,
    index_buf: &mut Vec<u8>,
    room: &mut Room<impl FnMut() -> Option<u64>>,
) -> std::io::Result<()> {
    append_batch_with(store, files, batch, write_buf, index_buf, room, write_all_at)
}

fn append_batch_with(
    store: &Store,
    files: &mut Files,
    batch: &[Entry],
    write_buf: &mut Vec<u8>,
    index_buf: &mut Vec<u8>,
    room: &mut Room<impl FnMut() -> Option<u64>>,
    write_at: impl Fn(&std::fs::File, &[u8], u64) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // The buffered bytes are the contiguous suffix ending at end.
    let flush_data = |buf: &mut Vec<u8>, end: u64| -> std::io::Result<()> {
        if !buf.is_empty() {
            write_at(&files.data, buf, end - buf.len() as u64)?;
            buf.clear();
        }
        Ok(())
    };
    let mut duplicates = 0u64;
    let mut over_cap = 0u64;
    let mut over_reserve = 0u64;
    let mut oversized = 0u64;
    let mut pending: Vec<&Entry> = Vec::with_capacity(batch.len());
    for entry in batch {
        if store.lookup(&entry.key).is_some()
            || pending.iter().any(|earlier| earlier.key == entry.key)
        {
            duplicates += 1;
        } else {
            pending.push(entry);
        }
    }
    if duplicates > 0 {
        DUPLICATES.fetch_add(duplicates, Relaxed);
    }
    if pending.is_empty() {
        return Ok(());
    }

    write_buf.clear();
    index_buf.clear();
    index_buf.reserve(pending.len() * INDEX_RECORD);
    let mut committed: Vec<(Key, Loc)> = Vec::with_capacity(pending.len());
    let mut next_data_end = files.data_end;
    let mut stored_bytes = 0u64;
    // Plain zlib entries: their bytes in the file, and this batch's counts.
    let mut zlib_bytes = store.zlib_bytes.load(Relaxed);
    let (mut zlib_stored, mut zlib_stored_bytes) = (0u64, 0u64);
    let (mut zlib_over_cap, mut zlib_over_reserve, mut zlib_oversized) = (0u64, 0u64, 0u64);

    for entry in pending {
        let zlib = entry.key.plain_zlib();
        let bytes = &entry.bytes.data;
        let (Ok(path_len), Ok(len)) = (u32::try_from(entry.path.len()), u32::try_from(bytes.len())) else {
            oversized += 1;
            zlib_oversized += u64::from(zlib);
            continue;
        };
        let head_len = RECORD_HEAD + entry.path.len();
        let record_len = head_len as u64 + u64::from(len);
        // @hodenbaer (skuza-oss/vodka#2260): reject before scanning the
        // payload, but keep trying smaller records in this batch.
        if !store.fits(&entry.key, record_len, next_data_end, zlib_bytes) {
            if zlib {
                zlib_over_cap += 1;
            } else {
                over_cap += 1;
            }
            continue;
        }
        if !room.allows(next_data_end, record_len) {
            over_reserve += 1;
            zlib_over_reserve += u64::from(zlib);
            continue;
        }
        let loc = Loc {
            offset: next_data_end,
            path_len,
            len,
            crc: store.payload_crc(bytes),
        };
        let merge = bytes.len() <= WRITE_MERGE_MAX;
        let buffered = if merge {
            head_len + bytes.len()
        } else {
            head_len
        };
        if write_buf.len() + buffered > WRITE_GROUP_BYTES {
            flush_data(write_buf, loc.offset)?;
        }
        write_buf.reserve(buffered);
        write_buf.extend_from_slice(&RECORD_MAGIC.to_le_bytes());
        write_buf.extend_from_slice(&loc.path_len.to_le_bytes());
        write_buf.extend_from_slice(&entry.key.0);
        write_buf.extend_from_slice(entry.path.as_bytes());
        if merge {
            write_buf.extend_from_slice(bytes);
        } else {
            // Flush through the header, then write the large payload without copying it.
            let payload_at = loc.offset + head_len as u64;
            flush_data(write_buf, payload_at)?;
            write_at(&files.data, bytes, payload_at)?;
        }
        let mut record = [0u8; INDEX_RECORD];
        record[..KEY].copy_from_slice(&entry.key.0);
        record[KEY..KEY + 8].copy_from_slice(&loc.offset.to_le_bytes());
        record[KEY + 8..KEY + 12].copy_from_slice(&loc.path_len.to_le_bytes());
        record[KEY + 12..KEY + 16].copy_from_slice(&loc.len.to_le_bytes());
        record[KEY + 16..KEY + 20].copy_from_slice(&loc.crc.to_le_bytes());
        let own = zlib_rs::crc32::crc32(0, &record[..INDEX_RECORD - 4]);
        record[INDEX_RECORD - 4..].copy_from_slice(&own.to_le_bytes());
        index_buf.extend_from_slice(&record);
        next_data_end += loc.record_len();
        stored_bytes += u64::from(loc.len);
        if zlib {
            zlib_bytes += loc.record_len();
            zlib_stored += 1;
            zlib_stored_bytes += u64::from(loc.len);
        }
        committed.push((entry.key, loc));
    }

    flush_data(write_buf, next_data_end)?;
    if write_buf.capacity() > RETAIN_CAP {
        *write_buf = Vec::new();
    }
    if over_cap > 0 {
        store.over_cap.fetch_add(over_cap, Relaxed);
    }
    if zlib_over_cap > 0 {
        // Only plain zlib entries stop: BCPack's budget is its own.
        store.over_cap.fetch_add(zlib_over_cap, Relaxed);
        store.zlib.over_cap.fetch_add(zlib_over_cap, Relaxed);
        store.zlib_cap_reached(zlib_bytes);
    }
    if over_reserve > 0 {
        // Nothing more is taken for the rest of the run; nothing is deleted.
        store.full.store(true, Relaxed);
        store.over_cap.fetch_add(over_reserve, Relaxed);
        store.zlib.over_cap.fetch_add(zlib_over_reserve, Relaxed);
        if !store.reserve_reached.swap(true, Relaxed) {
            let dir = store.dir().display();
            let (keep_free_gb, store_gb) = (store.keep_free >> 30, files.data_end >> 30);
            match room.last_free {
                Some(free) => tracing::warn!(
                    dir = %dir,
                    free_mb = free >> 20,
                    keep_free_gb,
                    store_gb,
                    "dstorage store: its drive is nearly full (SUSPECT_DSTORAGE_KEEP_FREE_GB); nothing more is \
                     stored in this run, nothing is deleted"
                ),
                None => tracing::warn!(
                    dir = %dir,
                    keep_free_gb,
                    store_gb,
                    "dstorage store: its drive's free space cannot be read (SUSPECT_DSTORAGE_KEEP_FREE_GB); \
                     nothing more is stored in this run, nothing is deleted"
                ),
            }
        }
    }
    if oversized > 0 {
        store.dropped.fetch_add(oversized, Relaxed);
        store.zlib.queue_full.fetch_add(zlib_oversized, Relaxed);
    }
    if committed.is_empty() {
        return Ok(());
    }

    write_at(&files.index, index_buf, files.index_end)?;
    files.data_end = next_data_end;
    files.index_end += index_buf.len() as u64;
    store.zlib_bytes.store(zlib_bytes, Relaxed);
    store.zlib.stored.fetch_add(zlib_stored, Relaxed);
    store.zlib.stored_bytes.fetch_add(zlib_stored_bytes, Relaxed);
    let stored_count = committed.len() as u64;
    // Only reorder the in-memory publication, after both writes succeed.
    // Never hold two shard locks, including during a resize.
    committed.sort_unstable_by_key(|(key, _)| key.shard());
    for group in committed.chunk_by(|a, b| a.0.shard() == b.0.shard()) {
        let mut index = store
            .shard(&group[0].0)
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let before = index.len();
        index.extend(group.iter().copied());
        store
            .entries
            .fetch_add((index.len() - before) as u64, Relaxed);
    }
    STORED.fetch_add(stored_count, Relaxed);
    STORED_BYTES.fetch_add(stored_bytes, Relaxed);
    store.publish_usage(files.data_end, zlib_bytes);
    Ok(())
}

/// Drain a FIFO prefix. A single large decode must still make progress, but
/// never take the following entry if it would put the batch over budget.
fn take_batch(queue: &mut VecDeque<Entry>, batch: &mut Vec<Entry>) {
    let mut bytes = 0;
    let mut count = 0;
    for entry in queue.iter().take(batch_max()) {
        let next = bytes + entry.bytes.data.len();
        if count != 0 && next > WRITE_BATCH_BYTES {
            break;
        }
        bytes = next;
        count += 1;
    }
    batch.extend(queue.drain(..count));
}

/// Entries per batch; `SUSPECT_DSTORAGE_STORE_BATCH=0` writes them one by
/// one, as before.
fn batch_max() -> usize {
    static MAX: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MAX.get_or_init(|| {
        if std::env::var("SUSPECT_DSTORAGE_STORE_BATCH").is_ok_and(|v| v.trim() == "0") {
            1
        } else {
            WRITE_BATCH_MAX
        }
    })
}

/// The writer: drains queued entries in batches, writes `data.bin` records
/// first, flushes all `index.bin` records in one write, then publishes them
/// one shard at a time. Stops cleanly after any write error so
/// late-enqueued entries do not overwrite or spam logs.
fn write(store: &Store, mut files: Files) {
    let mut write_buf = Vec::new();
    let mut index_buf = Vec::new();
    let mut batch = Vec::with_capacity(WRITE_BATCH_MAX);
    let mut room = Room::new(store.keep_free, || crate::modules::storage::disk_free_known(store.dir()));
    loop {
        batch.clear();
        {
            let mut queue = store.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if !store.writing.load(Acquire) {
                    return;
                }
                if !queue.is_empty() {
                    take_batch(&mut queue, &mut batch);
                    break;
                }
                queue = store.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        }
        if let Err(error) = append_batch(store, &mut files, &batch, &mut write_buf, &mut index_buf, &mut room) {
            tracing::warn!(%error, "dstorage store: a write failed; nothing more is stored in this run");
            store.stop_writing();
            return;
        }
    }
}

/// A file the title opened, as the store tells it apart: its path as the
/// title gave it (lower case), its size and its modification time.
pub(crate) struct FileId {
    path: Box<str>,
    path_hash: u64,
    size: u64,
    time: u64,
}

impl FileId {
    pub(super) fn basename(&self) -> Option<&str> {
        self.path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty())
    }

    /// The hash of its path, which the reads' line counts repeats by.
    pub(super) fn path_hash(&self) -> u64 {
        self.path_hash
    }

    pub(crate) fn of(path: &str, file: &std::fs::File) -> Option<FileId> {
        let meta = file.metadata().ok()?;
        let path: Box<str> = path.to_lowercase().into();
        Some(FileId {
            path_hash: fnv(path.as_bytes()),
            path,
            size: meta.file_size(),
            time: meta.last_write_time(),
        })
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// What decides a request's decoded bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key([u8; KEY]);

impl Hash for Key {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        for chunk in self.0.chunks_exact(8) {
            state.write_u64(u64::from_le_bytes(chunk.try_into().unwrap_or_default()));
        }
    }
}

impl Key {
    /// Whether the key is a plain zlib request's: its last word holds the
    /// decoding bits, the zlib bit alone.
    fn plain_zlib(&self) -> bool {
        self.0[44..] == (ZLIB as u32).to_le_bytes()
    }

    fn shard(&self) -> usize {
        // Mix path and aligned offset. The full key still decides equality.
        let path = u64::from_le_bytes(self.0[..8].try_into().unwrap());
        let offset = u64::from_le_bytes(self.0[24..32].try_into().unwrap());
        ((path ^ offset).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SHARD_BITS)) as usize
    }

    fn of(file: &FileId, request: &Request) -> Key {
        let mut key = [0u8; KEY];
        let decoding = request.options & (ZLIB | BCPACK);
        // BCPACK is a format mask. Preserve the format-1 intermediate for
        // every two-stage format, including individual BC1 through BC7.
        let intermediate = if decoding & ZLIB != 0 && decoding & BCPACK != 0 {
            request.intermediate_size
        } else {
            0
        };
        let words = [file.path_hash, file.size, file.time, request.offset];
        for (i, w) in words.iter().enumerate() {
            key[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
        }
        let small = [request.source_size, intermediate, request.destination_size, decoding as u32];
        for (i, w) in small.iter().enumerate() {
            key[32 + i * 4..36 + i * 4].copy_from_slice(&w.to_le_bytes());
        }
        Key(key)
    }
}

/// A request the store could serve or keep.
pub(crate) struct Wanted<'a> {
    key: Key,
    file: &'a FileId,
}

/// Whether a request is one the store serves and keeps: BCPack (with or
/// without zlib), and zlib alone with `zlib` and a destination of
/// [`ZLIB_STORE_MIN_BYTES`] or more; never a plain copy.
fn decodes(request: &Request, zlib: bool) -> bool {
    request.options & BCPACK != 0
        || (zlib && request.options & ZLIB != 0 && request.destination_size >= ZLIB_STORE_MIN_BYTES)
}

/// The store's interest in a request: a BCPack request (with or without
/// zlib), or zlib alone (SUSPECT_DSTORAGE_STORE_ZLIB, from 16 KiB), from a file
/// the store can tell apart, while the store is open. A zlib-only entry has a
/// key of its own (`Key::of` keys the decoding stages).
pub(crate) fn wanted<'a>(request: &Request, file: Option<&'a FileId>) -> Option<Wanted<'a>> {
    wanted_in(STORE.get()?.state.load(Acquire), STORE_ZLIB.load(Relaxed), request, file)
}

/// Whether the store would serve this request now, so bytes read for it
/// would go unused (a joined read leaves it out). Only looks: no counter.
pub(crate) fn holds(request: &Request, file: Option<&FileId>) -> bool {
    STORE.get().is_some_and(|store| holds_in(store, STORE_ZLIB.load(Relaxed), request, file))
}

/// [`holds`] for `store`, zlib alone kept with `zlib`.
fn holds_in(store: &Store, zlib: bool, request: &Request, file: Option<&FileId>) -> bool {
    if store.state.load(Acquire) != READY || !decodes(request, zlib) || request.options & MEMORY_SOURCE != 0 {
        return false;
    }
    let Some(file) = file else { return false };
    store.lookup(&Key::of(file, request)).is_some()
}

/// [`wanted`] with the store in `state`.
fn wanted_in<'a>(state: u8, zlib: bool, request: &Request, file: Option<&'a FileId>) -> Option<Wanted<'a>> {
    if !decodes(request, zlib) {
        return None;
    }
    match state {
        LOADING | READY => {}
        _ => return None,
    }
    if request.options & MEMORY_SOURCE != 0 {
        MEMORY.fetch_add(1, Relaxed);
        return None;
    }
    let Some(file) = file else {
        UNKNOWN_FILE.fetch_add(1, Relaxed);
        return None;
    };
    Some(Wanted {
        key: Key::of(file, request),
        file,
    })
}

/// Per-thread reader handle for cache hits.
struct Reader {
    open: Option<(PathBuf, std::fs::File)>,
}

impl Reader {
    const fn new() -> Self {
        Self { open: None }
    }

    fn file_for(&mut self, path: &Path) -> Option<&std::fs::File> {
        let matches = self.open.as_ref().is_some_and(|(p, _)| p == path);
        if !matches {
            self.open = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(path)
                .ok()
                .map(|file| (path.to_path_buf(), file));
        }
        self.open.as_ref().map(|(_, file)| file)
    }
}

thread_local! {
    static READER: RefCell<Reader> = const { RefCell::new(Reader::new()) };
}

/// A stored result read back: the thread-local scratch buffer returned on
/// drop, and the slice of decoded bytes inside it.
pub(crate) struct Stored {
    record: Scratch,
    start: usize,
}

impl Stored {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.record[self.start..]
    }
}

/// Why a stored result was not served: this thread lacks a data file handle
/// or scratch space, or the record did not check (dropped from the index).
enum Unread {
    NoReader,
    Bad,
}

enum Payload {
    Owned(Vec<u8>),
    Shared(Arc<Vec<u8>>),
}

impl std::ops::Deref for Payload {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(data) => data,
            Self::Shared(data) => data,
        }
    }
}

/// Drop the payload before releasing the reservation. Another producer
/// may claim the whole allowance immediately, even during shutdown.
pub(crate) struct Kept {
    data: Payload,
    reservation: Reservation,
}

struct Reservation {
    bytes: u64,
    store: &'static Store,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.store.pending.fetch_sub(self.bytes, Relaxed);
    }
}

/// Why [`Store::try_keep`] took no copy (each counted where it is found).
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    NotWriting,
    /// The store is full: its cap or its drive's reserve.
    Full,
    /// The writer's queue had no room, or the copy no memory.
    QueueFull,
}

impl Store {
    /// Room for `n` bytes in the writer's queue (given back when the
    /// reservation drops), unless the store takes no copy now.
    fn reserve(&'static self, n: u64) -> Result<Reservation, Refused> {
        if !self.writing.load(Acquire) {
            return Err(Refused::NotWriting);
        }
        if self.full.load(Relaxed) {
            self.over_cap.fetch_add(1, Relaxed);
            return Err(Refused::Full);
        }
        // A rejected reservation must never consume another producer's room.
        let reserved = self.pending.fetch_update(Relaxed, Relaxed, |used| {
            used.checked_add(n).filter(|&total| total <= QUEUE_BYTES)
        });
        if reserved.is_err() {
            self.dropped.fetch_add(1, Relaxed);
            return Err(Refused::QueueFull);
        }
        Ok(Reservation { store: self, bytes: n })
    }

    #[cfg(test)]
    fn keep(&'static self, bytes: &[u8]) -> Option<Kept> {
        self.try_keep(bytes).ok()
    }

    fn try_keep(&'static self, bytes: &[u8]) -> Result<Kept, Refused> {
        let reservation = self.reserve(bytes.len() as u64)?;
        // A disk cache is optional. A failed copy allocation must leave
        // the decoded destination and all future reservations usable.
        let mut data = Vec::new();
        if data.try_reserve_exact(bytes.len()).is_err() {
            self.dropped.fetch_add(1, Relaxed);
            return Err(Refused::QueueFull);
        }
        data.extend_from_slice(bytes);
        Ok(Kept { data: Payload::Owned(data), reservation })
    }

    /// A copy of `bytes` for the writer, for an entry under `key` whose path
    /// is `path_len` bytes long. A plain zlib record that cannot fit its cap
    /// is refused before the copy; the writer checks again.
    fn keep_for(&'static self, key: &Key, path_len: usize, bytes: &[u8]) -> Option<Kept> {
        self.keep_with(key, path_len, bytes.len(), || self.try_keep(bytes))
    }

    /// As [`Store::keep_for`] without a copy: the writer shares `bytes` with
    /// the RAM cache (VODKA d0456a4). Only the verified prefix goes to disk,
    /// but the writer may outlive RAM eviction, so its queue room is charged
    /// for the full allocation until it lets go.
    fn keep_shared_for(&'static self, key: &Key, path_len: usize, bytes: &Arc<Vec<u8>>) -> Option<Kept> {
        self.keep_with(key, path_len, bytes.len(), || {
            let reservation = self.reserve(bytes.capacity() as u64)?;
            Ok(Kept { data: Payload::Shared(Arc::clone(bytes)), reservation })
        })
    }

    /// The cap check of a plain zlib record of `len` payload bytes, and the
    /// counting of why `make` took none.
    fn keep_with(
        &'static self,
        key: &Key,
        path_len: usize,
        len: usize,
        make: impl FnOnce() -> Result<Kept, Refused>,
    ) -> Option<Kept> {
        if !key.plain_zlib() {
            return make().ok();
        }
        let len = (RECORD_HEAD + path_len + len) as u64;
        let zlib_bytes = self.zlib_bytes.load(Relaxed);
        if !self.fits(key, len, 0, zlib_bytes) {
            self.over_cap.fetch_add(1, Relaxed);
            self.zlib.over_cap.fetch_add(1, Relaxed);
            self.zlib_cap_reached(zlib_bytes);
            return None;
        }
        let refused = match make() {
            Ok(kept) => return Some(kept),
            Err(Refused::NotWriting) => return None,
            Err(Refused::Full) => &self.zlib.over_cap,
            Err(Refused::QueueFull) => &self.zlib.queue_full,
        };
        refused.fetch_add(1, Relaxed);
        None
    }
}

impl Wanted<'_> {
    /// The stored result, checked, if there is one.
    pub(crate) fn get(&self) -> Option<Stored> {
        let store = STORE.get()?;
        if store.state.load(Acquire) != READY {
            UNREADY.fetch_add(1, Relaxed);
            return None;
        }
        self.get_from(store)
    }

    fn get_from(&self, store: &Store) -> Option<Stored> {
        let zlib = self.key.plain_zlib();
        if zlib {
            store.count_zlib_lookup();
        }
        let Some(loc) = store.lookup(&self.key) else {
            MISSES.fetch_add(1, Relaxed);
            return None;
        };
        match self.read(store, loc) {
            Ok(stored) => {
                HITS.fetch_add(1, Relaxed);
                HIT_BYTES.fetch_add(u64::from(loc.len), Relaxed);
                if zlib {
                    store.zlib.served.fetch_add(1, Relaxed);
                    store.zlib.served_bytes.fetch_add(u64::from(loc.len), Relaxed);
                }
                Some(stored)
            }
            Err(Unread::NoReader) => {
                UNREADY.fetch_add(1, Relaxed);
                None
            }
            Err(Unread::Bad) => {
                BAD.fetch_add(1, Relaxed);
                store.evict(&self.key, loc);
                None
            }
        }
    }

    /// Reads and checks the record at `loc`, through this thread's own
    /// handle on the data file and reusable scratch buffer.
    fn read(&self, store: &Store, loc: Loc) -> Result<Stored, Unread> {
        let need = loc.record_len() as usize;
        let record = READER.with(|cell| {
            let mut reader = cell.borrow_mut();
            let file = reader.file_for(&store.data).ok_or(Unread::NoReader)?;
            let mut record = Scratch::read(need).map_err(|_| Unread::NoReader)?;
            read_all_at(file, &mut record, loc.offset).map_err(|_| Unread::Bad)?;
            Ok(record)
        })?;
        let start = RECORD_HEAD + loc.path_len as usize;
        let slice = &record[..];
        let ok = slice[..4] == RECORD_MAGIC.to_le_bytes()
            && slice[4..8] == loc.path_len.to_le_bytes()
            && slice[8..RECORD_HEAD] == self.key.0
            && slice[RECORD_HEAD..start] == *self.file.path.as_bytes()
            && zlib_rs::crc32::crc32(0, &slice[start..]) == loc.crc;
        if ok {
            Ok(Stored { record, start })
        } else {
            Err(Unread::Bad)
        }
    }

    /// A copy of `bytes` for the writer, if its queue has room for them (and
    /// a plain zlib one, its cap).
    pub(crate) fn keep(&self, bytes: &[u8]) -> Option<Kept> {
        STORE.get()?.keep_for(&self.key, self.file.path.len(), bytes)
    }

    /// The same for decoded bytes the RAM cache holds too: shared, not copied.
    pub(super) fn keep_shared(&self, bytes: &Arc<Vec<u8>>) -> Option<Kept> {
        STORE.get()?.keep_shared_for(&self.key, self.file.path.len(), bytes)
    }

    /// Hands a request's decoded bytes (its decode and destination done) to
    /// the writer.
    pub(crate) fn put(self, bytes: Kept) {
        let store = bytes.reservation.store;
        let entry = Entry {
            key: self.key,
            path: self.file.path.clone(),
            bytes,
        };
        let mut queue = store.queue.lock().unwrap_or_else(|e| e.into_inner());
        if !store.writing.load(Acquire) {
            return;
        }
        let was_empty = queue.is_empty();
        queue.push_back(entry);
        drop(queue);
        if was_empty {
            store.wake.notify_one();
        }
    }

    /// The check's result: the stored bytes against a decode of the same
    /// request (`None`: the decode failed). The first mismatches are said.
    pub(crate) fn checked(&self, request: &Request, stored: &[u8], decoded: Option<&[u8]>) {
        CHECKED.fetch_add(1, Relaxed);
        if decoded == Some(stored) {
            return;
        }
        let n = DIFFERENT.fetch_add(1, Relaxed) + 1;
        if n <= 8 || n.is_power_of_two() {
            let first = decoded.map(|d| d.iter().zip(stored).position(|(a, b)| a != b));
            tracing::warn!(
                mismatches = n,
                path = &*self.file.path,
                offset = request.offset,
                source_size = request.source_size,
                destination_size = request.destination_size,
                options = format_args!("{:#x}", request.options),
                stored = stored.len(),
                decoded = ?decoded.map(<[u8]>::len),
                first_difference = ?first,
                "dstorage store: a stored result differs from its decode"
            );
        }
    }
}

/// The store's line of the diagnostics report.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let take = |a: &AtomicU64| a.swap(0, Relaxed);
    let store = STORE.get();
    let state = store.map_or("off", |s| match s.state.load(Acquire) {
        LOADING => "being read",
        READY if !s.writing.load(Acquire) => "on, not writing",
        READY => "on",
        _ => "failed",
    });
    let mb = |b: u64| b as f64 / 1e6;
    tracing::debug!(
        "dstorage store ({state}): decoded requests served {} ({:.1} MB), not found {}, bad entries {}, \
         not looked up: memory source {}, store not read yet {}, file not known {}; stored {} ({:.1} MB), \
         already stored {}, not stored: writer's queue full {}, over the cap or the drive's reserve {}; \
         in the store {} entries, \
         {:.2} GB; checked {}, different {}",
        take(&HITS),
        mb(take(&HIT_BYTES)),
        take(&MISSES),
        take(&BAD),
        take(&MEMORY),
        take(&UNREADY),
        take(&UNKNOWN_FILE),
        take(&STORED),
        mb(take(&STORED_BYTES)),
        take(&DUPLICATES),
        store.map_or(0, |s| take(&s.dropped)),
        store.map_or(0, |s| take(&s.over_cap)),
        store.map_or(0, |s| s.entries.load(Relaxed)),
        DATA_END.load(Relaxed) as f64 / 1e9,
        take(&CHECKED),
        take(&DIFFERENT),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Relaxed);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "bogdy-dstorage-store-{label}-{}-{stamp}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = READER.try_with(|cell| {
                if let Ok(mut reader) = cell.try_borrow_mut()
                    && reader.open.as_ref().is_some_and(|(p, _)| p.starts_with(&self.0))
                {
                    reader.open = None;
                }
            });
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fake_file(path: &str) -> FileId {
        let lower: Box<str> = path.to_lowercase().into();
        FileId {
            path_hash: fnv(lower.as_bytes()),
            path: lower,
            size: 123_456,
            time: 789_012,
        }
    }

    fn fake_request(options: u64, offset: u64, len: u32) -> Request {
        Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: len,
            source: std::ptr::null(),
            offset,
            source_size: len / 2,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    fn fake_key(file: &FileId, offset: u64, len: u32) -> Key {
        Key::of(file, &fake_request(BCPACK, offset, len))
    }

    #[test]
    fn zlib_alone_is_stored_with_the_switch_a_plain_copy_never() {
        let at = |options| fake_request(options, 0, ZLIB_STORE_MIN_BYTES);
        assert!(decodes(&at(ZLIB), true));
        assert!(!decodes(&at(ZLIB), false));
        assert!(decodes(&at(BCPACK), false));
        assert!(decodes(&at(ZLIB | BCPACK), false));
        assert!(!decodes(&at(0), true));
        assert!(!decodes(&at(MEMORY_SOURCE), true));
    }

    /// The whole gate: a zlib-only request from a known file is wanted while
    /// the store is open, under a key apart from BCPack's.
    #[test]
    fn a_zlib_only_request_from_a_known_file_is_wanted() {
        let file = fake_file(r"C:\game\a.rpf");
        let zlib = fake_request(ZLIB, 4096, 32 << 10);
        for state in [LOADING, READY] {
            let w = wanted_in(state, true, &zlib, Some(&file)).expect("zlib alone is wanted");
            assert!(w.key == Key::of(&file, &zlib));
            assert!(w.key != fake_key(&file, 4096, 32 << 10), "BCPack keys apart");
        }
        assert!(wanted_in(READY, false, &zlib, Some(&file)).is_none());
        assert!(wanted_in(READY, true, &fake_request(BCPACK | ZLIB, 0, 64), Some(&file)).is_some());
        assert!(wanted_in(READY, true, &fake_request(0, 0, 64), Some(&file)).is_none());
        assert!(wanted_in(READY, true, &fake_request(ZLIB | MEMORY_SOURCE, 0, 64), Some(&file)).is_none());
        assert!(wanted_in(READY, true, &zlib, None).is_none());
        assert!(wanted_in(FAILED, true, &zlib, Some(&file)).is_none());
    }

    /// What a joined read asks: whether an entry is there, nothing counted,
    /// nothing read, nothing dropped.
    #[test]
    fn holds_only_looks_at_the_index() {
        let store = Store::new(Path::new(""), u64::MAX);
        let file = fake_file(r"C:\game\b.rpf");
        let request = fake_request(BCPACK, 4096, 64);
        let loc = Loc { offset: 0, path_len: 0, len: 64, crc: 0 };
        let key = Key::of(&file, &request);
        store.shard(&key).write().unwrap().insert(key, loc);
        assert!(!holds_in(&store, false, &request, Some(&file)), "not before the store is read");
        store.state.store(READY, Release);
        assert!(holds_in(&store, false, &request, Some(&file)));
        assert!(!holds_in(&store, false, &fake_request(BCPACK, 8192, 64), Some(&file)), "another offset");
        assert!(!holds_in(&store, false, &request, None), "a file it cannot tell apart");
        assert!(!holds_in(&store, false, &fake_request(ZLIB, 4096, 64), Some(&file)), "zlib alone without the switch");
        assert!(!holds_in(&store, true, &fake_request(BCPACK | MEMORY_SOURCE, 4096, 64), Some(&file)));
        assert!(!holds_in(&store, true, &fake_request(0, 4096, 64), Some(&file)), "a plain copy");
        assert!(store.lookup(&Key::of(&file, &request)) == Some(loc), "nothing dropped");
    }

    fn make_entry(file: &FileId, offset: u64, payload: &[u8]) -> Entry {
        static FIXTURE: LazyLock<Store> = LazyLock::new(|| Store::new(Path::new(""), u64::MAX));
        let key = fake_key(file, offset, payload.len() as u32);
        Entry {
            key,
            path: file.path.clone(),
            bytes: FIXTURE.keep(payload).expect("reserve fixture payload"),
        }
    }

    #[test]
    fn startup_failure_drains_queue_and_rejects_delayed_put() {
        static LOCAL: LazyLock<Store> = LazyLock::new(|| Store::new(Path::new(""), u64::MAX));
        let store = &*LOCAL;
        let file = fake_file("textures.rpf");
        let wanted = |offset| Wanted { key: fake_key(&file, offset, 4), file: &file };
        assert_eq!(store.state.load(Acquire), LOADING);

        // Two decodes finish during load. Only one reaches put before startup fails.
        wanted(0).put(store.keep(&[1; 4]).expect("queued"));
        let delayed = store.keep(&[2; 4]).expect("still writing destination");
        assert_eq!(store.queue.lock().unwrap().len(), 1);
        assert_eq!(store.pending.load(Relaxed), 8);

        store.fail_startup();
        assert_eq!(store.state.load(Acquire), FAILED);
        assert!(!store.writing.load(Acquire));
        assert!(store.queue.lock().unwrap().is_empty());
        assert_eq!(store.pending.load(Relaxed), 4);
        assert!(store.keep(&[3; 4]).is_none());

        wanted(4).put(delayed);
        assert!(store.queue.lock().unwrap().is_empty());
        assert_eq!(store.pending.load(Relaxed), 0);
    }

    #[test]
    fn writer_refuses_full_queue_without_charging_bytes() {
        static LOCAL: LazyLock<Store> = LazyLock::new(|| Store::new(Path::new(""), u64::MAX));
        let store = &*LOCAL;
        // Simulate an almost-full queue without allocating 256 MiB.
        store.pending.store(QUEUE_BYTES - 1, Relaxed);
        assert!(store.keep(&[0; 2]).is_none());
        assert_eq!(store.dropped.load(Relaxed), 1);
        assert_eq!(store.pending.load(Relaxed), QUEUE_BYTES - 1);
        let last = store.keep(&[0]).expect("exact fit");
        assert_eq!(store.pending.load(Relaxed), QUEUE_BYTES);
        drop(last);
        assert_eq!(store.pending.fetch_sub(QUEUE_BYTES - 1, Relaxed), QUEUE_BYTES - 1);

        assert_eq!(store.pending.load(Relaxed), 0);
    }

    /// Decoded bytes the RAM cache also holds go to the writer shared, not
    /// copied; the queue is charged their whole allocation until it lets go
    /// (VODKA d0456a4).
    #[test]
    fn shared_bytes_are_charged_their_capacity_and_given_back() {
        static LOCAL: LazyLock<Store> = LazyLock::new(|| Store::new(Path::new(""), u64::MAX));
        let store = &*LOCAL;
        let file = fake_file("shared.rpf");
        let key = fake_key(&file, 0, 4);
        let mut bytes = Vec::with_capacity(64);
        bytes.extend_from_slice(&[7; 4]);
        let bytes = Arc::new(bytes);
        let capacity = bytes.capacity() as u64;
        let kept = store.keep_shared_for(&key, file.path.len(), &bytes).expect("room in the queue");
        assert_eq!(&kept.data[..], &[7; 4]);
        assert_eq!(kept.data.as_ptr(), bytes.as_ptr(), "shared, not copied");
        assert_eq!(store.pending.load(Relaxed), capacity);
        drop(kept);
        assert_eq!(store.pending.load(Relaxed), 0);
        store.pending.store(QUEUE_BYTES - 1, Relaxed);
        assert!(store.keep_shared_for(&key, file.path.len(), &bytes).is_none());
        assert_eq!(store.pending.load(Relaxed), QUEUE_BYTES - 1);
        store.pending.store(0, Relaxed);
    }

    #[test]
    fn cap_parsing_saturates_without_overflow() {
        assert_eq!(parse_cap_bytes(None), DEFAULT_CAP_GB << 30);
        assert_eq!(parse_cap_bytes(Some("0")), 0);
        assert_eq!(parse_cap_bytes(Some(" 64 ")), 64 << 30);
        assert_eq!(parse_cap_bytes(Some("not-a-number")), DEFAULT_CAP_GB << 30);
        assert_eq!(parse_cap_bytes(Some("18446744073709551615")), u64::MAX);
        assert_eq!(parse_zlib_cap_bytes(None), 8 << 30);
        assert_eq!(parse_zlib_cap_bytes(Some("0")), 0);
        assert_eq!(parse_zlib_cap_bytes(Some(" 64 ")), 64 << 20);
        assert_eq!(parse_zlib_cap_bytes(Some("18446744073709551615")), u64::MAX);
    }

    /// The format-1 key bytes stay what they were: a zlib-alone key has no
    /// intermediate size, and each two-stage format (BC1 to BC7 with zlib)
    /// keeps it.
    #[test]
    fn plain_zlib_key_is_distinct_from_bcpack_and_ignores_intermediate_size() {
        let file = FileId {
            path: "test.rpf".into(),
            path_hash: 0x0807060504030201,
            size: 0x100f0e0d0c0b0a09,
            time: 0x1817161514131211,
        };
        let mut req = Request {
            options: ZLIB,
            source_size: 0x24232221,
            intermediate_size: 0x28272625,
            ..fake_request(ZLIB, 0x201f1e1d1c1b1a19, 0x2c2b2a29)
        };
        let plain = Key::of(&file, &req).0;
        assert_eq!(plain, Key::of(&file, &Request { intermediate_size: 0, ..req }).0);
        assert_eq!(FORMAT, 1);
        // Fixed format-1 bytes, including each four-bit format number.
        let mut golden = [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
            17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
            33, 34, 35, 36, 0, 0, 0, 0, 41, 42, 43, 44, 1, 0, 0, 0,
        ];
        assert_eq!(plain, golden);
        for format in 1..=15 {
            for zlib in [false, true] {
                req.options = (format << 1) | u64::from(zlib);
                golden[44] = req.options as u8;
                golden[36..40].copy_from_slice(if zlib { &[37, 38, 39, 40] } else { &[0; 4] });
                let key = Key::of(&file, &req).0;
                assert_eq!(key, golden);
                assert_ne!(key, plain);
            }
        }
    }

    #[test]
    fn roundtrip_write_reload_and_read_small_and_large_entries() {
        let dir = TempDir::new("roundtrip");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).expect("load new store");
        let file = fake_file("G:\\data\\textures.rpf");

        let small: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(31) & 0xff) as u8).collect();
        let large: Vec<u8> = (0..(WRITE_MERGE_MAX + 8192))
            .map(|i| ((i * 17 + 3) & 0xff) as u8)
            .collect();

        let e_small = make_entry(&file, 0x1000, &small);
        // Same archive and offset share a shard. Sizes still distinguish keys.
        let e_large = make_entry(&file, 0x1000, &large);
        let mut write_buf = Vec::new();
        assert!(matches!(
            append_entry(&store, &mut files, &e_small, &mut write_buf).expect("write small"),
            WriteOutcome::Stored
        ));
        assert!(matches!(
            append_entry(&store, &mut files, &e_small, &mut write_buf).expect("dup small"),
            WriteOutcome::Duplicate
        ));
        assert!(matches!(
            append_entry(&store, &mut files, &e_large, &mut write_buf).expect("write large"),
            WriteOutcome::Stored
        ));

        let w_small = Wanted { key: e_small.key, file: &file };
        let w_large = Wanted { key: e_large.key, file: &file };
        assert_eq!(w_small.get_from(&store).expect("hit small").bytes(), small.as_slice());
        assert_eq!(w_large.get_from(&store).expect("hit large").bytes(), large.as_slice());

        // Append torn trailing bytes to both files and verify reload truncates cleanly.
        write_all_at(&files.index, &[0xAB; 13], files.index_end).expect("torn index");
        write_all_at(&files.data, &[0xCD; 77], files.data_end).expect("unindexed data");
        let expected_index_end = files.index_end;
        let expected_data_end = files.data_end;
        drop(files);
        READER.with(|c| c.borrow_mut().open = None);

        let reloaded = Store::new(&dir.0, 64 << 20);
        let reloaded_files = load(&reloaded, &dir.0).expect("reload store");
        assert_eq!(reloaded_files.index_end, expected_index_end);
        assert_eq!(reloaded_files.data_end, expected_data_end);
        assert_eq!(w_small.get_from(&reloaded).expect("reloaded small").bytes(), small.as_slice());
        assert_eq!(w_large.get_from(&reloaded).expect("reloaded large").bytes(), large.as_slice());
    }

    #[test]
    fn reader_scratch_buffer_reused_and_outlier_not_retained() {
        let dir = TempDir::new("scratch");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\mips.rpf");

        let normal = vec![0x5Au8; 256 << 10];
        let outlier = vec![0xA5u8; RETAIN_CAP + 4096];
        let e_normal = make_entry(&file, 0x100, &normal);
        let e_outlier = make_entry(&file, 0x200, &outlier);
        let mut write_buf = Vec::new();
        append_entry(&store, &mut files, &e_normal, &mut write_buf).expect("write normal");
        append_entry(&store, &mut files, &e_outlier, &mut write_buf).expect("write outlier");

        let w_normal = Wanted { key: e_normal.key, file: &file };
        let first_ptr = {
            let s = w_normal.get_from(&store).expect("first read");
            assert_eq!(s.bytes(), normal.as_slice());
            s.record.as_ptr() as usize
        };
        let second_ptr = {
            let s = w_normal.get_from(&store).expect("second read");
            assert_eq!(s.bytes(), normal.as_slice());
            s.record.as_ptr() as usize
        };
        assert_eq!(first_ptr, second_ptr, "steady-state cache hits must reuse the scratch buffer");

        let w_outlier = Wanted { key: e_outlier.key, file: &file };
        {
            let s = w_outlier.get_from(&store).expect("outlier read");
            assert_eq!(s.bytes(), outlier.as_slice());
            assert!(s.record.len() > RETAIN_CAP);
        }
        // An oversized record must not displace the normal buffer. Archive
        // reads can use that same allocation on the next miss.
        assert_eq!(Scratch::read(4096).unwrap().as_ptr() as usize, first_ptr);
    }

    #[test]
    fn reader_recovers_after_transient_open_failure() {
        let dir = TempDir::new("recover");
        let store = Store::new(&dir.0, 16 << 20);
        let file = fake_file("G:\\data\\transient.rpf");
        let payload = vec![0x33u8; 4096];
        let entry = make_entry(&file, 0x400, &payload);
        let wanted = Wanted { key: entry.key, file: &file };

        // Before `data.bin` exists, `read` returns `NoReader` without permanently
        // poisoning the thread-local reader handle.
        let dummy_loc = Loc {
            offset: HEADER,
            path_len: file.path.len() as u32,
            len: payload.len() as u32,
            crc: zlib_rs::crc32::crc32(0, &payload),
        };
        assert!(matches!(wanted.read(&store, dummy_loc), Err(Unread::NoReader)));

        // Once the store is created, the same thread immediately succeeds.
        let mut files = load(&store, &dir.0).expect("load store");
        let mut write_buf = Vec::new();
        append_entry(&store, &mut files, &entry, &mut write_buf).expect("write entry");
        let stored = wanted.get_from(&store).expect("reader must recover and hit");
        assert_eq!(stored.bytes(), payload.as_slice());
    }

    #[test]
    fn corrupt_record_evicted_without_affecting_other_keys() {
        let dir = TempDir::new("corrupt");
        let store = Store::new(&dir.0, 16 << 20);
        let mut files = load(&store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\crc.rpf");

        let a = vec![0x11u8; 1024];
        let b = vec![0x22u8; 1024];
        let e_a = make_entry(&file, 0x10, &a);
        let e_b = make_entry(&file, 0x20, &b);
        let mut write_buf = Vec::new();
        append_entry(&store, &mut files, &e_a, &mut write_buf).expect("write a");
        append_entry(&store, &mut files, &e_b, &mut write_buf).expect("write b");

        // Flip one byte inside `a`'s payload.
        let loc_a = store.lookup(&e_a.key).unwrap();
        let payload_at = loc_a.offset + (RECORD_HEAD + loc_a.path_len as usize) as u64;
        write_all_at(&files.data, &[0xFF], payload_at).expect("corrupt a");

        let w_a = Wanted { key: e_a.key, file: &file };
        let w_b = Wanted { key: e_b.key, file: &file };
        assert!(w_a.get_from(&store).is_none());
        assert!(store.lookup(&e_a.key).is_none());
        assert_eq!(w_b.get_from(&store).expect("b intact").bytes(), b.as_slice());
    }

    #[test]
    fn warm_store_recovers_damaged_entry_until_decoder_identity_changes() {
        let dir = TempDir::new("warm-recovery");
        let file = fake_file("G:\\data\\warm.rpf");
        let entry = make_entry(&file, 0x100, &[0x42; 64]);
        let wanted = Wanted { key: entry.key, file: &file };
        let reopen = || {
            let store = Store::new(&dir.0, 16 << 20);
            let files = load(&store, &dir.0).expect("open store");
            (store, files)
        };
        let mut buf = Vec::new();
        {
            let (store, mut files) = reopen();
            append_entry(&store, &mut files, &entry, &mut buf).expect("seed entry");
            write_all_at(&files.data, &[0xff], files.data_end - 1).expect("damage payload");
        }
        {
            let (store, mut files) = reopen();
            assert!(store.lookup(&entry.key).is_some());
            assert!(wanted.get_from(&store).is_none());
            assert!(matches!(
                append_entry(&store, &mut files, &entry, &mut buf).expect("replace damaged entry"),
                WriteOutcome::Stored
            ));
        }
        READER.with(|c| c.borrow_mut().open = None);
        {
            let (store, files) = reopen();
            assert_eq!(wanted.get_from(&store).expect("replacement wins").bytes(), &[0x42; 64]);

            // Both files agree with each other but belong to a different decoder.
            let mut stale = identity();
            stale[0] ^= 1;
            for handle in [&files.data, &files.index] {
                write_all_at(handle, &stale, MAGIC.len() as u64).expect("change decoder identity");
            }
        }
        READER.with(|c| c.borrow_mut().open = None);
        let (store, files) = reopen();
        assert!(wanted.get_from(&store).is_none());
        assert_eq!(files.data.metadata().unwrap().len(), HEADER);
        assert_eq!(files.index.metadata().unwrap().len(), HEADER);
    }

    #[test]
    fn over_cap_skips_payload_crc_and_keeps_later_exact_fit() {
        let dir = TempDir::new("batch-cap");
        let file = fake_file("batch.rpf");
        let batch = [
            make_entry(&file, 0x100, &[1; 4096]),
            make_entry(&file, 0x200, &[7; 64]),
        ];
        let cap = HEADER + (RECORD_HEAD + file.path.len() + 64) as u64;
        let store = Store::new(&dir.0, cap);
        let mut files = load(&store, &dir.0).unwrap();
        append_batch(&store, &mut files, &batch, &mut Vec::new(), &mut Vec::new(), &mut Room::off()).unwrap();
        assert_eq!(files.data_end, cap);
        assert_eq!(store.over_cap.load(Relaxed), 1);
        assert_eq!(store.checksummed_bytes.load(Relaxed), 64);
        assert_eq!(store.entries.load(Relaxed), 1);
        assert!(store.lookup(&batch[0].key).is_none());
        let hit = Wanted {
            key: batch[1].key,
            file: &file,
        };
        assert_eq!(hit.get_from(&store).unwrap().bytes(), &[7; 64]);
    }

    #[test]
    fn reads_legacy_format_one_with_unchanged_decoder_identity() {
        assert_eq!(FORMAT, 1);
        let mut hash = blake3::Hasher::new();
        hash.update(&1u32.to_le_bytes());
        for part in bogdy_formats::bcpack::IDENTITY {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        hash.update(&[bogdy_formats::bcpack::old_bc7_reading() as u8]);
        let decoder = hash.finalize();
        assert_eq!(&identity(), decoder.as_bytes());

        // Build a v1 pair independently of the current writer and shard layout.
        let dir = TempDir::new("legacy");
        let file = fake_file("v1.rpf");
        let key = fake_key(&file, 0x1000, 4);
        let mut header = MAGIC.to_vec();
        header.extend_from_slice(decoder.as_bytes());
        let mut data = header.clone();
        data.extend_from_slice(b"LDSR");
        data.extend_from_slice(&6u32.to_le_bytes());
        data.extend_from_slice(&key.0);
        data.extend_from_slice(b"v1.rpfabcd");
        let mut record = key.0.to_vec();
        record.extend_from_slice(&48u64.to_le_bytes());
        record.extend_from_slice(&6u32.to_le_bytes());
        record.extend_from_slice(&4u32.to_le_bytes());
        record.extend_from_slice(&zlib_rs::crc32::crc32(0, b"abcd").to_le_bytes());
        record.extend_from_slice(&zlib_rs::crc32::crc32(0, &record).to_le_bytes());
        header.extend_from_slice(&record);
        std::fs::write(dir.0.join("data.bin"), &data).unwrap();
        std::fs::write(dir.0.join("index.bin"), &header).unwrap();
        let store = Store::new(&dir.0, 1 << 20);
        let files = load(&store, &dir.0).unwrap();
        assert_eq!(files.data_end, data.len() as u64);
        assert_eq!(files.index_end, header.len() as u64);
        let wanted = Wanted { key, file: &file };
        assert_eq!(wanted.get_from(&store).unwrap().bytes(), b"abcd");
    }

    #[test]
    fn shard_writes_allow_unrelated_hits_and_stale_evictions_cannot_remove_replacements() {
        let dir = TempDir::new("shards");
        let file = fake_file("aligned.rpf");
        let store = Store::new(&dir.0, 1 << 20);
        let mut files = load(&store, &dir.0).unwrap();
        assert_eq!(store.index.len(), 16);
        let batch: Vec<_> = (0..16)
            .map(|shard| {
                let offset = (0..1024)
                    .map(|i| i * 65536)
                    .find(|&off| fake_key(&file, off, 64).shard() == shard)
                    .unwrap();
                make_entry(&file, offset, &[shard as u8; 64])
            })
            .collect();
        let mut write = Vec::new();
        let mut index = Vec::new();
        append_batch(&store, &mut files, &batch, &mut write, &mut index, &mut Room::off()).unwrap();
        assert_eq!(store.entries.load(Relaxed), 16);
        let key = batch[1].key;
        let replacement = make_entry(
            &file,
            u64::from_le_bytes(key.0[24..32].try_into().unwrap()),
            &[9; 64],
        );
        let old = store.lookup(&key).unwrap();
        std::thread::scope(|scope| {
            let busy = store.index[0].write().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let store = &store;
            let file = &file;
            let files = &mut files;
            scope.spawn(move || {
                let wanted = Wanted { key, file };
                assert_eq!(wanted.get_from(store).unwrap().bytes(), &[1; 64]);
                store.evict(&key, old);
                assert_eq!(store.entries.load(Relaxed), 15);
                append_batch(store, files, &[replacement], &mut write, &mut index, &mut Room::off()).unwrap();
                tx.send(()).unwrap();
            });
            let progress = rx.recv_timeout(std::time::Duration::from_secs(5));
            drop(busy);
            progress.expect("unrelated shard blocked");
            store.evict(&key, old);
        });
        assert_eq!(store.entries.load(Relaxed), 16);
        let wanted = Wanted { key, file: &file };
        assert_eq!(wanted.get_from(&store).unwrap().bytes(), &[9; 64]);
    }

    #[test]
    fn batches_stop_before_crossing_16_mib_and_drain_an_oversized_entry_alone() {
        let file = fake_file("batch.rpf");
        let mib = 1 << 20;
        let payload = vec![0; 16 * mib + 1];
        let mut queue: VecDeque<_> = [15 * mib, mib + 1, 15 * mib - 1, 16 * mib + 1, 1]
            .into_iter()
            .enumerate()
            .map(|(i, len)| make_entry(&file, i as u64, &payload[..len]))
            .collect();
        let mut batch = Vec::new();
        for expected in [&[15 * mib][..], &[mib + 1, 15 * mib - 1], &[16 * mib + 1], &[1]] {
            batch.clear();
            take_batch(&mut queue, &mut batch);
            assert_eq!(batch.iter().map(|entry| entry.bytes.data.len()).collect::<Vec<_>>(), expected);
        }
        assert!(queue.is_empty());
    }

    // Encode the original single-record v1 layout independently of append_batch,
    // append_entry (which calls it), Loc and the writer's size constants.
    fn legacy_files(batch: &[Entry]) -> (Vec<u8>, Vec<u8>) {
        let mut data = b"bogdy dstorage\0\0".to_vec();
        data.extend_from_slice(&identity());
        let mut index = data.clone();
        for entry in batch {
            let offset = data.len() as u64;
            let path_len = (entry.path.len() as u32).to_le_bytes();
            let bytes = &entry.bytes.data;
            data.extend_from_slice(b"LDSR");
            data.extend_from_slice(&path_len);
            data.extend_from_slice(&entry.key.0);
            data.extend_from_slice(entry.path.as_bytes());
            data.extend_from_slice(bytes);

            let mut record = entry.key.0.to_vec();
            record.extend_from_slice(&offset.to_le_bytes());
            record.extend_from_slice(&path_len);
            record.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            record.extend_from_slice(&zlib_rs::crc32::crc32(0, bytes).to_le_bytes());
            record.extend_from_slice(&zlib_rs::crc32::crc32(0, &record).to_le_bytes());
            index.extend_from_slice(&record);
        }
        (data, index)
    }

    #[test]
    fn grouped_records_match_single_writes_across_flushes() {
        let dir = TempDir::new("grouped");
        let single_dir = TempDir::new("single");
        let store = Store::new(&dir.0, 64 << 20);
        let single = Store::new(&single_dir.0, store.cap);
        let mut files = load(&store, &dir.0).unwrap();
        let mut single_files = load(&single, &single_dir.0).unwrap();
        let file = fake_file("batch.rpf");
        let small = WRITE_MERGE_MAX;
        // Four headers put the fourth record over the group limit. Follow it with
        // a direct payload, then leave two small records for the final flush.
        let batch: Vec<_> = [small, small, small, small, small + 1, 17, 99]
            .into_iter()
            .enumerate()
            .map(|(i, len)| make_entry(&file, i as u64, &vec![i as u8; len]))
            .collect();
        append_batch(&store, &mut files, &batch, &mut Vec::new(), &mut Vec::new(), &mut Room::off()).unwrap();
        let mut buf = Vec::new();
        for entry in &batch {
            append_entry(&single, &mut single_files, entry, &mut buf).unwrap();
        }
        drop(files);
        drop(single_files);
        let (data, index) = legacy_files(&batch);
        for (name, expected) in [("data.bin", data), ("index.bin", index)] {
            let grouped = std::fs::read(dir.0.join(name)).unwrap();
            let individual = std::fs::read(single_dir.0.join(name)).unwrap();
            assert!(grouped == expected, "{name} differs from v1");
            assert!(grouped == individual, "{name} differs");
        }

        let reopened = Store::new(&dir.0, store.cap);
        let _files = load(&reopened, &dir.0).unwrap();
        for entry in &batch {
            let hit = Wanted {
                key: entry.key,
                file: &file,
            };
            assert_eq!(
                hit.get_from(&reopened).unwrap().bytes(),
                &entry.bytes.data[..]
            );
        }
    }

    #[test]
    fn exact_group_limit_direct_payload_and_oversized_header_preserve_offsets() {
        let dir = TempDir::new("group-limits");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).unwrap();
        let file = fake_file("limit.rpf");
        let head = RECORD_HEAD + file.path.len();
        let long = fake_file(&"a".repeat(256 << 10));
        let mut batch: Vec<_> = (0..4)
            .map(|i| make_entry(&file, i, &vec![1; (64 << 10) - head]))
            .collect();
        batch.push(make_entry(&file, 4, &vec![2; 64 << 10]));
        batch.push(make_entry(&file, 5, &vec![3; (64 << 10) + 1]));
        batch.push(make_entry(&long, 6, &[4]));
        batch.push(make_entry(&file, 7, &[5]));
        let writes = RefCell::new(Vec::new());
        append_batch_with(
            &store, &mut files, &batch, &mut vec![99; 42], &mut Vec::new(),
            &mut Room::off(),
            |file, bytes, at| {
                writes.borrow_mut().push((at, bytes.len()));
                write_all_at(file, bytes, at)
            },
        ).unwrap();
        let mut offset = HEADER;
        let mut expected = Vec::new();
        for len in [256 << 10, 2 * head + (64 << 10), (64 << 10) + 1, RECORD_HEAD + long.path.len() + 1, head + 1] {
            expected.push((offset, len));
            offset += len as u64;
        }
        expected.push((HEADER, batch.len() * INDEX_RECORD));
        assert_eq!(writes.into_inner(), expected);
        assert_eq!(files.data_end, offset);
        let (data, index) = legacy_files(&batch);
        assert_eq!(files.index_end, index.len() as u64);
        assert!(std::fs::read(dir.0.join("data.bin")).unwrap() == data);
        assert!(std::fs::read(dir.0.join("index.bin")).unwrap() == index);
        let mut queue = (0..33).map(|i| make_entry(&file, i, &[1])).collect();
        batch.clear();
        take_batch(&mut queue, &mut batch);
        assert_eq!((batch.len(), queue.len()), (32, 1));
    }

    #[test]
    fn partial_data_and_torn_index_writes_publish_nothing_and_reopen_only_complete_records() {
        let file = fake_file("failure.rpf");
        let batch: Vec<_> = [65536, 65536, 65536, 65536, 65537, 7]
            .into_iter()
            .enumerate()
            .map(|(i, len)| {
                let payload = vec![i as u8; len];
                if i == 0 {
                    zlib_entry(&file, 0, &payload)
                } else {
                    make_entry(&file, i as u64, &payload)
                }
            })
            .collect();
        // First group, second group through the header, direct payload,
        // final suffix, then index (one full record plus a torn one).
        for fail_at in 0..5 {
            let dir = TempDir::new("torn");
            let store = Store::new(&dir.0, 64 << 20);
            let mut files = load(&store, &dir.0).unwrap();
            let calls = std::cell::Cell::new(0);
            let result = append_batch_with(
                &store, &mut files, &batch, &mut Vec::new(), &mut Vec::new(),
                &mut Room::off(),
                |f, bytes, at| {
                    let i = calls.get();
                    calls.set(i + 1);
                    if i == fail_at {
                        let partial = if i == 4 { INDEX_RECORD + 5 } else { bytes.len() / 2 };
                        write_all_at(f, &bytes[..partial], at)?;
                        return Err(std::io::ErrorKind::WriteZero.into());
                    }
                    write_all_at(f, bytes, at)
                },
            );
            assert!(result.is_err());
            assert_eq!(calls.get(), fail_at + 1);
            assert_eq!((files.data_end, files.index_end), (HEADER, HEADER));
            assert_eq!(store.zlib_bytes.load(Relaxed), 0);
            assert!(batch.iter().all(|entry| store.lookup(&entry.key).is_none()));
            drop(files);

            let reopened = Store::new(&dir.0, store.cap);
            let files = load(&reopened, &dir.0).unwrap();
            let kept = usize::from(fail_at == 4);
            let (data, index) = legacy_files(&batch[..kept]);
            assert_eq!(reopened.zlib_bytes.load(Relaxed), data.len() as u64 - HEADER);
            assert_eq!((files.data_end, files.index_end), (data.len() as u64, index.len() as u64));
            assert!(std::fs::read(dir.0.join("data.bin")).unwrap() == data);
            assert!(std::fs::read(dir.0.join("index.bin")).unwrap() == index);
            for (i, entry) in batch.iter().enumerate() {
                assert_eq!(reopened.lookup(&entry.key).is_some(), i < kept);
            }
        }
    }

    #[test]
    fn failed_group_write_leaves_the_index_untouched() {
        let dir = TempDir::new("group-error");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).unwrap();
        files.data = std::fs::File::open(&store.data).unwrap(); // read-only
        let file = fake_file("batch.rpf");
        let batch = [
            make_entry(&file, 1, &[1; 17]),
            make_entry(&file, 2, &[2; 99]),
        ];
        let mut buf = Vec::new();
        assert!(append_batch(&store, &mut files, &batch, &mut buf, &mut Vec::new(), &mut Room::off()).is_err());
        // Both records reached the same failed write.
        assert_eq!(buf.len(), 2 * (RECORD_HEAD + file.path.len()) + 17 + 99);
        assert_eq!((files.data_end, files.index_end), (HEADER, HEADER));
        assert_eq!(files.index.metadata().unwrap().len(), HEADER);
        assert!(batch.iter().all(|entry| store.lookup(&entry.key).is_none()));
    }

    #[test]
    fn batched_write_deduplicates_and_reloads_cleanly() {
        let dir = TempDir::new("batch");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\batch.rpf");

        let a: Vec<u8> = (0..8192u32).map(|i| (i * 13 & 0xff) as u8).collect();
        let b: Vec<u8> = (0..(WRITE_MERGE_MAX + 4096)).map(|i| (i * 29 & 0xff) as u8).collect();
        let batch = vec![
            make_entry(&file, 0x100, &a),
            make_entry(&file, 0x100, &a), // intra-batch duplicate
            make_entry(&file, 0x200, &b),
        ];
        let mut write_buf = Vec::new();
        let mut index_buf = Vec::new();
        append_batch(&store, &mut files, &batch, &mut write_buf, &mut index_buf, &mut Room::off()).expect("append batch");
        assert_eq!(store.entries.load(Relaxed), 2);
        assert_eq!(files.index_end, HEADER + 2 * INDEX_RECORD as u64);

        let w_a = Wanted { key: batch[0].key, file: &file };
        let w_b = Wanted { key: batch[2].key, file: &file };
        assert_eq!(w_a.get_from(&store).expect("hit a").bytes(), a.as_slice());
        assert_eq!(w_b.get_from(&store).expect("hit b").bytes(), b.as_slice());

        // Reloading from disk must see the exact same two entries.
        drop(files);
        READER.with(|c| c.borrow_mut().open = None);
        let reloaded = Store::new(&dir.0, 64 << 20);
        let reloaded_files = load(&reloaded, &dir.0).expect("reload batched store");
        assert_eq!(reloaded_files.index_end, HEADER + 2 * INDEX_RECORD as u64);
        assert_eq!(w_a.get_from(&reloaded).expect("reloaded a").bytes(), a.as_slice());
        assert_eq!(w_b.get_from(&reloaded).expect("reloaded b").bytes(), b.as_slice());
    }

    #[test]
    fn streaming_index_load_spans_multiple_chunks() {
        let dir = TempDir::new("chunks");
        let count = INDEX_CHUNK_RECORDS + 37;
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\many.rpf");
        let mut write_buf = Vec::new();
        let mut keys = Vec::with_capacity(count);
        for i in 0..count {
            let payload = [(i & 0xff) as u8; 64];
            let entry = make_entry(&file, (i as u64) * 64, &payload);
            keys.push(entry.key);
            append_entry(&store, &mut files, &entry, &mut write_buf).expect("write");
        }
        drop(files);
        READER.with(|c| c.borrow_mut().open = None);

        let reloaded = Store::new(&dir.0, 64 << 20);
        let _files = load(&reloaded, &dir.0).expect("reload store");
        assert_eq!(reloaded.entries.load(Relaxed), count as u64);
        for &idx in &[0, INDEX_CHUNK_RECORDS - 1, INDEX_CHUNK_RECORDS, count - 1] {
            let w = Wanted { key: keys[idx], file: &file };
            let got = w.get_from(&reloaded).expect("entry present");
            assert_eq!(got.bytes(), vec![(idx & 0xff) as u8; 64].as_slice());
        }
    }

    const GB: u64 = 1 << 30;

    #[test]
    fn the_store_leaves_its_drive_its_reserve() {
        // 12 GiB free with 3 GiB stored and 10 kept free: 2 GiB more may go.
        assert!(Room::new(10 * GB, || Some(12 * GB)).allows(3 * GB, 2 * GB));
        assert!(!Room::new(10 * GB, || Some(12 * GB)).allows(3 * GB, 2 * GB + 1));
        // Already under the reserve: nothing more.
        assert!(!Room::new(10 * GB, || Some(10 * GB - 1)).allows(0, 1));
        // Another reserve, as asked.
        assert!(Room::new(GB, || Some(2 * GB)).allows(0, GB));
        assert!(!Room::new(GB, || Some(2 * GB)).allows(0, GB + 1));
    }

    #[test]
    fn free_space_is_looked_at_again_after_look_every() {
        let looks = std::cell::Cell::new(0);
        let free_gb = std::cell::Cell::new(100u64);
        let mut room = Room::new(10 * GB, || {
            looks.set(looks.get() + 1);
            Some(free_gb.get() * GB)
        });
        assert!(room.allows(0, 1 << 20));
        // Within LOOK_EVERY of the last look: no look, the limit then holds.
        free_gb.set(0);
        assert!(room.allows(LOOK_EVERY - (1 << 20), 1 << 20));
        assert_eq!(looks.get(), 1);
        // Past it: the drive has filled up from elsewhere since.
        free_gb.set(10);
        assert!(!room.allows(LOOK_EVERY, 1 << 20));
        assert_eq!(looks.get(), 2);
        assert_eq!(room.last_free, Some(10 * GB));
    }

    #[test]
    fn a_drive_whose_free_space_is_unknown_takes_nothing_more() {
        let mut room = Room::new(10 * GB, || None);
        assert!(!room.allows(5 * GB, 1));
        assert_eq!(room.last_free, None);
    }

    #[test]
    fn no_reserve_never_looks_at_the_drive() {
        let mut room = Room::new(0, || -> Option<u64> { panic!("looked with no reserve") });
        assert!(room.allows(u64::MAX - 1, 1));
        assert!(Room::off().allows(0, u64::MAX));
    }

    #[test]
    fn keep_free_parsing() {
        assert_eq!(parse_keep_free_bytes(None), DEFAULT_KEEP_FREE_GB << 30);
        assert_eq!(parse_keep_free_bytes(Some("0")), 0);
        assert_eq!(parse_keep_free_bytes(Some(" 25 ")), 25 << 30);
        assert_eq!(parse_keep_free_bytes(Some("-1")), DEFAULT_KEEP_FREE_GB << 30);
        assert_eq!(parse_keep_free_bytes(Some("18446744073709551615")), u64::MAX);
    }

    /// The writer at the reserve: what leaves it is stored, then nothing more
    /// is taken in the run, and nothing already stored goes.
    #[test]
    fn at_the_reserve_the_store_stops_taking_entries_and_deletes_nothing() {
        let dir = TempDir::new("reserve");
        let store: &'static Store = Box::leak(Box::new(Store::new(&dir.0, 64 << 20)));
        let mut files = load(store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\reserve.rpf");
        let payload = vec![0x5Au8; 4096];
        let record = (RECORD_HEAD + file.path.len() + payload.len()) as u64;
        // Room on the drive for one record over its 10 GiB reserve.
        let mut room = Room::new(10 * GB, || Some(10 * GB + record));
        let mut bufs = (Vec::new(), Vec::new());
        let batch = vec![make_entry(&file, 0x100, &payload), make_entry(&file, 0x200, &payload)];
        append_batch(store, &mut files, &batch, &mut bufs.0, &mut bufs.1, &mut room).expect("append");
        assert_eq!(store.entries.load(Relaxed), 1);
        assert_eq!(files.data_end, HEADER + record);
        assert!(store.full.load(Relaxed) && store.reserve_reached.load(Relaxed));
        assert_eq!(store.over_cap.load(Relaxed), 1);

        // Producers are refused from now on, entries already queued too.
        assert!(store.keep(&payload).is_none());
        assert_eq!(store.over_cap.load(Relaxed), 2);
        let later = vec![make_entry(&file, 0x300, &payload)];
        append_batch(store, &mut files, &later, &mut bufs.0, &mut bufs.1, &mut room).expect("append later");
        assert_eq!(store.over_cap.load(Relaxed), 3);

        // What was stored is still served, and the files did not shrink.
        let kept = Wanted { key: batch[0].key, file: &file };
        assert_eq!(kept.get_from(store).expect("stored entry").bytes(), payload.as_slice());
        assert_eq!(files.data.metadata().unwrap().len(), HEADER + record);
        assert_eq!(files.index.metadata().unwrap().len(), HEADER + INDEX_RECORD as u64);
        assert!(Wanted { key: batch[1].key, file: &file }.get_from(store).is_none());
    }

    fn zlib_entry(file: &FileId, offset: u64, payload: &[u8]) -> Entry {
        let mut entry = make_entry(file, offset, payload);
        entry.key = Key::of(file, &fake_request(ZLIB, offset, payload.len() as u32));
        entry
    }

    #[test]
    fn only_a_zlib_alone_key_is_plain_zlib() {
        let file = fake_file("keys.rpf");
        assert!(Key::of(&file, &fake_request(ZLIB, 0, 1 << 16)).plain_zlib());
        for format in 1..=15u64 {
            for zlib in [0, ZLIB] {
                assert!(!Key::of(&file, &fake_request((format << 1) | zlib, 0, 1 << 16)).plain_zlib());
            }
        }
        assert!(!Key::of(&file, &fake_request(0, 0, 64)).plain_zlib());
    }

    #[test]
    fn plain_zlib_under_16_kib_is_neither_wanted_nor_held() {
        let file = fake_file(r"C:\game\small.rpf");
        let small = fake_request(ZLIB, 0, ZLIB_STORE_MIN_BYTES - 1);
        let enough = fake_request(ZLIB, 0, ZLIB_STORE_MIN_BYTES);
        assert!(wanted_in(READY, true, &small, Some(&file)).is_none());
        assert!(wanted_in(READY, true, &enough, Some(&file)).is_some());
        // BCPack has no minimum.
        assert!(wanted_in(READY, false, &fake_request(BCPACK, 0, 64), Some(&file)).is_some());
        assert!(wanted_in(READY, true, &fake_request(BCPACK | ZLIB, 0, 64), Some(&file)).is_some());
        // A small entry stored before is not held either: a joined read
        // still reads its bytes, since the store will not serve it.
        let store = Store::new(Path::new(""), u64::MAX);
        store.state.store(READY, Release);
        let loc = Loc { offset: 0, path_len: 0, len: 64, crc: 0 };
        for key in [Key::of(&file, &small), Key::of(&file, &enough)] {
            store.shard(&key).write().unwrap().insert(key, loc);
        }
        assert!(!holds_in(&store, true, &small, Some(&file)));
        assert!(holds_in(&store, true, &enough, Some(&file)));
        assert!(!holds_in(&store, false, &enough, Some(&file)), "not without the switch");
    }

    #[test]
    fn zlib_cap_parsing() {
        assert_eq!(parse_zlib_cap_bytes(None), DEFAULT_ZLIB_CAP_MB << 20);
        assert_eq!(parse_zlib_cap_bytes(Some("0")), 0);
        assert_eq!(parse_zlib_cap_bytes(Some(" 64 ")), 64 << 20);
        assert_eq!(parse_zlib_cap_bytes(Some("x")), DEFAULT_ZLIB_CAP_MB << 20);
        assert_eq!(parse_zlib_cap_bytes(Some("18446744073709551615")), u64::MAX);
    }

    /// Plain zlib entries stop at their own cap, which survives a reload
    /// (superseded records count) and takes nothing from BCPack's budget.
    #[test]
    fn zlib_cap_survives_reload_and_leaves_the_whole_bcpack_budget() {
        let dir = TempDir::new("zlib-cap");
        let file = fake_file("assets.rpf");
        let payload = vec![7u8; ZLIB_STORE_MIN_BYTES as usize];
        let record = (RECORD_HEAD + file.path.len() + payload.len()) as u64;
        let new_store = || Store { zlib_cap: record, ..Store::new(&dir.0, HEADER + 2 * record) };
        let append = |store: &Store, files: &mut Files, entries: &[Entry]| {
            append_batch(store, files, entries, &mut Vec::new(), &mut Vec::new(), &mut Room::off()).unwrap();
        };
        let store = new_store();
        let mut files = load(&store, &dir.0).unwrap();
        let batch = [zlib_entry(&file, 1, &payload), zlib_entry(&file, 2, &payload), make_entry(&file, 3, &payload)];
        append(&store, &mut files, &batch);
        assert_eq!(store.zlib_bytes.load(Relaxed), record);
        assert_eq!(files.data_end, HEADER + 2 * record);
        assert_eq!((store.zlib.stored.load(Relaxed), store.zlib.over_cap.load(Relaxed)), (1, 1));
        assert!(store.zlib_full.load(Relaxed));
        assert!(!store.full.load(Relaxed), "BCPack entries are still taken");
        drop(files);
        READER.with(|c| c.borrow_mut().open = None);

        let store = new_store();
        let mut files = load(&store, &dir.0).unwrap();
        assert_eq!(store.zlib_bytes.load(Relaxed), record);
        let more = [zlib_entry(&file, 2, &payload), make_entry(&file, 4, &payload), make_entry(&file, 5, &payload)];
        append(&store, &mut files, &more);
        assert_eq!(files.data_end, HEADER + 3 * record, "BCPack had its whole budget, and no more");
        for (key, there) in [
            (batch[0].key, true),
            (batch[1].key, false),
            (batch[2].key, true),
            (more[1].key, true),
            (more[2].key, false),
        ] {
            let hit = Wanted { key, file: &file }.get_from(&store);
            assert_eq!(hit.map(|h| h.bytes() == payload.as_slice()), there.then_some(true));
        }
    }

    /// A producer's copy of a plain zlib result that cannot fit the cap is
    /// not made; BCPack's are, and each refusal is counted as zlib.
    #[test]
    fn a_zlib_copy_that_cannot_fit_its_cap_is_not_taken() {
        let file = fake_file("G:\\data\\cap.rpf");
        let payload = vec![1u8; ZLIB_STORE_MIN_BYTES as usize];
        let record = (RECORD_HEAD + file.path.len() + payload.len()) as u64;
        let store: &'static Store =
            Box::leak(Box::new(Store { zlib_cap: 2 * record, ..Store::new(Path::new(""), u64::MAX) }));
        let zlib = Key::of(&file, &fake_request(ZLIB, 0, payload.len() as u32));
        let bcpack = fake_key(&file, 0, payload.len() as u32);
        let path_len = file.path.len();
        store.zlib_bytes.store(record, Relaxed);
        assert!(store.keep_for(&zlib, path_len, &payload).is_some(), "an exact fit");
        store.zlib_bytes.store(record + 1, Relaxed);
        assert!(store.keep_for(&zlib, path_len, &payload).is_none());
        assert_eq!((store.zlib.over_cap.load(Relaxed), store.over_cap.load(Relaxed)), (1, 1));
        assert!(store.zlib_full.load(Relaxed) && !store.full.load(Relaxed));
        assert_eq!(store.pending.load(Relaxed), 0, "no copy charged");
        assert!(store.keep_for(&bcpack, path_len, &payload).is_some(), "BCPack is not held to the zlib cap");

        // A full store and a full queue refuse zlib copies too, counted.
        store.zlib_bytes.store(0, Relaxed);
        store.full.store(true, Relaxed);
        assert!(store.keep_for(&zlib, path_len, &payload).is_none());
        assert_eq!(store.zlib.over_cap.load(Relaxed), 2);
        store.full.store(false, Relaxed);
        store.pending.store(QUEUE_BYTES, Relaxed);
        assert!(store.keep_for(&zlib, path_len, &payload).is_none());
        assert_eq!(store.zlib.queue_full.load(Relaxed), 1);
        store.pending.store(0, Relaxed);
    }

    #[test]
    fn zlib_lookups_hits_bytes_and_entries_are_counted() {
        let dir = TempDir::new("zlib-counts");
        let store = Store::new(&dir.0, 64 << 20);
        let mut files = load(&store, &dir.0).expect("load store");
        let file = fake_file("G:\\data\\counts.rpf");
        let payload = vec![3u8; ZLIB_STORE_MIN_BYTES as usize + 100];
        let batch = vec![zlib_entry(&file, 0x40, &payload), make_entry(&file, 0x80, &payload)];
        let zlib = Wanted { key: batch[0].key, file: &file };
        assert!(zlib.get_from(&store).is_none(), "a miss");
        append_batch(&store, &mut files, &batch, &mut Vec::new(), &mut Vec::new(), &mut Room::off()).expect("append");
        assert_eq!(zlib.get_from(&store).expect("a hit").bytes(), payload.as_slice());
        assert!(Wanted { key: batch[1].key, file: &file }.get_from(&store).is_some());

        let (z, len) = (&store.zlib, payload.len() as u64);
        assert_eq!(z.lookups.load(Relaxed), 2, "BCPack lookups are not zlib's");
        assert_eq!((z.served.load(Relaxed), z.served_bytes.load(Relaxed)), (1, len));
        assert_eq!((z.stored.load(Relaxed), z.stored_bytes.load(Relaxed)), (1, len));
        let record = (RECORD_HEAD + file.path.len() + payload.len()) as u64;
        assert_eq!(store.zlib_bytes.load(Relaxed), record);

        // A reload finds the plain zlib bytes in the file.
        drop(files);
        READER.with(|c| c.borrow_mut().open = None);
        let reloaded = Store::new(&dir.0, 64 << 20);
        let _files = load(&reloaded, &dir.0).expect("reload store");
        assert_eq!(reloaded.zlib_bytes.load(Relaxed), record);
    }

    #[test]
    fn the_zlib_line_is_said_at_the_first_lookup_then_at_powers_of_two_from_1024() {
        let due: Vec<u64> = (1..=5000).filter(|&n| zlib_line_due(n)).collect();
        assert_eq!(due, [1, 1024, 2048, 4096]);
    }

}
