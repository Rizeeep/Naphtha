//! Our own compiled shaders in place of the translator's output, chosen by
//! the title program's hash (the binding contract: `shaders/replace/README.md`).
//!
//! The folder ([`folder`]) is `BOGDY_SHADER_REPLACE=<folder>` when that is
//! set, else the first that exists of `shader-replace` in the executable's
//! folder (a distribution's layout) and `..\..\shader-replace` from it (the
//! build tree: the executable is `target\<target>\<profile>\bogdy.exe`,
//! and the build compiles the replacements into `target\shader-replace`).
//! `bogdy run` and `translate` stop at their start, with the folders
//! they looked for, when none is found or it cannot be read ([`open`]):
//! the programs the layer runs are those with their replacements.
//!
//! The folder holds `<hash>.<stage>.dxil`: the 16 hex digits the layer
//! prints for a program, and `vertex`, `pixel`, `compute` or `mesh`. Only
//! the code is replaced: the translation still runs (or comes from the
//! shader cache, which therefore never holds a replacement) and its
//! [`HostShader`] is kept, its `dxil` swapped for the file's bytes. So a
//! replacement binds a subset of what the translation binds; that is
//! checked against the container's `PSV0` at the program's first use.
//!
//! The folder is read once per process, at [`open`]; every file is checked
//! then and a file that is not a usable container is refused with one
//! line. A refused file, or a replacement whose bindings the host does not
//! declare, leaves the translation in place.
//!
//! Beside a container, `<hash>.<stage>.views` declares the structure views
//! the replacement traces with ray queries ([`View`]): what the translation
//! of a program in `sites::TABLE` declares when its walk is substituted, for
//! a program whose walk is not. [`apply`] adds them to the translation's
//! interface. A view declared with `positions` also has its top level's
//! instance array and the pool of the triangles' positions (`crate::rt`) and
//! the counters (`u252`) bound, for the replacement's position reads. A
//! `heap` line says the replacement also traces structures it picks from the
//! view heap by index, which the layer shows in their slots (`crate::rt`
//! "heap slots").
//!
//! A program that does not translate has no interface to take. Its
//! replacement comes with `<hash>.<stage>.interface` ([`Interface`]): the
//! interface is made from the console's layout and that file
//! ([`without_translation`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use bogdy_shader::emit::sites::{RTAS_VIEWS, SLOT_RT_COUNTS, SLOT_RTAS, USER_RTAS, is_rtas_slot};
use bogdy_shader::emit::{
    HostShader, ROOT_CBV_SPACE, SAMPLER_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, StaticSampler, USER_DATA_SPACE,
    USER_GROUP_BASE, UserData,
};
use bogdy_shader::{Container, DxilProgram, FourCC, HwStage, NativeProgram, ResourceType, RootType, ShaderKind};

/// The stages a replacement can be for, as the layer names them.
const STAGES: [(&str, ShaderKind); 4] = [
    ("vertex", ShaderKind::Vertex),
    ("pixel", ShaderKind::Pixel),
    ("compute", ShaderKind::Compute),
    ("mesh", ShaderKind::Mesh),
];

/// The layer's name of a translated program's stage.
pub fn stage_name(stage: HwStage) -> Option<&'static str> {
    match stage {
        HwStage::Vs => Some("vertex"),
        HwStage::Ps => Some("pixel"),
        HwStage::Cs => Some("compute"),
        HwStage::Ms => Some("mesh"),
        _ => None,
    }
}

/// A resource bound by register, as `PSV0` lists it.
#[derive(Debug, Clone, Copy)]
struct Binding {
    /// PSV resource type: 1 sampler, 2 CBV, 3 to 5 SRV (typed, raw,
    /// structured), 6 to 9 UAV (the same, and structured with a counter).
    kind: u32,
    space: u32,
    lower: u32,
    upper: u32,
    /// Whether the resource is a `RaytracingAccelerationStructure` (DXIL
    /// resource kind 16, in the records of `PSV0` version 1 and later; a raw
    /// SRV by its type).
    structure: bool,
}

/// DXIL's resource kind of a `RaytracingAccelerationStructure`.
const KIND_STRUCTURE: u32 = 16;

/// A structure view a replacement declares: the host top level bound at
/// `t<SLOT_RTAS + k> space1` is the one the title's view names that begins
/// at dword `dword` of the descriptor table at root parameter `slot`, as the
/// translation of a substituted walk declares it (`emit::sites`: root SRV
/// `SLOT_RTAS + k` and a user-data dword of kind `USER_RTAS + k` naming the
/// table and dword, which the shader does not read).
///
/// With `positions` (the word after the dword): also the root UAVs
/// `u<SLOT_INSTANCES + k> space1`, the instance array of that top level,
/// `u<SLOT_POOL> space1`, the pool of the bottom levels' copies of their
/// triangles' positions, and `u<SLOT_RT_COUNTS> space1`, the counters the
/// replacement adds to (`crate::rt::POSITION_COUNTS_AT`), all read only but
/// the counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    k: u8,
    slot: u8,
    dword: u32,
    positions: bool,
}

impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (class, what) = match self.kind {
            4 if self.structure => ('t', "ray-tracing structure"),
            1 => ('s', "sampler"),
            2 => ('b', "constant buffer"),
            3 => ('t', "typed SRV"),
            4 => ('t', "raw SRV"),
            5 => ('t', "structured SRV"),
            6 => ('u', "typed UAV"),
            7 => ('u', "raw UAV"),
            8 => ('u', "structured UAV"),
            9 => ('u', "structured UAV with a counter"),
            _ => ('?', "resource of unknown type"),
        };
        write!(f, "{what} {class}{}", self.lower)?;
        if self.upper != self.lower {
            write!(f, "..{}", self.upper)?;
        }
        write!(f, " space{}", self.space)
    }
}

/// A replacement filename's 16 lowercase hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ReplacementHash(u64);

impl ReplacementHash {
    fn parse(hash: &str) -> Option<Self> {
        if hash.len() != 16 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        u64::from_str_radix(hash, 16).ok().map(Self)
    }
}

impl std::fmt::Display for ReplacementHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

type ReplacementKey = (ReplacementHash, &'static str);

/// A usable file of the folder.
struct File {
    path: PathBuf,
    /// The container, its digest set if the file's did not match.
    bytes: Vec<u8>,
    /// Whether the file's digest was wrong (zero: compiled without
    /// validation) and was set.
    digest_set: bool,
    bindings: Vec<Binding>,
    /// The structure views its `.views` file declares (none without one).
    views: Vec<View>,
    /// Its `.views` file has a `heap` line: it picks structures from the view heap.
    heap: bool,
    /// Its `.interface` file, for a program that does not translate.
    interface: Option<Interface>,
}

// #585 (KleynArt): compiling the old flat tiled-shadow shader can exhaust
// system memory on Blackwell with the 616-620 Windows drivers (#552, #576).
const SHADOW: ReplacementKey = (ReplacementHash(0x191e_caed_66ee_a3b1), "compute");

// iws322112 via lucasreis1 (bogdy-rdna #51) and m0rsec (BOGDY #1192,
// RX 7900 GRE on RADV). The portable CS_FormulaOperation uses the
// null slot and shared constant-buffer view from view_heap_layout.hlsli.
const FACE_RIG: ReplacementKey = (ReplacementHash(0x0aa7_9340_9479_4dbf), "compute");

fn face_rig_supported(amd: bool, wine: bool, wave: u32, null: u32, heap_view: u32) -> bool {
    amd && wine && wave == 64 && null == 999_999 && heap_view == 606_783
}

// #939 (ly05010419, upstream #5603): only bypass the Blackwell workaround
// #939 (ly05010419, upstream #5603): only bypass the Blackwell workaround
// for the known structured -O3 build (DXC 1.8.2502.11, cs_6_6, -Qstrip_reflect).
// load() validates the container and recalculates this digest. Older packs,
// custom replacements and other compiler outputs keep the guarded path.
const STRUCTURED_SHADOW: [u8; 16] = [
    0x81, 0xe6, 0xd9, 0xbc, 0xb4, 0xe0, 0x88, 0x58, 0x03, 0xea, 0x12, 0x92, 0xe8, 0x74, 0x84, 0xa3,
];

fn structured_shadow(bytes: &[u8]) -> bool {
    bytes.len() == 40_636 && bytes[4..20] == STRUCTURED_SHADOW
}

/// Called with the selected DXGI adapter, before preparation or gameplay workers start.
pub(crate) fn needs_shadow_od(vendor: u32, wine: bool, name: &str, umd: impl FnOnce() -> Option<u64>) -> bool {
    if vendor != 0x10de || wine {
        return false;
    }
    let name = name.to_ascii_uppercase();
    let mut words = name.split_ascii_whitespace();
    let blackwell = words.clone().any(|word| word == "BLACKWELL")
        || (!words.clone().any(|word| matches!(word, "ADA" | "QUADRO"))
            && words.any(|word| word == "RTX")
            && words.next().is_some_and(|model| {
                let digits = model.strip_suffix("TI").or_else(|| model.strip_suffix('D')).unwrap_or(model);
                matches!(digits.as_bytes(), [b'5', b'0', b'1'..=b'9', b'0'..=b'9'])
            }));
    if !blackwell {
        return false;
    }
    // DXGI 32.0.16.1692 corresponds to NVIDIA 616.92.
    umd().is_some_and(|version| {
        let build = ((version >> 16) & 0xffff) as u32;
        let revision = (version & 0xffff) as u32;
        revision < 10_000 && (61600..62100).contains(&((build % 10) * 10_000 + revision))
    })
}

struct Replacements {
    files: HashMap<ReplacementKey, File>,
    // The folder opens before adapter selection. Only the affected host reads this file.
    shadow_od: OnceLock<Option<File>>,
}

/// The usable files of the folder, or why the folder was not read.
static FOLDER: OnceLock<Result<Replacements, String>> = OnceLock::new();

/// Programs replaced; files refused (when the folder was read, or at a
/// program's first use); files whose program does not translate.
static REPLACED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static UNTRANSLATED: AtomicU64 = AtomicU64::new(0);
/// Programs replaced without a translation (an interface from the layout and the file).
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// The programs whose replacement in use picks structures from the view heap, by hash.
static HEAP: std::sync::Mutex<Vec<ReplacementHash>> = std::sync::Mutex::new(Vec::new());

/// What `<hash>.<stage>.interface` declares, one per line (`#` begins a comment):
/// - `user <index> group-base`: user-data dword `index` is the number of the first thread
///   group in x (`USER_GROUP_BASE`), which a dispatch in parts sets;
/// - `strides`: the root SRV `t<SLOT_STRIDES> space1`, the stride table of the view heap's
///   buffer views, which also has those views made ready for the dispatch;
/// - `sampler <n> <w0> <w1> <w2> <w3> [compare]`: the immediate sampler `s<n> space0`, the
///   console's four sampler words in hex (a comparison sampler with `compare`), `n` from 0
///   without gaps.
///
/// The rest of the interface is the console layout's (see [`without_translation`]).
#[derive(Debug, Clone, Default)]
struct Interface {
    group_base: Option<u32>,
    strides: bool,
    samplers: Vec<([u32; 4], bool)>,
}

/// The usable file for program `hash` of `stage`.
fn file(hash: &str, stage: &str) -> Option<&'static File> {
    let stage = STAGES.iter().find(|s| s.0 == stage)?.0;
    let key = (ReplacementHash::parse(hash)?, stage);
    files().active(key, crate::host::shadow_od())
}

/// Reads the folder, once. Called at the start of `bogdy run` and
/// `translate`, before any program is translated; each stops on the error,
/// which names the folders looked for.
pub fn open() -> Result<(), String> {
    FOLDER.get_or_init(|| folder().and_then(|dir| read(&dir))).as_ref().map(|_| ()).map_err(Clone::clone)
}

/// The usable files, read by [`open`] at the start.
fn files() -> &'static Replacements {
    FOLDER.get().and_then(|f| f.as_ref().ok()).expect("shader_replace::open succeeded at the start")
}

/// A deterministic digest of every active shader replacement (bytes, `.views`,
/// and `.interface`), for the pipeline warm manifest (`pipeline::manifest`).
pub(crate) fn identity() -> [u8; 32] {
    match FOLDER.get() {
        Some(Ok(files)) => files.identity(crate::host::shadow_od()),
        _ => *blake3::hash(b"no shader replacements").as_bytes(),
    }
}

impl Replacements {
    fn needs_sidecar(&self, key: ReplacementKey, guarded: bool) -> bool {
        key == SHADOW && guarded && self.files.get(&key).is_some_and(|base| !structured_shadow(&base.bytes))
    }

    /// All lookups (including untranslated programs) and the warm manifest
    /// must agree. A missing or refused sidecar never falls back to -O3.
    fn active(&self, key: ReplacementKey, use_od: bool) -> Option<&File> {
        let base = self.files.get(&key)?;
        if key == FACE_RIG && !face_rig_supported(
            bogdy_shader::emit::host_is_amd(),
            crate::host::on_wine(),
            bogdy_shader::emit::host_max_wave(),
            bogdy_shader::emit::view_heap_limit(),
            bogdy_shader::emit::heap_view_slot(),
        ) {
            return None;
        }
        if !self.needs_sidecar(key, use_od) {
            return Some(base);
        }
        self.shadow_od
            .get_or_init(|| {
                let path = base.path.parent()?.join("nvidia-od").join(base.path.file_name()?);
                match load(&path) {
                    Ok((_, mut od)) if od.bytes != base.bytes => {
                        od.views.clone_from(&base.views);
                        od.interface.clone_from(&base.interface);
                        od.heap = base.heap;
                        tracing::info!(file = %path.display(), "Blackwell 616-620: using -Od shadow replacement");
                        Some(od)
                    }
                    result => {
                        let why = result.err().unwrap_or_else(|| "identical to the optimized shader".to_owned());
                        tracing::warn!(file = %path.display(), %why, "Blackwell 616-620: skipping shadow replacement");
                        None
                    }
                }
            })
            .as_ref()
    }

    fn identity(&self, use_od: bool) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        // A replacement for another adapter must not change even the file
        // count. A missing required sidecar still needs its refusal marker.
        let mut selected = Vec::with_capacity(self.files.len());
        for &key in self.files.keys() {
            let file = self.active(key, use_od);
            let guarded = self.needs_sidecar(key, use_od);
            if file.is_some() || guarded {
                selected.push((key, file, guarded));
            }
        }
        selected.sort_unstable_by_key(|(key, _, _)| (key.0.0, key.1));
        hash.update(&(selected.len() as u64).to_le_bytes());
        for (key, file, guarded) in selected {
            if guarded {
                hash.update(b"nvidia-od");
                hash.update(&[u8::from(file.is_some())]);
            }
            let Some(file) = file else { continue };
            hash.update(&key.0.0.to_le_bytes());
            hash.update(&(key.1.len() as u64).to_le_bytes());
            hash.update(key.1.as_bytes());
            hash.update(&(file.bytes.len() as u64).to_le_bytes());
            hash.update(&file.bytes);
            hash.update(&[u8::from(file.heap)]);
            hash.update(&(file.views.len() as u64).to_le_bytes());
            for v in &file.views {
                hash.update(&v.slot.to_le_bytes());
                hash.update(&v.dword.to_le_bytes());
                hash.update(&[u8::from(v.positions)]);
            }
            match &file.interface {
                Some(iface) => {
                    hash.update(&[1]);
                    hash.update(&[u8::from(iface.group_base.is_some())]);
                    hash.update(&iface.group_base.unwrap_or(0).to_le_bytes());
                    hash.update(&[u8::from(iface.strides)]);
                    hash.update(&(iface.samplers.len() as u64).to_le_bytes());
                    for (words, cmp) in &iface.samplers {
                        for w in words {
                            hash.update(&w.to_le_bytes());
                        }
                        hash.update(&[u8::from(*cmp)]);
                    }
                }
                None => {
                    hash.update(&[0]);
                }
            }
        }
        *hash.finalize().as_bytes()
    }
}

/// The replacements' folder: `BOGDY_SHADER_REPLACE` when set, else the
/// first that exists of `<executable's folder>\shader-replace` and
/// `<executable's folder>\..\..\shader-replace`.
fn folder() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("BOGDY_SHADER_REPLACE") {
        return Ok(PathBuf::from(dir));
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("no replacement shaders: the executable's folder is not known ({e})"))?;
    let at = exe.parent().unwrap_or(Path::new("."));
    // The adapter picker is available before device creation, including offline preparation.
    let set = if crate::vendor::card_vendor() == Some(crate::vendor::AMD) { "shader-replace-amd" } else { "shader-replace" };
    let looked: Vec<PathBuf> =
        [Some(at), at.parent().and_then(Path::parent)].into_iter().flatten().map(|d| d.join(set)).collect();
    looked.iter().find(|d| d.is_dir()).cloned().ok_or_else(|| {
        let looked: Vec<String> = looked.iter().map(|d| d.display().to_string()).collect();
        format!(
            "no replacement shaders: none of these folders exists: {} (BOGDY_SHADER_REPLACE=<folder> names another)",
            looked.join(", ")
        )
    })
}

include!("retired_shaders.rs");

/// Whether `name` (`<hash>.<stage>.<extension>`) belongs to a retired replacement.
fn retired(name: &str) -> bool {
    RETIRED.iter().any(|r| name.strip_prefix(r).is_some_and(|rest| rest.starts_with('.')))
}

fn read(dir: &Path) -> Result<Replacements, String> {
    let folders = wanted_variants(
        bogdy_core::switches::var("BOGDY_RT_CAND_CAP").as_deref(),
        bogdy_core::switches::var("BOGDY_SHADOW_TILE_MERGE").as_deref(),
        bogdy_core::switches::var("BOGDY_RT_HIT_GUARD").as_deref(),
    );
    read_with(dir, &folders)
}

/// [`read`] with the switched forms of `folders`, in order.
fn read_with(dir: &Path, folders: &[&str]) -> Result<Replacements, String> {
    let mut files = HashMap::new();
    let mut refused = 0u64;
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("the replacement shaders' folder {} cannot be read: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let (declarations, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "views"));
    let (interfaces, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "interface"));
    for path in paths {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| retired(n)) {
            tracing::info!(file = %path.display(), "shader replacement {name} is retired; the translation is used");
            continue;
        }
        match load(&path) {
            Ok((key, file)) => {
                files.insert(key, file);
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
            }
        }
    }
    for path in declarations {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".views").ok_or_else(|| {
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.views".to_owned()
        });
        let declared = declared.and_then(|(hash, stage, _)| {
            let key = (hash, stage);
            if !files.contains_key(&key) {
                return Err(format!(
                    "a declaration of structure views with no usable {}.{}.dxil beside it",
                    key.0, key.1
                ));
            }
            let views = views(&path);
            match views {
                Ok((views, heap)) => {
                    let file = files.get_mut(&key).expect("checked above");
                    file.views = views;
                    file.heap = heap;
                    Ok(())
                }
                Err(why) => {
                    // The container was written to trace these views: without them it is not used.
                    let name = files.remove(&key).map(|f| f.path.display().to_string()).unwrap_or_default();
                    Err(format!("{why}; the replacement {name} beside it is not used"))
                }
            }
        });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
        }
    }
    for path in interfaces {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".interface")
            .ok_or_else(|| "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.interface".to_owned())
            .and_then(|(hash, stage, _)| {
                let key = (hash, stage);
                if !files.contains_key(&key) {
                    return Err(format!("an interface with no usable {}.{}.dxil beside it", key.0, key.1));
                }
                let interface = read_interface(&path)?;
                files.get_mut(&key).expect("checked above").interface = Some(interface);
                Ok(())
            });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement interface refused: {why}");
        }
    }
    for &folder in folders {
        let (swapped, refused_here) = swap_in_variant(dir, folder, &mut files);
        refused += refused_here;
        tracing::info!(
            folder = %dir.join(folder).display(),
            swapped,
            "shader replacements: the switched form of some programs is used instead of the usual one ({folder})"
        );
    }
    // Before the depth reject: a program both name takes the form that does not hang.
    let whole = wanted_lod_whole(
        bogdy_core::switches::var("BOGDY_RDNA3_LOD_WHOLE").as_deref(),
        crate::vendor::card().is_some_and(|c| c.vendor == crate::vendor::AMD),
        crate::vendor::card().is_some_and(|c| {
            c.vendor == crate::vendor::AMD && crate::pipeline::rdna3_device(c.device) && !crate::host::on_wine()
        }),
    );
    if whole != LodWhole::None {
        let (added, refused_here) = add_from_folder(dir, "lod-whole", &mut files, |hash| whole.takes(hash));
        refused += refused_here;
        // A program with a file of the player's own in the usual folder is not missing: that file is used.
        let missing = whole.missing(|hash| files.contains_key(&(ReplacementHash(hash), "pixel")));
        if added > 0 {
            tracing::info!(
                folder = %dir.join("lod-whole").display(),
                added,
                wanted = whole.wanted().count(),
                "shader replacements: LOD crossfade programs without rejection are used (BOGDY_RDNA3_LOD_WHOLE; #490)"
            );
        }
        if !missing.is_empty() {
            tracing::warn!(
                folder = %dir.join("lod-whole").display(),
                missing = %missing.join(", "),
                "shader replacements: these LOD crossfade programs without rejection are missing or refused \
                 (BOGDY_RDNA3_LOD_WHOLE); those keep rejecting pixels and can hang an RX 7000 card"
            );
        }
    }
    if let Some(folder) = wanted_added_set(bogdy_core::switches::var("BOGDY_LOD_DEPTH_REJECT").as_deref()) {
        let (added, refused_here) = add_from_folder(dir, folder, &mut files, |_| true);
        refused += refused_here;
        tracing::info!(
            folder = %dir.join(folder).display(),
            added,
            "shader replacements: programs a switch adds are used ({folder})"
        );
    }
    REFUSED.fetch_add(refused, Relaxed);
    tracing::info!(
        folder = %dir.display(),
        usable = files.len(),
        with_structure_views = files.values().filter(|f| !f.views.is_empty()).count(),
        with_interface = files.values().filter(|f| f.interface.is_some()).count(),
        refused,
        "shader replacements: folder read"
    );
    Ok(Replacements { files, shadow_od: OnceLock::new() })
}

/// VIctory Bogdy, AMD set only (`apps/bogdy/build.rs` `AMD_VARIANTS` compiles the folders): the folders of
/// switched forms to read, in order, for the values of `BOGDY_RT_CAND_CAP` and `BOGDY_SHADOW_TILE_MERGE`.
///
/// - `BOGDY_RT_CAND_CAP=0` (`off`): `rt-uncapped`, the ray query loops of the RT replacements without the
///   stop after 4095 candidates (V2.3 in 20 programs, 3.1 Deluxe in every one that traces; without it only the
///   console's own 65534, or nothing, ended a walk). On by default.
/// - `BOGDY_SHADOW_TILE_MERGE=1`: `shadow-merge`, the local shadow tile pass (CS_TraceShadowRays_Full) deciding
///   from both Wave32 halves of its 8x8 tile. Off by default.
///
/// - V2.8, `BOGDY_RT_HIT_GUARD` (on by default since 3.1 Deluxe, `0`/`off` turns it off): `hit-guard`, thirteen RT replacements reading a committed hit's
///   instance, geometry, primitive, front face and barycentrics only behind the test that there is one (DXR leaves
///   them undefined without a hit; on an RX 9070 XT 14 of 100 world loads lost the device with the unguarded
///   reads, none of 100 guarded: vodka-rdna 14e5066 for twelve, skuza-oss/vodka d6710c4 for 02737aba304c298a,
///   both after skuza-oss/vodka#3699). With `BOGDY_RT_CAND_CAP=0` as
///   well, `rt-uncapped-hit-guard` after them (both forms in one). The other programs that trace had these reads
///   behind the test already. The picture is the same: a miss's values were never used. With every ray a miss
///   (host ray tracing off) all of them read undefined data. That this is why 3592426e3e9142d8 hung there (#342, #452)
///   is a deduction, not reproduced here; V2.7 had the same unguarded reads, so they alone do not explain the hangs
///   that came with V3.x (missions, the bunker, the petrol station).
///
/// A folder the set does not have (another card's set, an older package) changes nothing. Later folders win.
fn wanted_variants(cap: Option<&str>, merge: Option<&str>, guard: Option<&str>) -> Vec<&'static str> {
    let mut folders = Vec::new();
    let uncapped = cap.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off"));
    let guarded = !guard.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
    if uncapped {
        folders.push("rt-uncapped");
    }
    if guarded {
        folders.push("hit-guard");
        if uncapped {
            folders.push("rt-uncapped-hit-guard");
        }
    }
    if merge.is_some_and(|v| v.trim() == "1") {
        folders.push("shadow-merge");
    }
    folders
}

/// V3.1, AMD set only (`apps/bogdy/build.rs` `AMD_ADDED_SETS`): the folder of programs a switch adds to the set.
/// `BOGDY_LOD_DEPTH_REJECT=1` (`on`): `lod-depth`, the 13 LOD crossfade pixel programs of PR #403 (DominickDuh,
/// #303) that drop the dither's pixels by a depth reject instead of `discard` (RX 7000 hangs in these draws).
/// Off by default: without the switch the translator's programs run, as in V3.0.
fn wanted_added_set(lod_depth: Option<&str>) -> Option<&'static str> {
    lod_depth.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on")).then_some("lod-depth")
}

/// The LOD crossfade pixel programs at whose draws RX 7000 cards hang (DEVICE_HUNG; the mesh program of the pair
/// beside each): #490, #303, #421. The hang needs a pixel program that rejects pixels, however it does it
/// (`discard`, `SV_Coverage = 0`, less often `SV_Depth = 0`); without any rejection none was seen. The fifth pair of
/// #490, d42a2d8a9d2c954a (cables), is not here: with its conservative raster off it keeps its fade
/// (`BOGDY_MESH_CONSERVATIVE`, `pipeline/host.rs`).
const RDNA3_HANGS: [u64; 4] = [
    0x271a_87c5_4ac6_48a5, // 8f690b0f5dbbce02: trees, log piles
    0x6590_393e_d93f_f071, // 9bfc2a16c35cb95b: water, diving
    0xa565_0efa_ef27_41c6, // 4e12d1e7c112dfc2: mooring ropes, a carpet (its cutout goes as well)
    0xb564_0b10_7548_3a54, // 7f7b42a21c8e68e3: world materials
];

/// The other nine programs of the folder: the same dither, named by the community in #303 as affected too. By
/// default they keep their rejection on every card (`BOGDY_RDNA3_LOD_WHOLE=all` takes them), so a hang at one of
/// them stays possible; ef111e39488b7561 was in flight at one (PR #403).
const RDNA3_DITHER_KEPT: [u64; 9] = [
    0x04c0_3f1f_bca6_e95a,
    0x1b76_a385_9a22_8436,
    0x2631_9e68_357c_ef57,
    0x3562_5827_a266_650a,
    0x7941_98ca_2f7c_9b67,
    0x8906_9e13_1eab_ee03,
    0xb8df_1385_9358_8098,
    0xd5bd_4e47_430e_3b15,
    0xef11_1e39_488b_7561,
];

/// The programs of `lod-whole` in use ([`wanted_lod_whole`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LodWhole {
    None,
    /// Those of [`RDNA3_HANGS`].
    Named,
    /// The 13 of the folder.
    All,
}

impl LodWhole {
    fn takes(self, hash: u64) -> bool {
        match self {
            LodWhole::None => false,
            LodWhole::Named => RDNA3_HANGS.contains(&hash),
            LodWhole::All => true,
        }
    }

    /// The programs that must have a file.
    fn wanted(self) -> impl Iterator<Item = u64> {
        RDNA3_HANGS.into_iter().chain(RDNA3_DITHER_KEPT).filter(move |hash| self.takes(*hash))
    }

    /// Those of [`LodWhole::wanted`] that `has` no file, by the name the log gives a program.
    fn missing(self, has: impl Fn(u64) -> bool) -> Vec<String> {
        self.wanted().filter(|hash| !has(*hash)).map(|hash| ReplacementHash(hash).to_string()).collect()
    }
}

/// V3.1 Deluxe, AMD set only (`apps/bogdy/build.rs` `AMD_ADDED_FORMS`), `BOGDY_RDNA3_LOD_WHOLE`: which LOD
/// crossfade pixel programs run in the form that rejects no pixel. Unset or `auto`: those of [`RDNA3_HANGS`] on an
/// RX 7000 card under Windows (`rdna3`), none on any other card, which keeps the title's programs. `0`/`off`:
/// none. `1`/`on`: those of [`RDNA3_HANGS`] on any AMD card (to look at the picture). `all`: the 13 programs that
/// share the dither, on any AMD card. Cost where used:
/// - these objects do not fade between detail levels: they change at once, and where the title draws both levels
///   during the crossfade both are whole and overlap, which may flicker;
/// - a5650efaef2741c6's cutout holes are filled;
/// - a replaced pixel program has no quad mask variant (`pipeline.rs`, `quad_translated`), so its draws with a quad
///   sample mask are drawn whole: very thin distant detail may look slightly thicker (as with PR #403).
fn wanted_lod_whole(asked: Option<&str>, amd: bool, rdna3: bool) -> LodWhole {
    if !amd {
        return LodWhole::None;
    }
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off") => LodWhole::None,
        Some("1" | "on") => LodWhole::Named,
        Some("all") => LodWhole::All,
        _ if rdna3 => LodWhole::Named,
        _ => LodWhole::None,
    }
}

/// The programs of `dir\<folder>` whose hash `takes` accepts join the set; one the set already has keeps the usual
/// form (a switch that adds programs never replaces a usual replacement). (How many were added, and how many were
/// refused.)
fn add_from_folder(
    dir: &Path,
    folder: &str,
    files: &mut HashMap<ReplacementKey, File>,
    takes: impl Fn(u64) -> bool,
) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(dir.join(folder)) else {
        return (0, 0);
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let (mut added, mut refused) = (0, 0);
    for path in paths {
        match load(&path) {
            Ok((key, form)) => {
                if !takes(key.0.0) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = files.entry(key) {
                    slot.insert(form);
                    added += 1;
                }
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "shader replacement refused: {why}; not added");
            }
        }
    }
    (added, refused)
}

/// The programs of `dir\<folder>` take the place of the same programs read from `dir`, with the structure
/// views, heap line and interface of the usual ones. (How many, and how many were refused.)
fn swap_in_variant(dir: &Path, folder: &str, files: &mut HashMap<ReplacementKey, File>) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(dir.join(folder)) else {
        return (0, 0);
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let (mut swapped, mut refused) = (0, 0);
    for path in paths {
        match load(&path) {
            Ok((key, mut form)) => {
                let Some(usual) = files.get_mut(&key) else { continue };
                form.views.clone_from(&usual.views);
                form.interface.clone_from(&usual.interface);
                form.heap = usual.heap;
                *usual = form;
                swapped += 1;
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the usual form is used");
            }
        }
    }
    (swapped, refused)
}

/// The (hash, stage name, stage) a file of the folder is for, by its name:
/// `<16 lower-case hex digits>.<stage><suffix>`.
fn key(name: &str, suffix: &str) -> Option<(ReplacementHash, &'static str, ShaderKind)> {
    let (hash, stage) = name.strip_suffix(suffix)?.split_once('.')?;
    let hash = ReplacementHash::parse(hash)?;
    STAGES.iter().find(|s| s.0 == stage).map(|s| (hash, s.0, s.1))
}

/// The structure views a `.views` file declares: one per line, `<k> <root
/// parameter> <dword>` (decimal; `#` begins a comment), `k` below
/// `RTAS_VIEWS` and each at most once, the dword a multiple of 8 (a view
/// descriptor is 32 bytes), optionally followed by the word `positions`
/// ([`View`]); and a line `heap` for a replacement that also picks
/// structures from the view heap. Whether it has that line.
fn views(path: &Path) -> Result<(Vec<View>, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut views: Vec<View> = Vec::new();
    let mut heap = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line == "heap" {
            heap = true;
            continue;
        }
        let bad =
            |what: &str| format!("line {}: {what} (a line is `<k> <root parameter> <dword>` [positions])", n + 1);
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let positions = words.len() == 4 && words[3] == "positions";
        if positions {
            words.pop();
        }
        let words: Vec<u32> = words
            .into_iter()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| bad("not three decimal numbers"))?;
        let &[k, slot, dword] = words.as_slice() else {
            return Err(bad("not three numbers"));
        };
        if k >= u32::from(RTAS_VIEWS) {
            return Err(bad(&format!("structure view {k}: there are {RTAS_VIEWS} (t{SLOT_RTAS}..)")));
        }
        let slot = u8::try_from(slot).map_err(|_| bad(&format!("root parameter {slot}")))?;
        if dword % 8 != 0 {
            return Err(bad(&format!("dword {dword} is not the start of a descriptor (a multiple of 8)")));
        }
        if views.iter().any(|v| u32::from(v.k) == k) {
            return Err(bad(&format!("structure view {k} declared twice")));
        }
        views.push(View { k: k as u8, slot, dword, positions });
    }
    if views.is_empty() {
        return Err("it declares no structure view".to_owned());
    }
    Ok((views, heap))
}

/// What an `.interface` file declares ([`Interface`]).
fn read_interface(path: &Path) -> Result<Interface, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut f = Interface::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}", n + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["user", index, "group-base"] => {
                let index = index.parse().map_err(|_| bad("not a decimal user-data dword"))?;
                if f.group_base.replace(index).is_some() {
                    return Err(bad("the group base declared twice"));
                }
            }
            ["strides"] => f.strides = true,
            ["sampler", at, w @ ..] if (4..=5).contains(&w.len()) => {
                let at: usize = at.parse().map_err(|_| bad("not a decimal sampler number"))?;
                if at != f.samplers.len() {
                    return Err(bad(&format!("sampler {at} where s{} comes next", f.samplers.len())));
                }
                let compare = match w.get(4) {
                    None => false,
                    Some(&"compare") => true,
                    Some(_) => return Err(bad("the word after the sampler's four is not `compare`")),
                };
                let mut words = [0u32; 4];
                for (k, word) in w[..4].iter().enumerate() {
                    words[k] = u32::from_str_radix(word.trim_start_matches("0x"), 16)
                        .map_err(|_| bad("a sampler word that is not hex"))?;
                }
                f.samplers.push((words, compare));
            }
            _ => {
                return Err(bad(
                    "not `user <index> group-base`, `strides` or `sampler <n> <four hex words> [compare]`",
                ));
            }
        }
    }
    Ok(f)
}

/// A file of the folder: its key (hash, stage) and contents, or why it is
/// refused.
fn load(path: &Path) -> Result<(ReplacementKey, File), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let Some((hash, stage, kind)) = key(name, ".dxil") else {
        return Err(
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.dxil (or .views, a declaration)".to_owned()
        );
    };
    let mut bytes = std::fs::read(path).map_err(|e| format!("unreadable: {e}"))?;
    let c = Container::parse(&bytes).map_err(|e| format!("its container does not parse ({e})"))?;
    if c.size != bytes.len() {
        return Err(format!("{} bytes, its container {}", bytes.len(), c.size));
    }
    let part = c.part(FourCC::DXIL).ok_or("a container without a DXIL part")?;
    let program = DxilProgram::parse(part.data).map_err(|e| format!("its DXIL part does not parse: {e}"))?;
    if program.kind != kind {
        return Err(format!("a {:?} program, named {stage}", program.kind));
    }
    if c.part(FourCC::RTS0).is_some() {
        return Err("it has a root signature of its own (RTS0); the host's is made from the translation".to_owned());
    }
    let bindings = bindings(&c)?;
    let digest = bogdy_shader::emit::container_digest(&bytes);
    let digest_set = bytes[4..20] != digest;
    if digest_set {
        bytes[4..20].copy_from_slice(&digest);
    }
    let file = File {
        path: path.to_owned(),
        bytes,
        digest_set,
        bindings,
        views: Vec::new(),
        heap: false,
        interface: None,
    };
    Ok(((hash, stage), file))
}

/// The resources a container binds by register (`PSV0`: the runtime
/// info's size and the info, the resource count, the record size, the
/// records, each starting type, space, lower and upper register, from
/// version 1 (24-byte records) then the resource kind and flags).
fn bindings(c: &Container) -> Result<Vec<Binding>, String> {
    let psv = c.part(FourCC::PSV0).ok_or("no PSV0 part: its bindings cannot be checked")?.data;
    let word = |at: usize| {
        psv.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
            .ok_or_else(|| "a PSV0 part cut short".to_owned())
    };
    let info = word(0)? as usize;
    let count = word(4 + info)? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let stride = word(8 + info)? as usize;
    if stride < 16 {
        return Err(format!("PSV0 resource records of {stride} bytes"));
    }
    (0..count)
        .map(|i| {
            let at = 12 + info + i * stride;
            Ok(Binding {
                kind: word(at)?,
                space: word(at + 4)?,
                lower: word(at + 8)?,
                upper: word(at + 12)?,
                structure: stride >= 24 && word(at + 16)? == KIND_STRUCTURE,
            })
        })
        .collect()
}

/// Whether the host's root signature declares register `register` of
/// binding `b`'s kind for a stage translated as `host`
/// (`pipeline::host::HostPipeline::new`): user data as root constants at
/// `b0 space0`, root views at `b/t/u<root parameter> space1` (SRVs and UAVs
/// are raw views or, the layer's own, root descriptors), immediate samplers
/// at `s<n> space0`. A structure binds only at a host structure's slot
/// (`t<SLOT_RTAS + k>`), and nothing else does.
fn declared(host: &HostShader, b: &Binding, register: u32) -> bool {
    let root = |slots: &[u8]| b.space == ROOT_CBV_SPACE && u8::try_from(register).is_ok_and(|r| slots.contains(&r));
    match b.kind {
        2 => {
            (b.space == USER_DATA_SPACE && register == 0 && host.user_data_dwords() > 0) || root(&host.root_cbvs)
        }
        4 => root(&host.root_srvs) && u8::try_from(register).is_ok_and(is_rtas_slot) == b.structure,
        7 => root(&host.root_uavs),
        1 => b.space == SAMPLER_SPACE && (register as usize) < host.static_samplers.len(),
        _ => false,
    }
}

/// What the host declares for a stage translated as `host`, for the log.
fn interface(host: &HostShader) -> String {
    let slots = |s: &[u8]| s.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    let user = host
        .user_data
        .iter()
        .map(|u| format!("{}:{}/{:?}/{}", u.index, u.slot, u.root, u.dword))
        .collect::<Vec<_>>()
        .join(" ");
    let (structures, raw): (Vec<u8>, Vec<u8>) = host.root_srvs.iter().partition(|&&s| is_rtas_slot(s));
    format!(
        "user data b0 space0 {} dwords [dword:root parameter/type/dword {user}]; root CBVs b space1 [{}]; raw SRVs t \
         space1 [{}]; structures t space1 [{}]; raw UAVs u space1 [{}]; immediate samplers s0..s{} space0",
        host.user_data_dwords(),
        slots(&host.root_cbvs),
        slots(&raw),
        slots(&structures),
        slots(&host.root_uavs),
        host.static_samplers.len() as i64 - 1,
    )
}

/// The declared structure views, for the log: `t<slot>=<root parameter>/<dword>`, and
/// `+positions` for one declared with them.
fn views_text(views: &[View]) -> String {
    if views.is_empty() {
        return "none declared".to_owned();
    }
    let positions = |v: &View| {
        if v.positions {
            format!("+positions(u{},u{})", crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL)
        } else {
            String::new()
        }
    };
    views
        .iter()
        .map(|v| format!("t{}={}/{}{}", SLOT_RTAS + v.k, v.slot, v.dword, positions(v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a container binds the positions' pool (`u<SLOT_POOL> space1`).
fn reads_positions(file: &File) -> bool {
    file.bindings.iter().any(|b| {
        b.kind == 7 && b.space == ROOT_CBV_SPACE && (b.lower..=b.upper).contains(&u32::from(crate::rt::SLOT_POOL))
    })
}

/// vkd3d-proton's hash of a shader (`vkd3d_shader_hash`, FNV-1 over the
/// bytes): the name of its dumps (`VKD3D_SHADER_DUMP_PATH`).
fn fnv1(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| h.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(b))
}

/// `host` with the structure views `views` declared as the translation of a
/// substituted walk declares them (`emit::sites`): root SRV `SLOT_RTAS + k`,
/// and a user-data dword of kind `USER_RTAS + k` naming the view's table and
/// dword, at the first dword after the translation's last (so the root
/// constants, `user_data_dwords`, cover it). A view the translation already
/// declares must be declared at the same place; why not otherwise.
fn with_views(host: &HostShader, views: &[View]) -> Result<HostShader, String> {
    let mut with = host.clone();
    for v in views {
        let root = RootType::Other(USER_RTAS + u32::from(v.k));
        if let Some(u) = host.user_data.iter().find(|u| u.root == root) {
            if (u.slot, u.dword) != (v.slot, v.dword) {
                return Err(format!(
                    "it declares structure view {} at root parameter {} dword {}, the translation at root parameter {} \
                     dword {}",
                    v.k, v.slot, v.dword, u.slot, u.dword
                ));
            }
        } else {
            let index = with.user_data.iter().map(|u| u.index + 1).max().unwrap_or(0);
            with.user_data.push(UserData { index, slot: v.slot, root, dword: v.dword });
        }
        let slot = SLOT_RTAS + v.k;
        if !with.root_srvs.contains(&slot) {
            with.root_srvs.push(slot);
        }
        if v.positions {
            for slot in [crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL, SLOT_RT_COUNTS] {
                if !with.root_uavs.contains(&slot) {
                    with.root_uavs.push(slot);
                }
            }
        }
    }
    Ok(with)
}

/// Puts the replacement for program `hash` of `stage`, if the folder has a
/// usable one, in place of `host`'s code, with the structure views it
/// declares added to the interface. The file's path when it did.
pub fn apply(hash: &str, stage: &str, host: &mut HostShader) -> Option<&'static Path> {
    let file = file(hash, stage)?;
    let with = match with_views(host, &file.views) {
        Ok(with) => with,
        Err(why) => {
            REFUSED.fetch_add(1, Relaxed);
            tracing::warn!(
                hash,
                stage,
                file = %file.path.display(),
                "shader replacement refused: {why}; the translation is used"
            );
            return None;
        }
    };
    let undeclared = file.bindings.iter().find_map(|b| {
        let unbounded = b.upper < b.lower || b.upper - b.lower >= 256;
        (unbounded || (b.lower..=b.upper).any(|r| !declared(&with, b, r))).then_some(b)
    });
    if let Some(b) = undeclared {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(
            hash,
            stage,
            file = %file.path.display(),
            "shader replacement refused: it binds {b}, which the host does not declare for this program (it \
             declares: {}); the translation is used",
            interface(&with)
        );
        return None;
    }
    *host = with;
    host.dxil = file.bytes.clone();
    // The replacement's own code says how it reads its views: no place is
    // shown an unsigned twin for it (`crate::halves`).
    host.half_views.clear();
    host.half_accesses = 0;
    // And it takes every entry of its tables as a view's slot alone: none
    // is named by its bytes' place for it
    // (`bogdy_shader::emit::BYTES_IN_HEAP`).
    host.slot_views = host
        .user_data
        .iter()
        .filter(|u| u.root == RootType::Table)
        .map(|u| (u.slot, bogdy_shader::emit::EVERY_ENTRY))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // (nor are the translation's meetings its)
    host.lds_meetings = [0; 2];
    REPLACED.fetch_add(1, Relaxed);
    if file.heap {
        let hash = ReplacementHash::parse(hash).expect("file validated the replacement hash");
        let mut heap = HEAP.lock().unwrap_or_else(|e| e.into_inner());
        if !heap.contains(&hash) {
            heap.push(hash);
        }
    }
    tracing::info!(
        hash,
        stage,
        file = %file.path.display(),
        size = file.bytes.len(),
        blake3 = %&blake3::hash(&file.bytes).to_hex()[..16],
        vkd3d_hash = format_args!("{:016x}", fnv1(&file.bytes)),
        digest = if file.digest_set { "set (the file's did not match)" } else { "kept" },
        structure_views = %views_text(&file.views),
        heap_structures = file.heap,
        positions = if reads_positions(file) { "read" } else { "not read" },
        interface = %interface(host),
        "shader replaced"
    );
    Some(&file.path)
}

/// Whether the folder has a usable replacement for program `hash` of `stage`.
pub fn has(hash: &str, stage: &str) -> bool {
    file(hash, stage).is_some()
}

/// Program `hash` of `stage` does not translate: said if the folder has a
/// replacement for it, which then is not used.
pub fn untranslated(hash: &str, stage: &str) {
    let Some(file) = file(hash, stage) else {
        return;
    };
    if file.interface.is_some() {
        // Its interface from the layout was refused: said there.
        return;
    }
    UNTRANSLATED.fetch_add(1, Relaxed);
    tracing::warn!(
        hash,
        stage,
        file = %file.path.display(),
        "shader replacement not used: the program does not translate, and its binding interface comes from the \
         translation"
    );
}

/// For program `hash` of `stage`, which does not translate, the interface
/// its replacement's `.interface` file asks for, if the folder has both: what
/// [`apply`] then puts the replacement in. Made from the console layout
/// `native`, as the translation binds the same parameters:
/// - user data for each `Constants` and `Table` parameter: dword `d` of the
///   parameter at index `user_data + d` (a parameter's ranges share it);
/// - the table lists `t<SLOT_TABLES>` when a table holds views;
/// - root descriptors (`Descriptor` parameters) as root views `b`, `t` or
///   `u<root parameter> space1` by the kind the used-resource list gives (a
///   root UAV gets no bias dword: the replacement reads it from its start);
/// - what the file adds ([`Interface`]).
///
/// A program with a spilled user-data table is refused (its parameters'
/// dwords are not where the layout says), as is a layout parameter of another
/// kind.
pub fn without_translation(hash: &str, stage: &str, native: &NativeProgram) -> Option<HostShader> {
    let file = file(hash, stage)?;
    let f = file.interface.as_ref()?;
    let refuse = |why: String| {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(hash, stage, file = %file.path.display(), "shader replacement refused: {why}");
        None
    };
    if bogdy_shader::spill::is_spilled(native) {
        return refuse("the program does not translate and has a spilled user-data table".to_owned());
    }
    let mut host = HostShader {
        stage: native.stage,
        dxil: Vec::new(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        half_accesses: 0,
        lds_meetings: [0; 2],
        constant_reads: Vec::new(),
        slot_views: Vec::new(),
    };
    for p in &native.layout {
        match p.root {
            RootType::Constants | RootType::Table => {
                for dword in 0..p.sgprs.max(1) {
                    let index = u32::from(p.user_data) + dword;
                    if !host.user_data.iter().any(|u| u.index == index) {
                        host.user_data.push(UserData { index, slot: p.slot, root: p.root, dword });
                    }
                }
            }
            RootType::Descriptor => {
                let kinds: Vec<ResourceType> =
                    native.used.iter().filter(|u| u.slot == p.slot && u.root == p.root).map(|u| u.kind).collect();
                let list = match kinds.first() {
                    Some(ResourceType::Cbv) => &mut host.root_cbvs,
                    Some(ResourceType::Srv) => &mut host.root_srvs,
                    Some(ResourceType::Uav) => &mut host.root_uavs,
                    _ => return refuse(format!("root descriptor parameter {} is read as {kinds:?}", p.slot)),
                };
                if !list.contains(&p.slot) {
                    list.push(p.slot);
                }
            }
            RootType::ImmediateSampler | RootType::ResourceHeap | RootType::SamplerHeap => {}
            RootType::Other(n) => return refuse(format!("a layout parameter of kind {n}")),
        }
    }
    let views_in_tables =
        native.used.iter().any(|u| u.root == RootType::Table && !matches!(u.kind, ResourceType::Sampler));
    if views_in_tables {
        host.root_srvs.push(SLOT_TABLES);
    }
    if f.strides {
        host.root_srvs.push(SLOT_STRIDES);
    }
    // The bytes each raw buffer view of the heap begins early by, as the
    // translation binds them for a program that reads views from tables or
    // the heap.
    if views_in_tables || f.strides {
        host.root_srvs.push(SLOT_SHIFTS);
    }
    if let Some(index) = f.group_base {
        if host.user_data.iter().any(|u| u.index == index) {
            return refuse(format!("user-data dword {index} is the layout's and the group base's"));
        }
        host.user_data.push(UserData { index, slot: 0, root: RootType::Other(USER_GROUP_BASE), dword: 0 });
    }
    for &(words, compare) in &f.samplers {
        let mut s = StaticSampler::from_words(words);
        if compare {
            s.filter |= 0x80;
        }
        host.samplers.push(words);
        host.static_samplers.push(s);
    }
    host.user_data.sort_by_key(|u| u.index);
    WITHOUT.fetch_add(1, Relaxed);
    tracing::debug!(
        hash,
        stage,
        file = %file.path.display(),
        interface = %interface(&host),
        "shader replacement: the program does not translate, the replacement's interface is made from the console \
         layout and its .interface file"
    );
    Some(host)
}

/// Whether the replacement in use for program `hash` picks structures from
/// the view heap (its `.views` file's `heap` line).
pub fn heap_structures(hash: &str) -> bool {
    ReplacementHash::parse(hash).is_some_and(|hash| HEAP.lock().unwrap_or_else(|e| e.into_inner()).contains(&hash))
}

/// Programs replaced, files refused and files for programs that do not
/// translate (and have no interface of their own), since the start.
pub fn counts() -> [u64; 3] {
    [REPLACED.load(Relaxed), REFUSED.load(Relaxed), UNTRANSLATED.load(Relaxed)]
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let [replaced, refused, untranslated] = counts();
    let without_translation = WITHOUT.load(Relaxed);
    tracing::debug!(
        replaced,
        without_translation,
        refused,
        untranslated,
        "shader replacements since the start: programs replaced, of which without a translation (an interface \
         from the layout), files refused (when the folder was read or at the program's first use), files for \
         programs that do not translate"
    );
}

#[cfg(test)]
mod tests {
    use super::{File, ReplacementHash, Replacements, SHADOW, key, needs_shadow_od, retired};
    use std::sync::OnceLock;

    #[test]
    fn facial_rig_requires_wave64_on_wine_and_the_portable_heap_layout() {
        use super::face_rig_supported;
        assert!(face_rig_supported(true, true, 64, 999_999, 606_783));
        for (amd, wine, wave, null, heap_view) in [
            (false, true, 64, 999_999, 606_783),
            (true, false, 64, 999_999, 606_783),
            (true, true, 32, 999_999, 606_783),
            (true, true, 0, 999_999, 606_783),
            (true, true, 64, 0, 1),
            (true, true, 64, 2_097_151, 1_703_935),
            (true, true, 64, 999_999, 606_782),
        ] {
            assert!(!face_rig_supported(amd, wine, wave, null, heap_view));
        }
    }

    // The AMD set has its own copy of the facial-rig program (RADV needs it; the layer only uses it on a
    // Wine AMD host, so Windows' pipeline identity does not see it), and its heap layout is the one
    // `face_rig_supported` checks for.
    #[test]
    fn amd_set_carries_the_facial_rig_source_and_only_wine_uses_it() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let amd = root.join("replace-amd");
        let source = std::fs::read_to_string(amd.join("0aa7934094794dbf.compute.hlsl")).expect("AMD set copy");
        assert!(source.contains("CS_FormulaOperation") && source.contains("view_heap_layout.hlsli"));
        let layout = std::fs::read_to_string(amd.join("view_heap_layout.hlsli")).unwrap();
        assert!(layout.contains("1000000u"), "the layout face_rig_supported checks (null 999,999)");
        // The same program as the other cards' copy, whole: every line equal but the credit line
        // (the AMD copy has none; the credit is in NOTICE.md). Line ends are not compared.
        let base = std::fs::read_to_string(root.join("replace/0aa7934094794dbf.compute.hlsl")).unwrap();
        let body = |text: &str| -> Vec<String> {
            text.lines().filter(|l| !l.starts_with("// Adapted from")).map(|l| l.trim_end().to_owned()).collect()
        };
        assert!(!body(&source).is_empty());
        assert_eq!(body(&base), body(&source), "the AMD copy must be the base program but for its credit line");
        // Not on Windows: `active` requires Wine (see the test above), so it is not in the identity there.
        assert!(!super::face_rig_supported(true, false, 64, 999_999, 606_783));
    }

    #[test]
    fn shadow_guard_requires_native_blackwell_and_an_affected_driver() {
        let name = "NVIDIA GeForce RTX 5070 Ti";
        let umd = |revision: u64| (32u64 << 48) | (16u64 << 16) | revision;
        for (revision, expected) in [(1599, false), (1600, true), (1692, true), (2099, true), (2100, false)] {
            assert_eq!(needs_shadow_od(0x10de, false, name, || Some(umd(revision))), expected);
        }
        assert!(!needs_shadow_od(0x10de, false, name, || None));
        assert!(!needs_shadow_od(0x10de, false, name, || Some((15 << 16) | 9144)));
        assert!(!needs_shadow_od(0x10de, true, name, || panic!("Wine")));
        assert!(!needs_shadow_od(0x1002, false, name, || panic!("AMD")));
        for other in ["RTX 4090", "Quadro RTX 5000", "RTX 5000 Ada Generation", "RTX 500", "RTX 50000"] {
            assert!(!needs_shadow_od(0x10de, false, other, || panic!("{other}")));
        }
        for model in ["RTX 5060 Ti", "RTX 5070TI", "RTX 5090 Laptop GPU", "RTX PRO 6000 Blackwell"] {
            assert!(needs_shadow_od(0x10de, false, model, || Some(umd(1692))));
        }
    }

    fn packaged_dir() -> std::path::PathBuf {
        std::env::var_os("BOGDY_SHADER_REPLACE").map(std::path::PathBuf::from).unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/bogdy-win64/shader-replace")
        })
    }

    // #1107: verify the actual DXIL and its fixed bindings even on a
    // build machine where the Radeon/Wine replacement stays inactive.
    #[test]
    #[ignore = "requires the unpacked release or BOGDY_SHADER_REPLACE"]
    fn packaged_facial_rig_uses_only_user_data_and_the_table_srv() {
        let replacements = super::read(&packaged_dir()).expect("read packaged shader replacements");
        let file = replacements.files.get(&super::FACE_RIG).expect("packaged CS_FormulaOperation");
        let mut bindings: Vec<_> = file.bindings
            .iter()
            .map(|b| (b.kind, b.space, b.lower, b.upper, b.structure))
            .collect();
        bindings.sort_unstable();
        let tables = u32::from(super::SLOT_TABLES);
        assert_eq!(
            bindings,
            [
                (2, super::USER_DATA_SPACE, 0, 0, false),
                (4, super::ROOT_CBV_SPACE, tables, tables, false),
            ]
        );
        assert!(file.views.is_empty() && !file.heap && file.interface.is_none());
    }

    // The AMD set's switched forms (apps/bogdy/build.rs AMD_VARIANTS): each folder's programs parse, take the
    // place of the usual ones, and change the digest of the pipeline warm manifest.
    #[test]
    #[ignore = "requires the unpacked AMD set (BOGDY_SHADER_REPLACE=...\\shader-replace-amd)"]
    fn packaged_amd_switched_forms_replace_the_usual_ones() {
        let dir = packaged_dir();
        let mut usual = super::read_with(&dir, &[]).expect("read packaged shader replacements");
        let before = usual.identity(false);
        for (folder, count) in [("rt-uncapped", 59), ("shadow-merge", 1), ("hit-guard", 13), ("rt-uncapped-hit-guard", 13)] {
            let mut files = super::read_with(&dir, &[]).expect("read packaged shader replacements").files;
            let kept: Vec<_> = files.iter().map(|(k, f)| (*k, f.bytes.clone())).collect();
            let (swapped, refused) = super::swap_in_variant(&dir, folder, &mut files);
            assert_eq!((swapped, refused), (count, 0), "{folder}");
            let differ = kept.iter().filter(|(k, b)| files[k].bytes != *b).count();
            assert_eq!(differ, count, "{folder}: every swapped program differs from the usual form");
            usual.files = files;
            assert_ne!(usual.identity(false), before, "{folder}: the warm manifest sees the switch");
            usual = super::read_with(&dir, &[]).expect("read packaged shader replacements");
        }
    }

    // Packaging checks file names and digests. Also run both actual files
    // through the runtime parser and selector for the system in #894.
    #[test]
    #[ignore = "requires an unpacked Windows release (BOGDY_SHADER_REPLACE)"]
    fn packaged_shadow_variant_for_blackwell_616_92() {
        let dir = packaged_dir();
        let replacements = super::read(&dir).expect("read packaged shader replacements");
        let selected = |revision| {
            let umd = (32u64 << 48) | (16u64 << 16) | revision;
            needs_shadow_od(0x10de, false, "NVIDIA GeForce RTX 5060 Ti", || Some(umd))
        };
        let name = "191ecaed66eea3b1.compute.dxil";
        let guarded = replacements.active(SHADOW, selected(1692));
        let normal = replacements.active(SHADOW, selected(2147)).expect("load standard shader");
        assert_eq!(normal.path, dir.join(name));
        // Pin both DXC 1.8.2502.11 release fixtures independently of the
        // selection logic. A stale allowlist must fail the structured case.
        match normal.bytes.len() {
            40_636 => {
                assert_eq!(normal.bytes[4..20], 0x81e6d9bcb4e0885803ea1292e87484a3u128.to_be_bytes());
                assert_eq!(guarded.expect("structured shader").path, normal.path);
                assert_eq!(replacements.identity(selected(1692)), replacements.identity(selected(2147)));
                assert!(replacements.shadow_od.get().is_none());
            }
            173_416 => {
                assert_eq!(normal.bytes[4..20], 0xdb878502998aab18dab0af2f90bd33b4u128.to_be_bytes());
                // v0.6.3 shipped the flat shader without a sidecar. Exercise
                // both that layout and the later guarded package.
                let sidecar = dir.join("nvidia-od").join(name);
                if sidecar.try_exists().unwrap() {
                    let guarded = guarded.expect("load distinct legacy sidecar");
                    assert_eq!(guarded.path, sidecar);
                    assert_eq!(guarded.bytes.len(), 513_544);
                    assert_eq!(guarded.bytes[4..20], 0xbf21455fd9183d724ac2c858e484a221u128.to_be_bytes());
                } else {
                    assert!(guarded.is_none());
                }
                assert_ne!(replacements.identity(selected(1692)), replacements.identity(selected(2147)));
                check_rejected_shadow_variants(&normal.bytes, name);
            }
            size => panic!("unexpected shadow fixture ({size} bytes), verify compiler version"),
        }
    }

    fn check_rejected_shadow_variants(legacy: &[u8], name: &str) {
        let dir = std::env::temp_dir().join(format!("bogdy-shadow-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join("nvidia-od")).unwrap();
        std::fs::write(dir.join(name), legacy).unwrap();
        let mut skipped = None;
        for bytes in [None, Some(legacy), Some(&b"not DXIL"[..])] {
            if let Some(data) = bytes {
                std::fs::write(dir.join("nvidia-od").join(name), data).unwrap();
            }
            let files = super::read(&dir).unwrap();
            assert!(files.active(SHADOW, true).is_none());
            assert_eq!(files.active(SHADOW, false).unwrap().bytes, legacy);
            let identity = files.identity(true);
            assert_ne!(identity, files.identity(false));
            assert_eq!(*skipped.get_or_insert(identity), identity);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shadow_lookup_and_manifest_use_only_the_selected_variant() {
        let file = |byte| File {
            path: std::env::temp_dir()
                .join(format!("missing-shadow-{}", std::process::id()))
                .join("191ecaed66eea3b1.compute.dxil"),
            bytes: vec![byte],
            digest_set: false,
            bindings: vec![],
            views: vec![],
            heap: false,
            interface: None,
        };
        let pixel = (SHADOW.0, "pixel");
        let other = (ReplacementHash(42), "compute");
        let folder = |base, od: Option<u8>| Replacements {
            files: [(SHADOW, file(base)), (pixel, file(3)), (other, file(4))].into(),
            shadow_od: od.map_or_else(OnceLock::new, |byte| OnceLock::from(Some(file(byte)))),
        };
        let mut portable = folder(1, None);
        let without_face = portable.identity(false);
        portable.files.insert(super::FACE_RIG, file(9));
        assert_eq!(
            portable.identity(false) != without_face,
            portable.active(super::FACE_RIG, false).is_some()
        );
        let mut structured = folder(1, None);
        let base = structured.files.get_mut(&SHADOW).unwrap();
        base.bytes.resize(40_636, 0);
        base.bytes[4..20].copy_from_slice(&0x81e6d9bcb4e0885803ea1292e87484a3u128.to_be_bytes());
        assert!(std::ptr::eq(
            structured.active(SHADOW, true).unwrap(),
            structured.active(SHADOW, false).unwrap()
        ));
        assert_eq!(structured.identity(true), structured.identity(false));
        assert!(structured.shadow_od.get().is_none());
        structured.files.get_mut(&SHADOW).unwrap().bytes[4] ^= 1;
        assert!(structured.active(SHADOW, true).is_none());
        assert_ne!(structured.identity(true), structured.identity(false));

        let ready = folder(1, Some(2));
        let missing = folder(1, None);
        assert_eq!(ready.active(SHADOW, false).unwrap().bytes, [1]);
        assert_eq!(ready.active(SHADOW, true).unwrap().bytes, [2]);
        assert_eq!(ready.active(pixel, true).unwrap().bytes, [3]);
        assert_eq!(ready.active(other, true).unwrap().bytes, [4]);
        assert_eq!(missing.active(SHADOW, false).unwrap().bytes, [1]);
        assert_eq!(ready.identity(false), missing.identity(false));
        assert!(missing.shadow_od.get().is_none());
        assert!(missing.active(SHADOW, true).is_none());
        assert!(matches!(missing.shadow_od.get(), Some(None)));
        assert_ne!(ready.identity(true), ready.identity(false));
        assert_ne!(ready.identity(true), missing.identity(true));
        assert_ne!(missing.identity(true), missing.identity(false));
        assert_eq!(ready.identity(true), folder(5, Some(2)).identity(true));
        assert_ne!(ready.identity(true), folder(1, Some(5)).identity(true));
    }

    #[test]
    fn switched_forms_are_read_only_when_asked_for() {
        assert!(super::wanted_variants(None, None, Some("0")).is_empty());
        assert!(super::wanted_variants(Some("1"), Some("0"), Some("0")).is_empty());
        assert!(super::wanted_variants(Some("on"), Some(""), Some("off")).is_empty());
        assert_eq!(super::wanted_variants(Some("0"), None, Some("0")), ["rt-uncapped"]);
        assert_eq!(super::wanted_variants(Some(" OFF "), None, Some("0")), ["rt-uncapped"]);
        assert_eq!(super::wanted_variants(None, Some("1"), Some("0")), ["shadow-merge"]);
        assert_eq!(super::wanted_variants(Some("0"), Some("1"), Some("0")), ["rt-uncapped", "shadow-merge"]);
    }

    #[test]
    fn the_hit_guard_form_is_the_default_until_turned_off_and_wins_last() {
        for asked in [None, Some(""), Some("1"), Some(" ON ")] {
            assert_eq!(super::wanted_variants(None, None, asked), ["hit-guard"], "{asked:?}");
        }
        assert!(super::wanted_variants(None, None, Some(" OFF ")).is_empty());
        // Uncapped and guarded: the guarded forms of all thirteen, then those that also have the uncapped form.
        assert_eq!(
            super::wanted_variants(Some("0"), Some("1"), None),
            ["rt-uncapped", "hit-guard", "rt-uncapped-hit-guard", "shadow-merge"]
        );
    }

    #[test]
    fn the_lod_depth_set_is_added_only_when_asked_for() {
        assert_eq!(super::wanted_added_set(None), None);
        assert_eq!(super::wanted_added_set(Some("0")), None);
        assert_eq!(super::wanted_added_set(Some("off")), None);
        assert_eq!(super::wanted_added_set(Some("")), None);
        assert_eq!(super::wanted_added_set(Some("1")), Some("lod-depth"));
        assert_eq!(super::wanted_added_set(Some(" ON ")), Some("lod-depth"));
        let mut files = std::collections::HashMap::new();
        let missing = std::path::Path::new("Z:\\no\\such\\folder");
        assert_eq!(super::add_from_folder(missing, "lod-depth", &mut files, |_| true), (0, 0));
    }

    #[test]
    fn the_whole_lod_programs_are_the_default_of_rdna3_alone() {
        use super::{LodWhole, wanted_lod_whole};
        for unset in [None, Some(""), Some("auto"), Some("junk")] {
            assert_eq!(wanted_lod_whole(unset, true, true), LodWhole::Named, "{unset:?}");
            assert_eq!(wanted_lod_whole(unset, true, false), LodWhole::None, "{unset:?}: other AMD cards");
        }
        for off in [Some("0"), Some(" OFF ")] {
            assert_eq!(wanted_lod_whole(off, true, true), LodWhole::None);
        }
        // Asked for by name: on any AMD card, so the picture can be looked at without an RX 7000.
        assert_eq!(wanted_lod_whole(Some("1"), true, false), LodWhole::Named);
        assert_eq!(wanted_lod_whole(Some(" All "), true, false), LodWhole::All);
        for asked in [None, Some("1"), Some("all")] {
            assert_eq!(wanted_lod_whole(asked, false, false), LodWhole::None, "another maker's card");
        }
        let named: Vec<u64> = super::RDNA3_HANGS.into_iter().filter(|h| LodWhole::Named.takes(*h)).collect();
        assert_eq!(named, super::RDNA3_HANGS);
        assert!(!LodWhole::Named.takes(0xd42a_2d8a_9d2c_954a) && LodWhole::All.takes(0xef11_1e39_488b_7561));
        for (id, rdna3) in [(0x744c, true), (0x747e, true), (0x7480, true), (0x7590, false), (0x7550, false), (0x73bf, false), (0x731f, false)] {
            assert_eq!(crate::pipeline::rdna3_device(id), rdna3, "{id:#06x}");
        }
    }

    #[test]
    fn each_missing_whole_lod_program_is_named() {
        use super::LodWhole;
        assert!(LodWhole::Named.missing(|_| true).is_empty());
        assert!(LodWhole::None.missing(|_| false).is_empty());
        assert_eq!(
            LodWhole::Named.missing(|_| false),
            ["271a87c54ac648a5", "6590393ed93ff071", "a5650efaef2741c6", "b5640b1075483a54"]
        );
        // One of four missing, as in an incomplete package.
        assert_eq!(LodWhole::Named.missing(|h| h != 0xa565_0efa_ef27_41c6), ["a5650efaef2741c6"]);
        assert_eq!(LodWhole::All.missing(|_| false).len(), 13);
        assert_eq!(LodWhole::All.missing(|h| h != 0x04c0_3f1f_bca6_e95a), ["04c03f1fbca6e95a"]);
    }

    /// The lines of `source` kept with (`whole`) or without `AMD_VARIANT_LOD_WHOLE`, comments left out.
    fn lod_form(source: &str, whole: bool) -> String {
        let (mut kept, mut on) = (Vec::new(), Vec::<bool>::new());
        for line in source.lines() {
            match line.trim() {
                "#ifdef AMD_VARIANT_LOD_WHOLE" => on.push(whole),
                "#ifndef AMD_VARIANT_LOD_WHOLE" => on.push(!whole),
                "#else" => *on.last_mut().expect("an open condition") ^= true,
                "#endif" => assert!(on.pop().is_some()),
                code if on.iter().all(|o| *o) => {
                    let code = code.split("//").next().unwrap_or_default();
                    let code = if code.starts_with("/*") { "" } else { code };
                    kept.push(code.trim().to_owned());
                }
                _ => {}
            }
        }
        assert!(on.is_empty());
        kept.join("\n")
    }

    // #490: any rejection left (`discard`, `SV_Coverage`, `SV_Depth`) can hang an RX 7000 card.
    #[test]
    fn the_whole_lod_programs_reject_no_pixel() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace-amd-lod-depth");
        let mut seen = Vec::new();
        for entry in std::fs::read_dir(root).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            let source = std::fs::read_to_string(entry.path()).unwrap();
            let whole = lod_form(&source, true);
            for word in ["discard", "clip(", "SV_Coverage", "SV_Depth", "o.depth"] {
                assert!(!whole.contains(word), "{name}: {word}");
            }
            // The compares are decided, not only their drop: a dropped pixel's selects take stale registers.
            assert_eq!(whole.matches(" = false;\n").count() - lod_form(&source, false).matches(" = false;\n").count(), 1, "{name}");
            assert!(lod_form(&source, false).contains("o.depth = 0.0f;"), "{name}: the usual form keeps its fade");
            seen.push(u64::from_str_radix(name.split('.').next().unwrap(), 16).unwrap());
        }
        assert_eq!(seen.len(), 13);
        let mut wanted: Vec<u64> = super::LodWhole::All.wanted().collect();
        wanted.sort_unstable();
        seen.sort_unstable();
        assert_eq!(seen, wanted, "every source is one the log misses when its file is not there");
    }

    // The compiled folder (BOGDY_SHADER_REPLACE=...\shader-replace-amd).
    #[test]
    #[ignore = "requires the unpacked AMD set (BOGDY_SHADER_REPLACE=...\\shader-replace-amd)"]
    fn packaged_whole_lod_programs_are_added_by_hash() {
        let dir = packaged_dir();
        for (which, count) in [(super::LodWhole::Named, 4), (super::LodWhole::All, 13)] {
            let mut files = std::collections::HashMap::new();
            assert_eq!(super::add_from_folder(&dir, "lod-whole", &mut files, |h| which.takes(h)), (count, 0));
            // The depth form fills only what is left.
            assert_eq!(super::add_from_folder(&dir, "lod-depth", &mut files, |_| true), (13 - count, 0));
        }
    }

    // PR #403's sources stay out of the usual AMD set: only the switch adds them.
    #[test]
    fn the_lod_depth_sources_are_not_in_the_usual_amd_set() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let added: Vec<_> = std::fs::read_dir(root.join("replace-amd-lod-depth"))
            .expect("shaders/replace-amd-lod-depth")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(added.len(), 13, "{added:?}");
        for name in added {
            assert!(!root.join("replace-amd").join(&name).exists(), "{name:?} is in the usual set");
        }
    }

    #[test]
    fn a_missing_variant_folder_swaps_nothing() {
        let mut files = std::collections::HashMap::new();
        assert_eq!(super::swap_in_variant(std::path::Path::new("Z:\\no\\such\\folder"), "rt-uncapped", &mut files), (0, 0));
    }

    #[test]
    fn retired_replacements_match_whole_names_only() {
        assert!(retired("adc5c689b0552cc2.mesh.dxil"));
        assert!(retired("b7a81f5b96f4ca93.mesh.views"));
        assert!(retired("6697dff15287e544.compute.dxil"));
        assert!(!retired("6697dff15287e544.pixel.dxil"));
        assert!(!retired("adc5c689b0552cc2.meshx.dxil"));
        assert!(!retired("adc5c689b0552cc2.pixel.dxil"));
        assert!(!retired("0000caed66eea3b1.compute.dxil"));
    }

    #[test]
    fn replacement_hash_preserves_the_filename_format() {
        let (hash, stage, _) = key("0000caed66eea3b1.compute.dxil", ".dxil").unwrap();
        assert_eq!(hash, ReplacementHash(0x0000_caed_66ee_a3b1));
        assert_eq!(hash.to_string(), "0000caed66eea3b1");
        assert_eq!(stage, "compute");
        for invalid in ["0000CAED66EEA3B1", "0000caed66eea3", "0000caed66eea3bZ"] {
            assert!(ReplacementHash::parse(invalid).is_none());
        }
    }
}
