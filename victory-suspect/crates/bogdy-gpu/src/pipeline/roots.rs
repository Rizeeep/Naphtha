//! The root signatures of the title's host pipelines made in the same order
//! in every run (`SUSPECT_ROOT_ORDER`, on by default).
//!
//! After larpcity/larp "More Better" `larp-gpu/src/pipeline/roots.rs`
//! (v0.7.0-experimental, 862f596; there since v0.6.2, GPL-3.0): what the
//! driver's shader cache has of a pipeline depends, by that project's
//! finding, on the root signatures alive when the pipeline is made and on
//! the order they were made in, not on the pipeline alone. The run already
//! keeps one object per root signature (`super::host::root_signature`); in
//! 1.0.0 they were made in the order the run's threads first met them,
//! which changes from run to run. Here a serialized root signature has one
//! object for the run ([`get`]), and the list of them is kept on disk in the
//! order they were first made ([`FILE`] beside the pipelines' blobs: a tag,
//! then each behind its length). A run makes the listed ones first, in that
//! order, before the first of the title's pipelines, and appends what it
//! meets new. A first run (no list) makes them as 1.0.0 did.
//!
//! Not LMB's: the list is held by opening it alone (no other process can
//! open it meanwhile) instead of a lock file, as `File::lock` is newer than
//! this workspace's Rust; a record that is not a whole serialized root
//! signature ends the list (cut there); the list starts over past [`MOST`];
//! and a second device makes the list again for itself. Nothing of a
//! pipeline's description changes: the same bytes make the same root
//! signature, only when and how many times is decided here.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12RootSignature};
use windows::core::Interface;

/// The list, beside the pipelines' blobs (`super::blobs::dir`).
const FILE: &str = "root-signatures.bin";
const TAG: &[u8; 8] = b"VICROOT1";

/// The most listed: past it the list starts over, as the root signatures
/// of builds long gone would only be made for nothing.
const MOST: usize = 4096;

struct Roots {
    /// The device they were made on (its address).
    device: usize,
    /// By serialized description.
    made: HashMap<Vec<u8>, ID3D12RootSignature>,
    /// Where the list is appended to; `None` once it could not be.
    list: Option<PathBuf>,
}

// SAFETY: D3D12 root signatures are immutable, free-threaded COM objects.
unsafe impl Send for Roots {}

static ROOTS: Mutex<Option<Roots>> = Mutex::new(None);

/// `SUSPECT_ROOT_ORDER`: on unless `0`. `0` makes each where the run meets it
/// first, as in 1.0.0.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on_from(bogdy_core::switches::var("SUSPECT_ROOT_ORDER").as_deref()))
}

fn on_from(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// The root signature of the serialized description `bytes`. With the
/// switch on, the run's one object for it: the first call (on a device)
/// makes the listed ones, in their order; one not listed is made here and
/// appended to the list. Under Wine (vkd3d-proton's cache is not the
/// driver's) or with the switch off, made as asked.
pub(super) fn get(device: &ID3D12Device, bytes: &[u8]) -> windows::core::Result<ID3D12RootSignature> {
    if !on() || crate::host::on_wine() {
        // SAFETY: a serialized root signature, whole.
        return unsafe { device.CreateRootSignature(0, bytes) };
    }
    let mut roots = ROOTS.lock().unwrap_or_else(|e| e.into_inner());
    let at = device.as_raw() as usize;
    // Another device: those of the last one are no use on it.
    if roots.as_ref().is_none_or(|r| r.device != at) {
        *roots = Some(listed(device, at));
    }
    let Some(roots) = roots.as_mut() else { unreachable!("set above") };
    if let Some(root) = roots.made.get(bytes) {
        return Ok(root.clone());
    }
    // SAFETY: a serialized root signature, whole.
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes) }?;
    roots.made.insert(bytes.to_vec(), root.clone());
    if let Some(list) = roots.list.as_deref()
        && let Err(error) = append(list, bytes)
    {
        tracing::warn!(
            %error,
            "host root signatures: the list is not written, the next run makes those of this one in another order"
        );
        roots.list = None;
    }
    Ok(root)
}

/// The listed root signatures, made on `device` in the list's order, and
/// the list cut back to its last whole one (a kill can leave half of one).
fn listed(device: &ID3D12Device, at: usize) -> Roots {
    let mut made = HashMap::new();
    let Some(dir) = super::blobs::dir() else {
        return Roots { device: at, made, list: None };
    };
    let path = dir.join(FILE);
    let (mut listed, mut refused, mut over) = (0usize, 0u32, false);
    let kept = alone(&path).and_then(|mut file| {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (list, whole) = parse(&bytes);
        over = list.len() >= MOST;
        if over {
            return cut(&mut file, 0);
        }
        listed = list.len();
        for root in list {
            // SAFETY: a whole serialized root signature (`is_root`) a run
            // wrote; the runtime checks it again and may refuse it.
            match unsafe { device.CreateRootSignature::<ID3D12RootSignature>(0, root) } {
                Ok(again) => {
                    made.insert(root.to_vec(), again);
                }
                Err(_) => refused += 1,
            }
        }
        cut(&mut file, whole)
    });
    if let Err(error) = &kept {
        tracing::warn!(
            %error,
            path = %path.display(),
            "host root signatures: the list cannot be read or written, this run makes them as it meets them"
        );
    }
    tracing::info!(
        listed,
        refused,
        started_over = over,
        "host root signatures: those of earlier runs made again, in the order they were first made (the driver's shader \
         cache has a pipeline by them; SUSPECT_ROOT_ORDER); the run keeps each and lists what it meets new"
    );
    Roots { device: at, made, list: kept.ok().map(|()| path) }
}

/// Appends `root` to the list at `path`, unless it is listed already (by
/// another run since) or the list is full.
fn append(path: &Path, root: &[u8]) -> std::io::Result<()> {
    let mut file = alone(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let (list, whole) = parse(&bytes);
    if list.len() >= MOST || list.contains(&root) {
        return Ok(());
    }
    cut(&mut file, whole)?;
    let mut record = (root.len() as u32).to_le_bytes().to_vec();
    record.extend_from_slice(root);
    file.write_all(&record)
}

/// The list's file opened for this process alone (created if missing):
/// another run reading or appending to it at the same time waits for it.
fn alone(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARING_VIOLATION: i32 = 32;
    let mut tries = 0;
    loop {
        let opened =
            std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).share_mode(0).open(path);
        match opened {
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) && tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            opened => return opened,
        }
    }
}

/// The file cut at `whole` and left at its end; a new one (`whole` 0)
/// starts with the tag.
fn cut(file: &mut std::fs::File, whole: usize) -> std::io::Result<()> {
    file.set_len(whole as u64)?;
    file.seek(SeekFrom::Start(whole as u64))?;
    if whole == 0 {
        file.write_all(TAG)?;
    }
    Ok(())
}

/// The list's root signatures, in order, and the length of the file up to
/// the last whole one. Another tag, a torn tail or a record that is not a
/// serialized root signature ends it.
fn parse(bytes: &[u8]) -> (Vec<&[u8]>, usize) {
    let Some(mut rest) = bytes.strip_prefix(TAG) else {
        return (Vec::new(), 0);
    };
    let (mut list, mut whole) = (Vec::new(), TAG.len());
    while let Some((len, after)) = rest.split_first_chunk::<4>() {
        let Some((root, after)) = after.split_at_checked(u32::from_le_bytes(*len) as usize) else {
            break;
        };
        if !is_root(root) {
            break;
        }
        list.push(root);
        whole += 4 + root.len();
        rest = after;
    }
    (list, whole)
}

/// A serialized root signature is a DXBC container: its tag, a checksum,
/// a version and its own length, which must be the record's.
fn is_root(bytes: &[u8]) -> bool {
    bytes.len() >= 32
        && bytes.starts_with(b"DXBC")
        && bytes.get(24..28).is_some_and(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize == bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record that passes for a serialized root signature: `seed` tells
    /// them apart.
    fn root(seed: u8, len: usize) -> Vec<u8> {
        let mut out = vec![seed; len.max(32)];
        out[..4].copy_from_slice(b"DXBC");
        let n = out.len() as u32;
        out[24..28].copy_from_slice(&n.to_le_bytes());
        out
    }

    fn list(roots: &[Vec<u8>]) -> Vec<u8> {
        let mut out = TAG.to_vec();
        for root in roots {
            out.extend_from_slice(&(root.len() as u32).to_le_bytes());
            out.extend_from_slice(root);
        }
        out
    }

    /// Beside the test program (in the build's folder), not in the
    /// system's temporary one.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("bogdy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_order_is_kept_unless_said_no() {
        assert!(on_from(None) && on_from(Some("1")) && on_from(Some("")));
        assert!(!on_from(Some("0")) && !on_from(Some(" Off ")));
    }

    /// What D3D12 serializes is what [`is_root`] takes: an empty root
    /// signature, and one with a constant.
    #[test]
    fn serialized_root_signatures_pass_for_whole_ones() {
        use windows::Win32::Graphics::Direct3D::ID3DBlob;
        use windows::Win32::Graphics::Direct3D12::*;
        let constants = [D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 4 },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }];
        for params in [&constants[..0], &constants[..]] {
            let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
                Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
                Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                    Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                        NumParameters: params.len() as u32,
                        pParameters: params.as_ptr(),
                        NumStaticSamplers: 0,
                        pStaticSamplers: std::ptr::null(),
                        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
                    },
                },
            };
            let mut blob: Option<ID3DBlob> = None;
            // SAFETY: the description points at a live array; the blob is
            // read before it is released.
            let bytes = unsafe {
                D3D12SerializeVersionedRootSignature(&desc, &mut blob, None).unwrap();
                let blob = blob.unwrap();
                std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
            };
            assert!(is_root(&bytes), "{} bytes", bytes.len());
            assert_eq!(parse(&list(&[bytes.clone()])).0, [bytes.as_slice()]);
        }
        let mut short = root(1, 40);
        short.pop();
        assert!(!is_root(&short) && !is_root(b"DXBC") && !is_root(&[0; 40]));
    }

    #[test]
    fn the_list_ends_at_a_torn_or_foreign_record_and_another_tag_lists_none() {
        let (a, b) = (root(1, 40), root(2, 64));
        let whole = list(&[a.clone(), b.clone()]);
        assert_eq!(parse(&whole), (vec![a.as_slice(), b.as_slice()], whole.len()));
        // Half of the last one: cut at the first.
        let torn = &whole[..whole.len() - 10];
        assert_eq!(parse(torn), (vec![a.as_slice()], TAG.len() + 4 + a.len()));
        // A whole record that is not a root signature, and what follows it.
        let foreign = list(&[a.clone(), vec![7; 40], b.clone()]);
        assert_eq!(parse(&foreign), (vec![a.as_slice()], TAG.len() + 4 + a.len()));
        assert_eq!(parse(b"VICROOT0rest"), (Vec::new(), 0));
        assert_eq!(parse(&[]), (Vec::new(), 0));
    }

    #[test]
    fn appending_keeps_each_once_in_the_order_met_and_cuts_a_torn_tail() {
        let dir = scratch("roots-append");
        let path = dir.join(FILE);
        let (a, b, c) = (root(1, 40), root(2, 48), root(3, 56));
        append(&path, &a).unwrap();
        append(&path, &b).unwrap();
        append(&path, &a).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), list(&[a.clone(), b.clone()]));
        // A kill in the middle of an append: the next one goes after `b`.
        let mut torn = list(&[a.clone(), b.clone()]);
        torn.extend_from_slice(&(c.len() as u32).to_le_bytes());
        torn.extend_from_slice(&c[..10]);
        std::fs::write(&path, &torn).unwrap();
        append(&path, &c).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), list(&[a, b, c]));
        // Another program's file of that name: started again.
        std::fs::write(&path, b"not ours").unwrap();
        let d = root(4, 32);
        append(&path, &d).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), list(&[d]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Threads (as runs would) appending at once: each listed once, the file
    /// whole.
    #[test]
    fn appends_at_once_keep_every_root_signature_once() {
        let dir = scratch("roots-race");
        let path = dir.join(FILE);
        let ours: Vec<Vec<u8>> = (0..32u8).map(|i| root(i, 32 + usize::from(i))).collect();
        std::thread::scope(|s| {
            for chunk in ours.chunks(8) {
                let path = &path;
                s.spawn(move || {
                    for r in chunk.iter().chain(chunk) {
                        append(path, r).unwrap();
                    }
                });
            }
        });
        let bytes = std::fs::read(&path).unwrap();
        let (listed, whole) = parse(&bytes);
        assert_eq!(whole, bytes.len());
        let mut listed: Vec<Vec<u8>> = listed.into_iter().map(<[u8]>::to_vec).collect();
        listed.sort();
        let mut expected = ours.clone();
        expected.sort();
        assert_eq!(listed, expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_list_takes_no_more() {
        let dir = scratch("roots-full");
        let path = dir.join(FILE);
        let full: Vec<Vec<u8>> = (0..MOST)
            .map(|i| {
                let mut r = root(0, 32);
                r[4..12].copy_from_slice(&(i as u64).to_le_bytes());
                r
            })
            .collect();
        std::fs::write(&path, list(&full)).unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        append(&path, &root(9, 40)).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
