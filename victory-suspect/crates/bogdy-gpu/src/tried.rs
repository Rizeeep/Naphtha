//! The shaders PREPARE already had this card's driver make a pipeline of, kept beside the
//! shader cache, so that the next PREPARE (a new version of the engine, other options) asks the
//! driver only for those it has not seen. Asking for all of them again was most of a
//! preparation on a Ryzen 5 5600X (25 of 33 minutes) with nothing translated anew.
//!
//! A shader goes by what the driver is given of it (its translation and what it binds), not by
//! the version that made it: a changed translator or an updated title leaves only the changed
//! ones to ask for. The record is of one card and one driver; with another it starts again.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, Once};

use bogdy_shader::emit::HostShader;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory4};
use windows::core::Interface;

const TAG: &[u8; 8] = b"VSTRIED1";
const HEAD: usize = 8 + 32;

/// What names a shader here.
pub type Key = [u8; 16];

pub struct Tried {
    before: HashSet<Key>,
    /// New ones are written as they come, so that a preparation stopped half way keeps its work.
    file: Mutex<File>,
    /// Takes what is not in the record as tried too ([`Tried::open`]).
    trust: bool,
    warn: Once,
}

impl Tried {
    /// The record at `path` for the card and driver in use; `None` where they cannot be told or
    /// the file cannot be written: then every shader is asked for, as before.
    ///
    /// `SUSPECT_PREPARE_TRUST=1` takes every shader of this run as tried, for a PC that an older
    /// version without a record prepared whole, with this same driver.
    pub fn open(path: &Path) -> Option<Self> {
        let trust = std::env::var("SUSPECT_PREPARE_TRUST").is_ok_and(|v| v.trim() == "1");
        Self::open_for(path, &machine()?, trust)
            .inspect_err(|error| tracing::warn!(%error, "prepare: no record of the shaders tried, all are asked for"))
            .ok()
    }

    /// A record of a card and driver made up, for the tests of who uses it.
    #[doc(hidden)]
    pub fn for_tests(path: &Path) -> Self {
        Self::open_for(path, &[7; 32], false).expect("a folder to write in")
    }

    fn open_for(path: &Path, machine: &[u8; 32], trust: bool) -> std::io::Result<Self> {
        let mut held = Vec::new();
        if let Ok(mut f) = File::open(path) {
            f.read_to_end(&mut held)?;
        }
        let ours = held.len() >= HEAD && held[..8] == *TAG && held[8..HEAD] == *machine;
        let before: HashSet<Key> = if ours {
            // An entry cut short by the end of a run is left out.
            held[HEAD..].chunks_exact(16).filter_map(|k| k.try_into().ok()).collect()
        } else {
            HashSet::new()
        };
        let whole = ours && (held.len() - HEAD).is_multiple_of(16);
        if !whole {
            // Another card, another driver, or an end cut short: written anew, then appended to.
            let mut bytes = [&TAG[..], &machine[..]].concat();
            bytes.extend(before.iter().flatten());
            std::fs::write(path, bytes)?;
        }
        let file = File::options().append(true).open(path)?;
        Ok(Self { before, file: Mutex::new(file), trust, warn: Once::new() })
    }

    /// How many earlier preparations left.
    pub fn len(&self) -> usize {
        self.before.len()
    }

    pub fn is_empty(&self) -> bool {
        self.before.is_empty()
    }

    /// Whether `key` need not be asked of the driver.
    pub fn knows(&self, key: &Key) -> bool {
        if self.before.contains(key) {
            return true;
        }
        if self.trust {
            self.add(key);
        }
        self.trust
    }

    /// The driver made a pipeline of it.
    pub fn add(&self, key: &Key) {
        if self.before.contains(key) {
            return;
        }
        let written = self.file.lock().unwrap_or_else(|e| e.into_inner()).write_all(key);
        if let Err(error) = written {
            self.warn.call_once(|| tracing::warn!(%error, "prepare: a shader tried is not kept, it is asked for again next time"));
        }
    }
}

/// What the driver is given of `shader`, in short.
pub fn key(shader: &HostShader) -> Key {
    let binds = HostShader { dxil: Vec::new(), ..shader.clone() };
    let mut hash = blake3::Hasher::new();
    hash.update(&(shader.dxil.len() as u64).to_le_bytes());
    hash.update(&shader.dxil);
    hash.update(format!("{binds:?}").as_bytes());
    let mut key = Key::default();
    key.copy_from_slice(&hash.finalize().as_bytes()[..16]);
    key
}

/// The card the shaders are prepared on and its driver's version.
fn machine() -> Option<[u8; 32]> {
    if crate::shader_cache::offline_warp() {
        return None;
    }
    let host = crate::host::offline_host().ok()?;
    // SAFETY: plain queries of a live device and of its adapter.
    let (desc, driver) = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(host.device.GetAdapterLuid()).ok()?;
        (adapter.GetDesc1().ok()?, adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok()?)
    };
    let mut hash = blake3::Hasher::new();
    for part in [desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision] {
        hash.update(&part.to_le_bytes());
    }
    hash.update(&driver.to_le_bytes());
    Some(*hash.finalize().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("suspect-tried-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> std::path::PathBuf {
            self.0.join("tried.bin")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn should_keep_what_was_tried_for_the_next_preparation() {
        let s = Scratch::new("keep");
        let (a, b, c) = ([1; 16], [2; 16], [3; 16]);
        let first = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        assert!(first.is_empty() && !first.knows(&a));
        first.add(&a);
        first.add(&b);
        drop(first);
        let second = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        assert!(second.len() == 2 && second.knows(&a) && second.knows(&b) && !second.knows(&c));
        second.add(&a);
        second.add(&c);
        drop(second);
        assert_eq!(Tried::open_for(&s.file(), &[7; 32], false).unwrap().len(), 3);
        assert_eq!(std::fs::metadata(s.file()).unwrap().len() as usize, HEAD + 3 * 16, "nothing is written twice");
    }

    /// A pipeline another driver made says nothing of this one's.
    #[test]
    fn should_start_again_with_another_driver() {
        let s = Scratch::new("driver");
        Tried::open_for(&s.file(), &[7; 32], false).unwrap().add(&[1; 16]);
        let other = Tried::open_for(&s.file(), &[8; 32], false).unwrap();
        assert!(other.is_empty() && !other.knows(&[1; 16]));
        other.add(&[2; 16]);
        drop(other);
        assert_eq!(Tried::open_for(&s.file(), &[8; 32], false).unwrap().len(), 1);
    }

    #[test]
    fn should_go_on_from_a_preparation_cut_short_and_from_a_damaged_file() {
        let s = Scratch::new("cut");
        let t = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        t.add(&[1; 16]);
        t.add(&[2; 16]);
        drop(t);
        let bytes = std::fs::read(s.file()).unwrap();
        std::fs::write(s.file(), &bytes[..bytes.len() - 5]).unwrap();
        let t = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        assert!(t.len() == 1 && t.knows(&[1; 16]));
        t.add(&[3; 16]);
        drop(t);
        let t = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        assert!(t.knows(&[1; 16]) && t.knows(&[3; 16]), "what follows a cut end is read back whole");
        drop(t);
        for junk in [&b""[..], b"VST", &[9; 200]] {
            std::fs::write(s.file(), junk).unwrap();
            assert!(Tried::open_for(&s.file(), &[7; 32], false).unwrap().is_empty());
        }
    }

    #[test]
    fn should_take_all_as_tried_when_told_and_keep_it() {
        let s = Scratch::new("trust");
        assert!(Tried::open_for(&s.file(), &[7; 32], true).unwrap().knows(&[1; 16]));
        let later = Tried::open_for(&s.file(), &[7; 32], false).unwrap();
        assert!(later.knows(&[1; 16]) && !later.knows(&[2; 16]));
    }

    /// The same program with other bindings is another pipeline to the driver.
    #[test]
    fn should_tell_shaders_by_what_the_driver_is_given() {
        let shader = bogdy_shader::emit::host::stub_ps();
        let code = HostShader { dxil: [&shader.dxil[..], &[0]].concat(), ..shader.clone() };
        let binds = HostShader { root_cbvs: vec![3], ..shader.clone() };
        assert_eq!(key(&shader), key(&shader.clone()));
        assert!(key(&shader) != key(&code) && key(&shader) != key(&binds));
    }
}
