//! V2.8 (AMD, opt-in): the translated shader entries of [`crate::shader_cache`]
//! kept in one append-only file instead of one loose file each.
//!
//! The loose cache is about 165,000 files (5.5 GiB); every start opens tens of
//! thousands of them, and each open costs far more than its read on Windows
//! (Defender, a nearly full SSD). The pipeline blobs already have a pack
//! (`pipeline/blobs/pack.rs`, V2.7); this is its counterpart for translations,
//! made for a cache too large to be read whole: only a small index is read at
//! the start and each entry is read in place from one open file.
//!
//! Idea credit: the shader packfile of vodka-rdna cache-v06 (VGLALALA,
//! 42518f3 / e7b9ed7). Own implementation.
//!
//! Files, in the shader cache's folder beside its `<xx>/` folders:
//! - `shader-pack-v1.data`: a 16-byte header ([`DATA_MAGIC`], version), then
//!   records: [`REC_MAGIC`], the entry's 32-byte cache key, the entry's length
//!   (u32 LE), the first 16 bytes of blake3(key || entry), then the entry: the
//!   same bytes the loose file holds. Only ever appended. A later record of a
//!   key replaces an earlier one.
//! - `shader-pack-v1.index`: a 16-byte header ([`INDEX_MAGIC`], version), then
//!   one 48-byte row per data record, in data order: key, offset (u64 LE),
//!   length (u32 LE), the first 4 bytes of blake3 of the 44 bytes before it.
//!   Only a shortcut: rows are accepted while they are whole and describe
//!   contiguous records inside the data file; the data after the last
//!   accepted row is scanned (each record's hash checked), and the writer
//!   rewrites the index (temporary file, flushed, renamed) when it was missing,
//!   damaged or behind.
//! - `shader-pack-v1.lock`: opened with no sharing by the one process that
//!   writes. Any other process (PREPARE and a game at once) reads the pack
//!   without changing it and writes its translations as loose files.
//!
//! Safety of the cache:
//! - Every read checks the record's key, length and hash; a bad record is
//!   ignored and the loose file is read (or the shader translated again, whose
//!   new record then replaces the bad one).
//! - A record cut short (a crash, a full disk) ends the data: the writer cuts
//!   it off at open. A whole record whose hash does not match is skipped.
//! - Loose files are never deleted nor changed: they stay readable for what the
//!   pack lacks, and with the switch off the cache is exactly the loose one.
//!   A loose entry read while the pack is on, whose own digest is intact, is
//!   copied into the pack (the loose file stays), so an existing cache moves
//!   into the pack as it is used.
//! - The pack stops growing at [`MAX_DATA`]; past it new entries go loose.
//!
//! `BOGDY_SHADER_PACK=1`: on (AMD cards only). Unset or `0`: off, the loose
//! files exactly as before. Runtime only: same keys, same bytes.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use bogdy_pipeline::{Cache, CacheKey};

/// The switch: `1`, `on`, `true` or `yes` turn the pack on.
pub const SWITCH: &str = "BOGDY_SHADER_PACK";
const DATA_NAME: &str = "shader-pack-v1.data";
const INDEX_NAME: &str = "shader-pack-v1.index";
const LOCK_NAME: &str = "shader-pack-v1.lock";
const DATA_MAGIC: &[u8; 8] = b"VSPDATA1";
const INDEX_MAGIC: &[u8; 8] = b"VSPINDX1";
const VERSION: u32 = 1;
const FILE_HEADER: usize = 16;
const REC_MAGIC: &[u8; 4] = b"VSR1";
const REC_HEADER: usize = 4 + 32 + 4 + 16;
const INDEX_ROW: usize = 32 + 8 + 4 + 4;
/// A record that says it is longer is not a record.
const MAX_ENTRY: usize = 64 << 20;
/// The data file grows no further (old translations are not compacted yet).
const MAX_DATA: u64 = 8 << 30;
/// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;

type Key = [u8; 32];

/// Whether the pack is used: only when the switch asks for it, and only on an
/// AMD card (the card is not asked otherwise).
fn wanted(value: Option<&str>, amd: impl FnOnce() -> bool) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    ) && amd()
}

#[cfg(not(test))]
fn card_is_amd() -> bool {
    crate::vendor::card_vendor() == Some(crate::vendor::AMD)
}

/// Unit tests list no card; the pack's own tests pass the switch directly.
#[cfg(test)]
fn card_is_amd() -> bool {
    false
}

/// Whether this run uses the pack (decided once).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = wanted(std::env::var(SWITCH).ok().as_deref(), card_is_amd);
        if on {
            tracing::info!(
                "shader cache: translations kept in one pack file, the loose files still read for what it lacks \
                 ({SWITCH}=0: the loose files only)"
            );
        }
        on
    })
}

fn file_header(magic: &[u8; 8]) -> [u8; FILE_HEADER] {
    let mut header = [0u8; FILE_HEADER];
    header[..8].copy_from_slice(magic);
    header[8..12].copy_from_slice(&VERSION.to_le_bytes());
    header
}

fn header_ok(bytes: &[u8], magic: &[u8; 8]) -> bool {
    bytes.len() >= FILE_HEADER && &bytes[..8] == magic && bytes[8..12] == VERSION.to_le_bytes()
}

fn record_hash(key: &Key, entry: &[u8]) -> [u8; 16] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(key);
    hasher.update(entry);
    let mut out = [0u8; 16];
    out.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    out
}

fn record_header(key: &Key, entry: &[u8]) -> [u8; REC_HEADER] {
    let mut header = [0u8; REC_HEADER];
    header[..4].copy_from_slice(REC_MAGIC);
    header[4..36].copy_from_slice(key);
    header[36..40].copy_from_slice(&(entry.len() as u32).to_le_bytes());
    header[40..].copy_from_slice(&record_hash(key, entry));
    header
}

/// A record header's key and entry length, if it is one.
fn parse_record(header: &[u8]) -> Option<(Key, usize)> {
    if header.len() < REC_HEADER || &header[..4] != REC_MAGIC {
        return None;
    }
    let key: Key = header[4..36].try_into().ok()?;
    let len = u32::from_le_bytes(header[36..40].try_into().ok()?) as usize;
    (len > 0 && len <= MAX_ENTRY).then_some((key, len))
}

fn index_row(key: &Key, offset: u64, len: u32) -> [u8; INDEX_ROW] {
    let mut row = [0u8; INDEX_ROW];
    row[..32].copy_from_slice(key);
    row[32..40].copy_from_slice(&offset.to_le_bytes());
    row[40..44].copy_from_slice(&len.to_le_bytes());
    let check = blake3::hash(&row[..44]);
    row[44..].copy_from_slice(&check.as_bytes()[..4]);
    row
}

fn parse_row(row: &[u8]) -> Option<(Key, u64, u32)> {
    if row.len() < INDEX_ROW || row[44..48] != blake3::hash(&row[..44]).as_bytes()[..4] {
        return None;
    }
    Some((
        row[..32].try_into().ok()?,
        u64::from_le_bytes(row[32..40].try_into().ok()?),
        u32::from_le_bytes(row[40..44].try_into().ok()?),
    ))
}

/// Whether a loose entry's own trailing digest (blake3 of key || body, the
/// layout `shader_cache` writes) matches: only such entries are copied in.
fn loose_intact(key: &CacheKey, bytes: &[u8]) -> bool {
    let Some((body, digest)) = bytes.split_last_chunk::<{ blake3::OUT_LEN }>() else {
        return false;
    };
    if body.is_empty() {
        return false;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(key.as_bytes());
    hasher.update(body);
    hasher.finalize().as_bytes() == digest
}

fn read_exact_at(file: &File, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_all_at(file: &File, mut offset: u64, mut buf: &[u8]) -> io::Result<()> {
    while !buf.is_empty() {
        match file.seek_write(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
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

/// The index rows that still describe the data: whole, with a good check, and
/// contiguous records inside `data_len`. Also whether the whole file was such.
fn load_index(path: &Path, data_len: u64) -> (Vec<(Key, u64, u32)>, bool) {
    let Ok(bytes) = std::fs::read(path) else {
        return (Vec::new(), false);
    };
    if !header_ok(&bytes, INDEX_MAGIC) {
        return (Vec::new(), false);
    }
    let mut rows = Vec::with_capacity((bytes.len() - FILE_HEADER) / INDEX_ROW);
    let mut end = FILE_HEADER as u64;
    let mut at = FILE_HEADER;
    while let Some((key, offset, len)) = bytes.get(at..at + INDEX_ROW).and_then(parse_row) {
        let next = offset + (REC_HEADER as u64) + u64::from(len);
        if offset != end || len == 0 || len as usize > MAX_ENTRY || next > data_len {
            break;
        }
        rows.push((key, offset, len));
        end = next;
        at += INDEX_ROW;
    }
    let whole = at == bytes.len();
    (rows, whole)
}

/// Records of the data from `from` on, read in order: whole ones are listed
/// (those whose hash does not match are skipped); the first one cut short or
/// malformed ends the data. Returns the rows and where the whole records end.
fn scan_data(
    file: &File,
    from: u64,
    data_len: u64,
) -> io::Result<(Vec<(Key, u64, u32)>, u64, usize)> {
    let mut reader = BufReader::with_capacity(1 << 20, file.try_clone()?);
    io::Seek::seek(&mut reader, io::SeekFrom::Start(from))?;
    let mut rows = Vec::new();
    let mut skipped = 0;
    let mut pos = from;
    let mut header = [0u8; REC_HEADER];
    let mut entry = Vec::new();
    loop {
        if read_full(&mut reader, &mut header)? != REC_HEADER {
            break;
        }
        let Some((key, len)) = parse_record(&header) else {
            break;
        };
        let next = pos + (REC_HEADER + len) as u64;
        if next > data_len {
            break;
        }
        entry.resize(len, 0);
        if read_full(&mut reader, &mut entry)? != len {
            break;
        }
        if header[40..] == record_hash(&key, &entry) {
            rows.push((key, pos, len as u32));
        } else {
            skipped += 1;
        }
        pos = next;
    }
    Ok((rows, pos, skipped))
}

struct Writer {
    data: File,
    index: Option<File>,
    end: u64,
    index_end: u64,
    /// An index row failed to be written: no more rows this run (the next
    /// open scans the data past the last row and rewrites the index).
    index_stopped: bool,
    _lock: File,
}

/// One cache folder's pack.
pub struct Pack {
    reader: File,
    at: RwLock<HashMap<Key, (u64, u32)>>,
    writer: Option<Mutex<Writer>>,
    warned_full: AtomicBool,
    warned_write: AtomicBool,
}

impl Pack {
    /// Opens the pack in `dir`: as its writer when `write` and no other
    /// process holds the lock, else read-only. A read-only open of a missing
    /// or foreign pack fails (the loose files are used then).
    pub fn open(dir: &Path, write: bool) -> io::Result<Self> {
        let lock = if write {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(dir.join(LOCK_NAME))
                .ok()
        } else {
            None
        };
        let data_path = dir.join(DATA_NAME);
        let index_path = dir.join(INDEX_NAME);
        let data = if lock.is_some() {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(SHARE_ALL)
                .open(&data_path)?
        } else {
            OpenOptions::new()
                .read(true)
                .share_mode(SHARE_ALL)
                .open(&data_path)?
        };
        let mut data_len = data.metadata()?.len();
        let mut head = [0u8; FILE_HEADER];
        let head_ok = data_len >= FILE_HEADER as u64
            && read_exact_at(&data, 0, &mut head).is_ok()
            && header_ok(&head, DATA_MAGIC);
        if !head_ok {
            if lock.is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a shader pack",
                ));
            }
            // Empty, cut before its header, or of another version: nothing in
            // it can be read, start it again.
            if data_len > 0 {
                tracing::warn!(
                    bytes = data_len,
                    "shader pack: not of this version, started again"
                );
            }
            data.set_len(0)?;
            write_all_at(&data, 0, &file_header(DATA_MAGIC))?;
            data_len = FILE_HEADER as u64;
        }
        let (mut rows, mut index_whole) = if head_ok {
            load_index(&index_path, data_len)
        } else {
            (Vec::new(), false)
        };
        // The last row must name the record it points at: an index left from
        // before the data was cut and appended again would otherwise make the
        // scan start inside a record (and cut good records off).
        if let Some(&(key, offset, len)) = rows.last() {
            let mut header = [0u8; REC_HEADER];
            let matches = read_exact_at(&data, offset, &mut header).is_ok()
                && parse_record(&header) == Some((key, len as usize));
            if !matches {
                rows.clear();
                index_whole = false;
            }
        }
        let covered = rows.last().map_or(FILE_HEADER as u64, |&(_, offset, len)| {
            offset + REC_HEADER as u64 + u64::from(len)
        });
        let (scanned, end, skipped) = scan_data(&data, covered, data_len)?;
        let recovered = scanned.len();
        rows.extend(scanned);
        let cut = data_len - end;
        let writer = match lock {
            Some(lock) => {
                if cut > 0 {
                    data.set_len(end)?;
                }
                let index_end = if !index_whole || recovered > 0 || skipped > 0 || cut > 0 {
                    rewrite_index(&index_path, &rows)
                        .inspect_err(|e| {
                            tracing::warn!(error = %e, "shader pack: the index could not be written again");
                            // Better none than a stale one: the next open rebuilds it.
                            let _ = std::fs::remove_file(&index_path);
                        })
                        .ok()
                } else {
                    Some(FILE_HEADER as u64 + (rows.len() * INDEX_ROW) as u64)
                };
                // Without a good index the data is still appended: the next
                // open scans what the index lacks.
                let index = index_end.and_then(|_| {
                    OpenOptions::new()
                        .read(true)
                        .write(true)
                        .share_mode(SHARE_ALL)
                        .open(&index_path)
                        .ok()
                });
                Some(Mutex::new(Writer {
                    data,
                    index_stopped: index.is_none(),
                    index,
                    end,
                    index_end: index_end.unwrap_or(0),
                    _lock: lock,
                }))
            }
            None => None,
        };
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_ALL)
            .open(&data_path)?;
        let mut at = HashMap::with_capacity(rows.len());
        for (key, offset, len) in rows {
            at.insert(key, (offset, len));
        }
        tracing::info!(
            entries = at.len(),
            mb = format_args!("{:.1}", end as f64 / 1e6),
            recovered,
            skipped,
            cut_bytes = cut,
            writer = writer.is_some(),
            "shader pack: opened (recovered: records past the index; skipped: damaged; cut_bytes: a record cut short)"
        );
        Ok(Pack {
            reader,
            at: RwLock::new(at),
            writer,
            warned_full: AtomicBool::new(false),
            warned_write: AtomicBool::new(false),
        })
    }

    /// Whether this process appends to the pack.
    pub fn is_writer(&self) -> bool {
        self.writer.is_some()
    }

    fn contains(&self, key: &Key) -> bool {
        self.at
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(key)
    }

    /// The entry of `key`, if the pack has a whole record of it whose hash matches.
    pub fn get(&self, key: &Key) -> Option<Vec<u8>> {
        let (offset, len) = *self.at.read().unwrap_or_else(|e| e.into_inner()).get(key)?;
        let mut buf = vec![0u8; REC_HEADER + len as usize];
        let good = read_exact_at(&self.reader, offset, &mut buf).is_ok()
            && parse_record(&buf) == Some((*key, len as usize))
            && buf[40..REC_HEADER] == record_hash(key, &buf[REC_HEADER..]);
        if !good {
            tracing::debug!("shader pack: a damaged record ignored");
            let mut at = self.at.write().unwrap_or_else(|e| e.into_inner());
            if at.get(key) == Some(&(offset, len)) {
                at.remove(key);
            }
            return None;
        }
        buf.drain(..REC_HEADER);
        Some(buf)
    }

    /// Appends the entry of `key`. Fails when read-only, full or on a write
    /// error (whatever was written of the record is cut off again).
    pub fn append(&self, key: &Key, entry: &[u8]) -> io::Result<()> {
        let Some(writer) = &self.writer else {
            return Err(io::Error::other("shader pack: read-only in this process"));
        };
        if entry.is_empty() || entry.len() > MAX_ENTRY {
            return Err(io::Error::other("shader pack: entry size out of range"));
        }
        let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
        let size = (REC_HEADER + entry.len()) as u64;
        if w.end + size > MAX_DATA {
            if !self.warned_full.swap(true, Relaxed) {
                tracing::warn!("shader pack: full, new translations are written as loose files");
            }
            return Err(io::Error::other("shader pack: full"));
        }
        let mut record = Vec::with_capacity(size as usize);
        record.extend_from_slice(&record_header(key, entry));
        record.extend_from_slice(entry);
        let offset = w.end;
        if let Err(e) = write_all_at(&w.data, offset, &record) {
            let _ = w.data.set_len(offset);
            if !self.warned_write.swap(true, Relaxed) {
                tracing::warn!(error = %e, "shader pack: append failed, the entry is written as a loose file");
            }
            return Err(e);
        }
        w.end = offset + size;
        if !w.index_stopped
            && let Some(index) = &w.index
        {
            let row = index_row(key, offset, entry.len() as u32);
            let at = w.index_end;
            if write_all_at(index, at, &row).is_ok() {
                w.index_end = at + INDEX_ROW as u64;
            } else {
                let _ = index.set_len(at);
                w.index_stopped = true;
            }
        }
        self.at
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(*key, (offset, entry.len() as u32));
        Ok(())
    }
}

/// Writes the whole index for `rows` into a temporary file, flushed, then
/// renamed over the index. Returns its length.
fn rewrite_index(path: &Path, rows: &[(Key, u64, u32)]) -> io::Result<u64> {
    let tmp = path.with_extension(format!("index.tmp-{}", std::process::id()));
    let mut bytes = Vec::with_capacity(FILE_HEADER + rows.len() * INDEX_ROW);
    bytes.extend_from_slice(&file_header(INDEX_MAGIC));
    for (key, offset, len) in rows {
        bytes.extend_from_slice(&index_row(key, *offset, *len));
    }
    if let Err(e) = write_and_rename(&tmp, path, &bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(bytes.len() as u64)
}

fn write_and_rename(tmp: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(tmp, path)
}

/// The packs opened in this process, by cache folder (`None`: it could not be
/// opened, the loose files are used).
static PACKS: RwLock<Vec<(PathBuf, Option<Arc<Pack>>)>> = RwLock::new(Vec::new());

/// The pack of the cache folder holding the loose entry `path` (`<root>/<xx>/<rest>`).
fn pack_for(path: &Path) -> Option<Arc<Pack>> {
    let root = path.parent()?.parent()?;
    if let Some((_, pack)) = PACKS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(dir, _)| dir == root)
    {
        return pack.clone();
    }
    let mut packs = PACKS.write().unwrap_or_else(|e| e.into_inner());
    if let Some((_, pack)) = packs.iter().find(|(dir, _)| dir == root) {
        return pack.clone();
    }
    let pack = match Pack::open(root, true) {
        Ok(pack) => Some(Arc::new(pack)),
        Err(e) => {
            tracing::warn!(error = %e, "shader pack: cannot be opened, the loose files are used");
            None
        }
    };
    packs.push((root.to_path_buf(), pack.clone()));
    pack
}

/// The bytes of the entry `key` whose loose file is `path`: from the pack
/// first when it is on, else (or when it lacks it) from the loose file.
pub fn read(path: &Path, key: &CacheKey) -> Option<Vec<u8>> {
    read_with(enabled(), path, key)
}

fn read_with(on: bool, path: &Path, key: &CacheKey) -> Option<Vec<u8>> {
    if on && let Some(pack) = pack_for(path) {
        if let Some(entry) = pack.get(key.as_bytes()) {
            return Some(entry);
        }
        let loose = std::fs::read(path).ok()?;
        if pack.is_writer() && !pack.contains(key.as_bytes()) && loose_intact(key, &loose) {
            // A copy: the loose file stays. A failure only leaves it loose.
            let _ = pack.append(key.as_bytes(), &loose);
        }
        return Some(loose);
    }
    std::fs::read(path).ok()
}

/// Keeps the entry `bytes` of `key`: appended to the pack when it is on and
/// this process writes it, else (or on any failure) as a loose file.
pub fn store(cache: &Cache, key: &CacheKey, bytes: &[u8]) -> anyhow::Result<()> {
    store_with(enabled(), cache, key, bytes)
}

fn store_with(on: bool, cache: &Cache, key: &CacheKey, bytes: &[u8]) -> anyhow::Result<()> {
    if on
        && let Some(pack) = pack_for(&cache.path_for(key))
        && pack.append(key.as_bytes(), bytes).is_ok()
    {
        return Ok(());
    }
    cache.store(key, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("bogdy-shader-pack-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
        fn data(&self) -> PathBuf {
            self.0.join(DATA_NAME)
        }
        fn index(&self) -> PathBuf {
            self.0.join(INDEX_NAME)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn key(n: u8) -> Key {
        [n; 32]
    }

    fn entry(n: u8, len: usize) -> Vec<u8> {
        (0..len).map(|i| n.wrapping_add(i as u8)).collect()
    }

    /// A loose entry laid out as `shader_cache` writes it: body then blake3(key || body).
    fn loose_entry(key: &CacheKey, body: &[u8]) -> Vec<u8> {
        let mut hasher = blake3::Hasher::new();
        hasher.update(key.as_bytes());
        hasher.update(body);
        let mut out = body.to_vec();
        out.extend_from_slice(hasher.finalize().as_bytes());
        out
    }

    #[test]
    fn should_be_off_unless_asked_and_only_on_amd() {
        assert!(!wanted(None, || true));
        assert!(!wanted(Some("0"), || true));
        assert!(!wanted(Some("off"), || true));
        assert!(wanted(Some("1"), || true));
        assert!(wanted(Some(" On "), || true));
        assert!(!wanted(Some("1"), || false));
        assert!(!wanted(None, || panic!("the card is not asked when off")));
    }

    #[test]
    fn should_round_trip_entries_through_reopen() {
        let dir = Dir::new("round-trip");
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            assert!(pack.is_writer());
            pack.append(&key(1), &entry(1, 100)).unwrap();
            pack.append(&key(2), &entry(2, 5000)).unwrap();
            pack.append(&key(1), &entry(9, 70)).unwrap();
            assert_eq!(pack.get(&key(1)), Some(entry(9, 70)));
            assert_eq!(pack.get(&key(2)), Some(entry(2, 5000)));
            assert_eq!(pack.get(&key(3)), None);
        }
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(
            pack.get(&key(1)),
            Some(entry(9, 70)),
            "a later record replaces an earlier one"
        );
        assert_eq!(pack.get(&key(2)), Some(entry(2, 5000)));
        let rows =
            (std::fs::metadata(dir.index()).unwrap().len() as usize - FILE_HEADER) / INDEX_ROW;
        assert_eq!(rows, 3);
    }

    #[test]
    fn should_ignore_a_record_whose_checksum_does_not_match() {
        let dir = Dir::new("checksum");
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            pack.append(&key(1), &entry(1, 64)).unwrap();
            pack.append(&key(2), &entry(2, 64)).unwrap();
        }
        let mut bytes = std::fs::read(dir.data()).unwrap();
        bytes[FILE_HEADER + REC_HEADER + 10] ^= 0x40;
        std::fs::write(dir.data(), &bytes).unwrap();
        // Through the index: the read check catches it.
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(pack.get(&key(1)), None);
        assert_eq!(pack.get(&key(2)), Some(entry(2, 64)));
        // A new record of the key replaces the damaged one.
        pack.append(&key(1), &entry(1, 64)).unwrap();
        assert_eq!(pack.get(&key(1)), Some(entry(1, 64)));
        drop(pack);
        // Through a rebuild: the damaged record is skipped, the ones after it kept.
        std::fs::write(dir.data(), &bytes).unwrap();
        std::fs::remove_file(dir.index()).unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(pack.get(&key(1)), None);
        assert_eq!(pack.get(&key(2)), Some(entry(2, 64)));
    }

    #[test]
    fn should_cut_a_torn_tail_on_open() {
        let dir = Dir::new("torn");
        let whole;
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            pack.append(&key(1), &entry(1, 300)).unwrap();
            pack.append(&key(2), &entry(2, 300)).unwrap();
            whole = std::fs::metadata(dir.data()).unwrap().len();
        }
        // A record whose header was written but whose entry was cut short.
        let mut bytes = std::fs::read(dir.data()).unwrap();
        let torn = entry(3, 300);
        bytes.extend_from_slice(&record_header(&key(3), &torn));
        bytes.extend_from_slice(&torn[..100]);
        std::fs::write(dir.data(), &bytes).unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(std::fs::metadata(dir.data()).unwrap().len(), whole);
        assert_eq!(pack.get(&key(1)), Some(entry(1, 300)));
        assert_eq!(pack.get(&key(2)), Some(entry(2, 300)));
        assert_eq!(pack.get(&key(3)), None);
        // Appends go on from the cut.
        pack.append(&key(3), &torn).unwrap();
        drop(pack);
        // Half a header and zeros (a power cut) end the data too.
        let mut bytes = std::fs::read(dir.data()).unwrap();
        let before = bytes.len() as u64;
        bytes.extend_from_slice(&REC_MAGIC[..2]);
        bytes.extend_from_slice(&[0; 40]);
        std::fs::write(dir.data(), &bytes).unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(std::fs::metadata(dir.data()).unwrap().len(), before);
        assert_eq!(pack.get(&key(3)), Some(torn));
    }

    #[test]
    fn should_rebuild_a_missing_damaged_or_lagging_index_from_the_data() {
        let dir = Dir::new("index");
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            for n in 1..=4 {
                pack.append(&key(n), &entry(n, 50 * usize::from(n)))
                    .unwrap();
            }
        }
        let full = std::fs::read(dir.index()).unwrap();
        let check = |dir: &Dir| {
            let pack = Pack::open(&dir.0, true).unwrap();
            for n in 1..=4 {
                assert_eq!(
                    pack.get(&key(n)),
                    Some(entry(n, 50 * usize::from(n))),
                    "entry {n}"
                );
            }
            drop(pack);
            assert_eq!(
                std::fs::read(dir.index()).unwrap(),
                full,
                "the index is written again whole"
            );
        };
        std::fs::remove_file(dir.index()).unwrap();
        check(&dir);
        // Behind the data (the data was appended, the row was not).
        std::fs::write(dir.index(), &full[..FILE_HEADER + INDEX_ROW]).unwrap();
        check(&dir);
        // A row cut short.
        std::fs::write(dir.index(), &full[..FILE_HEADER + 2 * INDEX_ROW + 7]).unwrap();
        check(&dir);
        // A row damaged in the middle.
        let mut bad = full.clone();
        bad[FILE_HEADER + INDEX_ROW + 33] ^= 1;
        std::fs::write(dir.index(), &bad).unwrap();
        check(&dir);
        // Rows past the data (the data file was cut by hand).
        let data = std::fs::read(dir.data()).unwrap();
        let first_two = FILE_HEADER + 2 * REC_HEADER + 150;
        std::fs::write(dir.data(), &data[..first_two]).unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(pack.get(&key(2)), Some(entry(2, 100)));
        assert_eq!(pack.get(&key(3)), None);
        drop(pack);
        assert_eq!(
            std::fs::metadata(dir.index()).unwrap().len() as usize,
            FILE_HEADER + 2 * INDEX_ROW
        );
        // A foreign data file is started again by the writer.
        std::fs::write(dir.data(), b"not a pack at all").unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(pack.get(&key(1)), None);
        assert_eq!(
            std::fs::metadata(dir.data()).unwrap().len(),
            FILE_HEADER as u64
        );
    }

    #[test]
    fn should_not_trust_an_index_left_from_before_the_data_was_cut() {
        let dir = Dir::new("stale");
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            for n in 1..=3 {
                pack.append(&key(n), &entry(n, 40)).unwrap();
            }
        }
        let stale = std::fs::read(dir.index()).unwrap();
        let data = std::fs::read(dir.data()).unwrap();
        std::fs::write(dir.data(), &data[..FILE_HEADER + REC_HEADER + 40]).unwrap();
        {
            let pack = Pack::open(&dir.0, true).unwrap();
            pack.append(&key(7), &entry(7, 33)).unwrap();
            pack.append(&key(8), &entry(8, 90)).unwrap();
        }
        let len = std::fs::metadata(dir.data()).unwrap().len();
        std::fs::write(dir.index(), &stale).unwrap();
        let pack = Pack::open(&dir.0, true).unwrap();
        assert_eq!(
            std::fs::metadata(dir.data()).unwrap().len(),
            len,
            "no good record cut"
        );
        assert_eq!(pack.get(&key(1)), Some(entry(1, 40)));
        assert_eq!(pack.get(&key(7)), Some(entry(7, 33)));
        assert_eq!(pack.get(&key(8)), Some(entry(8, 90)));
        assert_eq!(pack.get(&key(2)), None);
    }

    #[test]
    fn should_let_only_one_writer_hold_the_pack() {
        let dir = Dir::new("lock");
        let writer = Pack::open(&dir.0, true).unwrap();
        writer.append(&key(1), &entry(1, 10)).unwrap();
        let reader = Pack::open(&dir.0, true).unwrap();
        assert!(!reader.is_writer());
        assert_eq!(reader.get(&key(1)), Some(entry(1, 10)));
        assert!(reader.append(&key(2), &entry(2, 10)).is_err());
        drop(reader);
        drop(writer);
        let next = Pack::open(&dir.0, true).unwrap();
        assert!(
            next.is_writer(),
            "the lock is let go with its process's pack"
        );
        // A reader never makes nor fixes a pack.
        let empty = Dir::new("lock-none");
        assert!(Pack::open(&empty.0, false).is_err());
        assert!(!empty.data().exists());
    }

    #[test]
    fn should_fall_back_to_loose_files_and_copy_intact_ones_in() {
        let dir = Dir::new("fallback");
        let cache = Cache::open(&dir.0).unwrap();
        let k = CacheKey::for_version("shader.dxil", 2, b"loose");
        let path = cache.path_for(&k);
        let loose = loose_entry(&k, b"VSH2 translated");
        cache.store(&k, &loose).unwrap();
        assert_eq!(read_with(true, &path, &k), Some(loose.clone()));
        let pack = pack_for(&path).unwrap();
        assert_eq!(pack.get(k.as_bytes()), Some(loose.clone()), "copied in");
        assert_eq!(std::fs::read(&path).unwrap(), loose, "the loose file stays");
        // A damaged loose entry is handed over as before but not copied.
        let k2 = CacheKey::for_version("shader.dxil", 2, b"damaged");
        let mut bad = loose_entry(&k2, b"VSH2 other");
        bad[3] ^= 1;
        cache.store(&k2, &bad).unwrap();
        assert_eq!(read_with(true, &cache.path_for(&k2), &k2), Some(bad));
        assert_eq!(pack.get(k2.as_bytes()), None);
        // New entries go to the pack only, and are read from it.
        let k3 = CacheKey::for_version("shader.dxil", 2, b"new");
        let fresh = loose_entry(&k3, b"VSH2 new");
        store_with(true, &cache, &k3, &fresh).unwrap();
        assert!(!cache.path_for(&k3).exists());
        assert_eq!(read_with(true, &cache.path_for(&k3), &k3), Some(fresh));
        // Missing everywhere: a miss.
        let k4 = CacheKey::for_version("shader.dxil", 2, b"none");
        assert_eq!(read_with(true, &cache.path_for(&k4), &k4), None);
    }

    #[test]
    fn should_leave_the_loose_cache_untouched_when_off() {
        let dir = Dir::new("off");
        let cache = Cache::open(&dir.0).unwrap();
        let k = CacheKey::for_version("shader.dxil", 2, b"off");
        let bytes = loose_entry(&k, b"VSH2 off");
        store_with(false, &cache, &k, &bytes).unwrap();
        assert_eq!(std::fs::read(cache.path_for(&k)).unwrap(), bytes);
        assert_eq!(read_with(false, &cache.path_for(&k), &k), Some(bytes));
        for name in [DATA_NAME, INDEX_NAME, LOCK_NAME] {
            assert!(!dir.0.join(name).exists(), "{name}");
        }
        assert!(
            !PACKS.read().unwrap().iter().any(|(d, _)| d == &dir.0),
            "no pack opened"
        );
    }
}
