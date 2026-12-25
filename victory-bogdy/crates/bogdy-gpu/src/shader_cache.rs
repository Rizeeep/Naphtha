//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, by the translator
//! that translated it (the BLAKE3 of its sources and settings, [`build`]),
//! and by the rules by hash that apply to the container's program
//! (`bogdy_shader::emit::rules_for`), so a changed translator never serves
//! an old translation, one that did not change keeps its translations
//! through a rebuild, and a rule by hash edited, added or removed translates
//! again only the programs it applies to. The screen effects the screen effect
//! options leave out of a program are part of its key too, and only of the
//! keys of the programs they change ([`postfx_key`]). Entries go through
//! `bogdy-pipeline`'s content-addressed cache, which writes them
//! atomically. An unreadable entry is translated again, and a failed
//! write leaves the translation usable by its caller.
//!
//! An update keeps the translations it would make the same: on a miss, the
//! entry of an earlier build of this PC (`shader-builds.txt`, [`previous_builds`])
//! is reused when the digest table shipped with this build
//! (`shader-digests/*.vsd` beside the executable, written by
//! `prepare-shaders --digests`, [`Digests`]) names the same output for that
//! program. Without a table for this build, or for a program it does not name
//! or names with another output, the program is translated again, as before.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway, and a changed encoding changes the digests).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use bogdy_pipeline::{Cache, CacheKey};
use bogdy_shader::emit::{HostShader, StaticSampler, Strips, UserData};
use bogdy_shader::resource::RootIndexedView;
use bogdy_shader::{HwStage, RootType};

static CACHE: ShaderCache = ShaderCache::new();

struct ShaderCache {
    disk: OnceLock<Cache>,
    hits: AtomicU64,
    misses: AtomicU64,
    store_failures: AtomicU64,
    /// Hits that are an earlier build's entry the digest table vouched for.
    carried: AtomicU64,
    warn_open: Once,
    warn_write: Once,
}

impl ShaderCache {
    const fn new() -> Self {
        Self {
            disk: OnceLock::new(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            store_failures: AtomicU64::new(0),
            carried: AtomicU64::new(0),
            warn_open: Once::new(),
            warn_write: Once::new(),
        }
    }

    fn open(&self, dir: PathBuf) {
        match Cache::open(dir) {
            Ok(cache) => {
                let _ = self.disk.set(cache);
            }
            Err(e) => self.warn_open.call_once(|| {
                self.store_failures.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(
                    error = %e,
                    "shader cache: cannot be opened, every shader is translated afresh"
                );
            }),
        }
    }
}

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    CACHE.open(dir);
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (
        CACHE.hits.load(Ordering::Relaxed),
        CACHE.misses.load(Ordering::Relaxed),
    )
}

/// Failed shader publications since startup, plus one if a requested cache
/// could not be opened. Running without requesting a cache is not a failure.
pub fn store_failures() -> u64 {
    CACHE.store_failures.load(Ordering::Relaxed)
}

/// Resolve the same adapter, wave width and heap limits as Play before
/// computing any persistent shader keys, including for Fast preparation.
fn cache_hardware() -> Result<&'static crate::host::Host, &'static str> {
    let host = crate::host::offline_host()?;
    crate::descriptor::host::probe_view_limit();
    Ok(host)
}

/// Fast skips pipeline checks but still needs the hardware translation settings.
pub fn prepare_host_for_cache() -> Result<(), &'static str> {
    cache_hardware().map(|_| ())
}

// Offline preparation owns the process. Only a successful software device
// selection isolates later cache lookups. The environment alone is not
// sufficient since Fast and Play always use hardware.
static OFFLINE_WARP: OnceLock<()> = OnceLock::new();

pub(crate) fn offline_warp() -> bool {
    OFFLINE_WARP.get().is_some()
}

/// Offline pipeline compilation must use the same adapter and translation
/// settings as gameplay, including on hybrid laptops. WARP remains an
/// explicit option for offline validation only.
pub fn pipeline_host() -> Result<bogdy_shader::emit::host::Host, String> {
    if std::env::var_os("BOGDY_WARP").is_some_and(|v| v == "1") {
        let device = bogdy_shader::emit::host::Host::new()?;
        let _ = OFFLINE_WARP.set(());
        return Ok(device);
    }
    let host = cache_hardware()?;
    // SAFETY: the offline creator synchronously submits the supplied
    // descriptor to its own device, just like the runtime creator.
    Ok(unsafe {
        bogdy_shader::emit::host::Host::with_creator(
            host.device.clone(),
            crate::pipeline::host::compiler_guard::offline,
        )
    })
}

/// Translates `container` through the disk shader cache using the exact same
/// cache key as `bogdy run`.
pub fn warm_container(container: &[u8]) -> Result<HostShader, String> {
    host_shader(container)
}

/// Shaders found in the disk cache and newly translated during this process.
pub fn stats() -> (u64, u64) {
    counts()
}

/// What identifies this translator: the BLAKE3 of its sources
/// (`bogdy_shader::sources`: the rules by hash are not among them, each
/// program's key takes its own, [`translation_key`]), of this file (the entries' encoding)
/// (not of the package version: a release that leaves the translator alone keeps the
/// cache), and of the translation settings it runs with (the loop limit, the view heap's null slot and the
/// end of the title's slots there, the clean-up passes, and every
/// `BOGDY_` switch a translation reads, `bogdy_shader::SWITCHES`).
/// Feeds a Rust source file into `hash` with comments (`//...`, `/*...*/`) and
/// inconsequential whitespace stripped so comment-only edits never invalidate
/// the translated shader cache.
fn hash_source_normalized(hash: &mut blake3::Hasher, source: &str) {
    let bytes = source.as_bytes();
    let mut norm = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_str = false;
    let mut in_char = false;
    let mut block_depth = 0usize;
    let mut last_ws = true;
    while i < bytes.len() {
        let b = bytes[i];
        if block_depth > 0 {
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
                if block_depth == 0 && !last_ws {
                    norm.push(b' ');
                    last_ws = true;
                }
            } else {
                i += 1;
            }
            continue;
        }
        if in_str {
            norm.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                norm.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            last_ws = false;
            i += 1;
            continue;
        }
        if in_char {
            norm.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                norm.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_char = false;
            }
            last_ws = false;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }
        if b.is_ascii_whitespace() {
            if !last_ws {
                norm.push(b' ');
                last_ws = true;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
        } else if b == b'\'' && i + 2 < bytes.len() && (bytes[i + 1] == b'\\' || bytes[i + 2] == b'\'') {
            in_char = true;
        }
        norm.push(b);
        last_ws = false;
        i += 1;
    }
    while norm.last() == Some(&b' ') {
        norm.pop();
    }
    hash.update(&(norm.len() as u64).to_le_bytes());
    hash.update(&norm);
}

// Shared by the translation cache and the warm pipeline manifest.
// Include the *effective* kill policy, which varies by Radeon generation
// even when the environment is identical (upstream 48f5910).
pub(crate) fn hash_amd_settings(hash: &mut blake3::Hasher) {
    if bogdy_shader::emit::host_is_amd() {
        hash.update(b"amd");
        // RDNA 2 needs per-lane descriptor indices in one additional program,
        // even if a kill-policy override makes both generations look identical.
        hash.update(&[bogdy_shader::emit::host_is_rdna2() as u8]);
        if let Some(value) = bogdy_shader::emit::kills_go_on_key() {
            hash.update(b"BOGDY_KILLS_GO_ON=");
            hash.update(value.as_bytes());
            hash.update(&[0]);
        }
    }
    hash_intel_settings(
        hash,
        bogdy_shader::emit::host_is_intel(),
        bogdy_shader::emit::no_live_quads(),
        bogdy_shader::emit::barycentrics_emulated(),
    );
    if bogdy_shader::emit::intel_forms() != 0 {
        hash.update(&[b'f', bogdy_shader::emit::intel_forms()]);
    }
}

/// What an Intel host adds to the keys: nothing for any other host, so AMD's
/// and NVIDIA's keys do not hold the Intel forms.
fn hash_intel_settings(hash: &mut blake3::Hasher, intel: bool, no_live_quads: bool, emulated_barycentrics: bool) {
    if intel {
        hash.update(b"intel");
        hash.update(&[u8::from(no_live_quads)]);
    }
    if emulated_barycentrics {
        hash.update(b"emulated-barycentrics");
    }
}

#[cfg(test)]
#[test]
fn only_an_intel_host_adds_to_the_keys() {
    let key = |intel, no_live| {
        let mut hash = blake3::Hasher::new();
        hash_intel_settings(&mut hash, intel, no_live, false);
        hash.finalize()
    };
    let none = blake3::Hasher::new().finalize();
    assert_eq!(key(false, false), none);
    assert_eq!(key(false, true), none);
    assert_ne!(key(true, true), none);
    assert_ne!(key(true, true), key(true, false));
}

fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        let limit = bogdy_shader::emit::loop_limit();
        if limit != bogdy_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::info!(
                limit,
                "BOGDY_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        let mut hash = blake3::Hasher::new();
        for source in bogdy_shader::sources().iter().copied().chain([include_str!("shader_cache.rs")]) {
            hash_source_normalized(&mut hash, source);
        }
        hash.update(&limit.to_le_bytes());
        // So are the view heap's null slot (it differs by host GPU) and the
        // null slot that ends the title's slots there (it follows from the
        // host's own regions, `descriptor/host.rs`): a translation cached
        // with another clamp must not be served.
        crate::descriptor::host::probe_view_limit();
        hash.update(&bogdy_shader::emit::view_heap_limit().to_le_bytes());
        hash.update(&bogdy_shader::emit::view_title_limit().to_le_bytes());
        // And whether the host runs waves of 32 (wave64 programs are made
        // for them then) plus its reported max wave size for wave-bound folds:
        // known once the host is made, as it is now.
        hash.update(&[u8::from(bogdy_shader::emit::host_uses_wave32())]);
        hash.update(&bogdy_shader::emit::host_max_wave().to_le_bytes());
        hash.update(&bogdy_shader::emit::host_float_bits().to_le_bytes());
        hash_amd_settings(&mut hash);
        // And whether the host is NVIDIA's, whose graphics stages read user
        // data at rows the driver cannot know (`bogdy_shader::emit::USER_ZERO`).
        hash.update(&[u8::from(bogdy_shader::emit::host_nvidia())]);
        // Defaults differ by adapter and Wine even with an empty environment.
        hash.update(&[u8::from(bogdy_shader::emit::loop_exit()), u8::from(bogdy_shader::emit::join_edges())]);
        // So are the switches a translation reads: without them here a
        // run with a translator switch set is served the translations an
        // earlier run of the same executable cached with the switch unset.
        for name in bogdy_shader::SWITCHES {
            hash.update(name.as_bytes());
            hash.update(b"=");
            if let Some(value) = std::env::var_os(name) {
                hash.update(value.as_encoded_bytes());
            }
            hash.update(&[0]);
        }
        // And which clean-up passes ran over the translated code.
        hash.update(&bogdy_shader::emit::shader_opt().to_le_bytes());
        *hash.finalize().as_bytes()
    })
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| bogdy_shader::emit::translate(c).map_err(|e| e.to_string());
    translation(container, false, translate)
}

/// The quad mask variant of a pixel program's translation
/// (`bogdy_shader::emit::translate_quad_masked`), from the cache when there
/// is one: an entry of its own, beside the program's translation.
pub(crate) fn host_shader_quad_masked(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| bogdy_shader::emit::translate_quad_masked(c).map_err(|e| e.to_string());
    translation(container, true, translate)
}

fn variant_id(quad: bool) -> &'static str {
    if quad {
        "shader-quad-mask.dxil"
    } else {
        "shader.dxil"
    }
}

fn translation_key(container: &[u8], quad: bool, strips: Strips) -> CacheKey {
    translation_key_of(build(), container, quad, strips)
}

/// [`translation_key`] for the translator `build`.
fn translation_key_of(build: &[u8; 32], container: &[u8], quad: bool, strips: Strips) -> CacheKey {
    cache_key(
        variant_id(quad),
        build,
        bogdy_shader::emit::host_uses_wave32(),
        bogdy_shader::emit::differs_by_diagnostics(container),
        &postfx_key(bogdy_shader::emit::rules_for(container), strips),
        container,
    )
}

/// Probe persistence before shedding DXIL. A miss must never translate,
/// repair an entry or contribute to gameplay hit/miss counts.
pub(crate) fn cached_dxil(container: &[u8], quad: bool) -> Option<Vec<u8>> {
    CACHE.cached_dxil(|| translation_key(container, quad, postfx_strips(container)))
}

fn translation(
    container: &[u8],
    quad: bool,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    // Use the same strips for the key and for translation on a miss,
    // including an unreadable entry, or when no cache is available.
    let strips = postfx_strips(container);
    let translate = |c: &[u8]| bogdy_shader::emit::with_postfx_strips(strips, || translate(c));
    let old_key = |old: &[u8; 32]| translation_key_of(old, container, quad, strips);
    // The program's name in a digest table: its key with no build in it.
    let entry_id = || short(translation_key_of(&[0; 32], container, quad, strips).as_bytes());
    let carry = CACHE.disk.get().map(|cache| CarryOver {
        previous: previous_builds(cache),
        table: digests(),
        old_key: &old_key,
        entry_id: &entry_id,
        fresh: RECORDING.load(Ordering::Relaxed),
    });
    let out = CACHE.cached_with(
        container,
        || translation_key(container, quad, strips),
        carry,
        translate,
    );
    if strips.any() {
        stripped(container, variant_id(quad), strips, &out);
    }
    out
}

/// Whether each screen effect is kept, as the settings asked ([`ask_depth_of_field`],
/// [`ask_vignette`], [`ask_dark_edges`], [`ask_heat_haze`]); kept unless asked otherwise.
static KEEP_DEPTH_OF_FIELD: AtomicBool = AtomicBool::new(true);
static KEEP_VIGNETTE: AtomicBool = AtomicBool::new(true);
static KEEP_DARK_EDGES: AtomicBool = AtomicBool::new(true);
static KEEP_HEAT_HAZE: AtomicBool = AtomicBool::new(true);

/// The screen effects left out, as they were asked at the first translation ([`postfx_asked`]).
static ASKED: OnceLock<Strips> = OnceLock::new();

/// Keeps the title's depth of field (`kept`) or leaves it out of the programs that work out a
/// circle of confusion (the `F10` `depth_of_field` row, `BOGDY_DEPTH_OF_FIELD`). Given by
/// `bogdy_hle::settings` when it loads, before the title runs: read once, at the first
/// translation, so a later ask changes nothing until the next start.
pub fn ask_depth_of_field(kept: bool) {
    ask(&KEEP_DEPTH_OF_FIELD, kept, "depth_of_field", |s| s.dof);
}

/// Keeps the vignette of the title's final composite (`kept`) or leaves it out (the `F10`
/// `vignette` row, `BOGDY_VIGNETTE`); as [`ask_depth_of_field`].
pub fn ask_vignette(kept: bool) {
    ask(&KEEP_VIGNETTE, kept, "vignette", |s| s.vignette);
}

/// Keeps the screen gradient behind the dark screen edges (`kept`) or leaves it out of the
/// composite and of the local-exposure grid together (the `F10` `dark_edges` row,
/// `BOGDY_DARK_EDGES`); as [`ask_depth_of_field`].
pub fn ask_dark_edges(kept: bool) {
    ask(&KEEP_DARK_EDGES, kept, "dark_edges", |s| s.gradient);
}

/// Keeps the heat-haze shimmer distortion (`kept`) or takes the built-in zero-heat-haze skip
/// path in `PS_EarlyComposite_HeatHaze_*` and `CS_*ApplyDiffusionInScattering_HeatHaze` (the
/// `F10` `heat_haze` row, `BOGDY_HEAT_HAZE`); as [`ask_depth_of_field`].
pub fn ask_heat_haze(kept: bool) {
    ask(&KEEP_HEAT_HAZE, kept, "heat_haze", |s| s.heat_haze);
}

fn ask(keep: &AtomicBool, kept: bool, row: &str, left_out: fn(Strips) -> bool) {
    keep.store(kept, Ordering::Relaxed);
    if let Some(&asked) = ASKED.get()
        && left_out(asked) == kept
    {
        tracing::warn!(
            row,
            kept,
            "screen effects: asked after the first translation, it takes effect at the next start"
        );
    }
}

/// The strips for the screen effects kept or not.
fn strips_of(depth_of_field: bool, vignette: bool, dark_edges: bool, heat_haze: bool) -> Strips {
    Strips {
        vignette: !vignette,
        gradient: !dark_edges,
        dof: !depth_of_field,
        heat_haze: !heat_haze,
    }
}

/// The screen effects left out, read once at the first translation (the settings ask before
/// the title runs, [`ask_depth_of_field`]) and said then when any is. Ported code: see
/// NOTICE.md. The translator reads
/// none of them, so they are not in `bogdy_shader::SWITCHES`: only the programs they change get
/// keys of their own ([`postfx_key`]).
pub(crate) fn postfx_asked() -> Strips {
    *ASKED.get_or_init(|| {
        let asked = strips_of(
            KEEP_DEPTH_OF_FIELD.load(Ordering::Relaxed),
            KEEP_VIGNETTE.load(Ordering::Relaxed),
            KEEP_DARK_EDGES.load(Ordering::Relaxed),
            KEEP_HEAT_HAZE.load(Ordering::Relaxed),
        );
        if asked.any() {
            tracing::info!(
                depth_of_field = !asked.dof,
                vignette = !asked.vignette,
                dark_edges = !asked.gradient,
                heat_haze = !asked.heat_haze,
                "screen effects left out (F10 depth_of_field / vignette / dark_edges / heat_haze, \
                 BOGDY_DEPTH_OF_FIELD / BOGDY_VIGNETTE / BOGDY_DARK_EDGES / BOGDY_HEAT_HAZE = 0): \
                 the programs they change are translated without them"
            );
        }
        asked
    })
}

/// Which of the screen effects asked to be left out ([`postfx_asked`]) change the program of
/// `container` (`bogdy_shader::emit::postfx_strips_for`: only a program of exactly the shape
/// looked for); none when none is asked, without a look at the container.
pub(crate) fn postfx_strips(container: &[u8]) -> Strips {
    let asked = postfx_asked();
    if !asked.any() {
        return Strips::default();
    }
    bogdy_shader::emit::postfx_strips_for(container, asked)
}

/// The key part of a program's rules by hash (`bogdy_shader::emit::rules_for`), with the screen
/// effects left out of it: `rules` unchanged when none is, so every other program keeps its
/// entry, whatever the options; else a digest of its own for each set of them, so a
/// translation is never served to a run that leaves out other effects.
fn postfx_key(rules: [u8; 32], strips: Strips) -> [u8; 32] {
    if !strips.any() {
        return rules;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&rules);
    hasher.update(b"postfx strips");
    hasher.update(&[
        u8::from(strips.vignette),
        u8::from(strips.gradient),
        u8::from(strips.dof),
        u8::from(strips.heat_haze),
    ]);
    *hasher.finalize().as_bytes()
}

/// Says that a program was given out with screen effects left out: a warning when it does not
/// translate without them.
fn stripped(container: &[u8], id: &'static str, strips: Strips, out: &Result<HostShader, String>) {
    let hash = blake3::hash(container).to_hex();
    let hash = &hash[..16];
    match out {
        Err(e) => tracing::warn!(
            hash,
            entry = id,
            ?strips,
            error = %e,
            "screen effects left out: the program does not translate without them"
        ),
        Ok(_) => tracing::debug!(hash, entry = id, ?strips, "screen effects left out of this program"),
    }
}

/// `diagnostics`: whether this build's translation of the container is one a
/// build without the diagnostics feature does not make
/// (`bogdy_shader::emit::differs_by_diagnostics`). Only those entries are
/// kept apart: every other translation is the same in both builds, which
/// share them. `rules`: the digest of the rules by hash that apply to the
/// container's program (`bogdy_shader::emit::rules_for`).
fn cache_key(
    id: &'static str,
    build: &[u8; 32],
    wave32: bool,
    diagnostics: bool,
    rules: &[u8; 32],
    container: &[u8],
) -> CacheKey {
    let _zone = bogdy_tracy::zone!("cache: look up");
    let input = [
        &build[..],
        &[u8::from(wave32)],
        &[u8::from(diagnostics)],
        &rules[..],
        container,
    ]
    .concat();
    // Version 2 distinguishes translations made for 32-lane hosts.
    CacheKey::for_version(id, 2, &input)
}

fn read_shader(path: &Path, key: &CacheKey) -> Option<HostShader> {
    let _zone = bogdy_tracy::zone!("shader cache: read");
    let bytes = crate::shader_pack::read(path, key)?;
    let shader = decode(key, &bytes);
    if shader.is_none() {
        // Never unlink by name. A concurrent writer may already have
        // replaced the corrupt entry with a complete one.
        tracing::debug!(path = %path.display(), "shader cache: invalid entry");
    }
    shader
}

impl ShaderCache {
    fn cached_dxil(&self, key: impl FnOnce() -> CacheKey) -> Option<Vec<u8>> {
        let cache = self.disk.get()?;
        let key = key();
        read_shader(&cache.path_for(&key), &key).map(|shader| shader.dxil)
    }

    #[cfg(test)]
    fn cached(
        &self,
        container: &[u8],
        key: impl FnOnce() -> CacheKey,
        translate: impl FnOnce(&[u8]) -> Result<HostShader, String>,
    ) -> Result<HostShader, String> {
        self.cached_with(container, key, None, translate)
    }

    /// [`Self::cached`], reusing on a miss an earlier build's entry that `carry`'s
    /// table vouches for, or with `carry.fresh` translating afresh and noting
    /// the digest.
    fn cached_with(
        &self,
        container: &[u8],
        key: impl FnOnce() -> CacheKey,
        carry: Option<CarryOver<'_>>,
        translate: impl FnOnce(&[u8]) -> Result<HostShader, String>,
    ) -> Result<HostShader, String> {
        let Some(cache) = self.disk.get() else {
            return translate(container);
        };
        let key = key();
        let path = cache.path_for(&key);
        let fresh = carry.as_ref().is_some_and(|c| c.fresh);
        if !fresh && let Some(shader) = read_shader(&path, &key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            tracing::trace!(path = %path.display(), "shader cache: from the cache");
            return Ok(shader);
        }
        let reused = carry
            .as_ref()
            .filter(|_| !fresh)
            .and_then(|c| c.reuse(cache));
        let shader = match reused {
            Some(shader) => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                if self.carried.fetch_add(1, Ordering::Relaxed) == 0 {
                    tracing::info!(
                        "shader cache: translations of an earlier build with the same output kept (digest table)"
                    );
                }
                shader
            }
            None => {
                // Adapted from Whiskey v0.1.1 by @frizzynero (nerofrizzy), GPL-3.0-or-later.
                // A write error must never make the runtime's OnceLock retain a failed
                // translation, or keep offline preparation from checking the pipeline.
                let shader = translate(container)?;
                self.misses.fetch_add(1, Ordering::Relaxed);
                shader
            }
        };
        let bytes = {
            let _zone = bogdy_tracy::zone!("shader cache: encode");
            encode(&key, &shader)
        };
        if fresh && let (Some(c), Some(digest)) = (&carry, payload_digest(&bytes)) {
            lock(&RECORDED).push(((c.entry_id)(), digest));
        }
        if let Err(error) = crate::shader_pack::store(cache, &key, &bytes) {
            self.store_failures.fetch_add(1, Ordering::Relaxed);
            self.warn_write.call_once(|| {
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "shader cache: write failed, using the translation in memory"
                );
            });
        } else {
            tracing::trace!(path = %path.display(), "shader cache: translated and cached");
        }
        Ok(shader)
    }
}

/// What a miss may reuse from earlier builds of this PC.
struct CarryOver<'a> {
    /// Earlier builds whose entries this cache may hold, newest first.
    previous: &'a [[u8; 32]],
    /// This build's digest table for this PC, if it ships one.
    table: Option<&'a Digests>,
    /// The program's key under an earlier build.
    old_key: &'a dyn Fn(&[u8; 32]) -> CacheKey,
    /// The program's name in the table.
    entry_id: &'a dyn Fn() -> [u8; 16],
    /// Translate afresh and note the digest ([`record_digests`]).
    fresh: bool,
}

impl CarryOver<'_> {
    /// The newest earlier entry whose output the table names for this program.
    fn reuse(&self, cache: &Cache) -> Option<HostShader> {
        let want = self.table?.get(&(self.entry_id)())?;
        self.previous.iter().find_map(|old| {
            let key = (self.old_key)(old);
            let path = cache.path_for(&key);
            let bytes = crate::shader_pack::read(&path, &key)?;
            let shader = decode(&key, &bytes)?;
            let same = payload_digest(&bytes) == Some(want);
            tracing::trace!(path = %path.display(), same, "shader cache: entry of an earlier build");
            same.then_some(shader)
        })
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn short(bytes: &[u8]) -> [u8; 16] {
    let hash = blake3::hash(bytes);
    hash.as_bytes()[..16].try_into().expect("16 of 32 bytes")
}

/// The digest of an entry's translation: its bytes without the trailing
/// digest that binds them to their key, so the same translation has the same
/// digest under every build.
fn payload_digest(entry: &[u8]) -> Option<[u8; 16]> {
    let (body, _) = entry.split_last_chunk::<{ blake3::OUT_LEN }>()?;
    Some(short(body))
}

/// The builds this cache has served, in the cache's folder, newest first.
const BUILDS_FILE: &str = "shader-builds.txt";
/// How many earlier builds a miss looks at.
const PREVIOUS_BUILDS: usize = 3;

/// The earlier builds this cache served (read once; this build is noted as the newest).
fn previous_builds(cache: &Cache) -> &'static [[u8; 32]] {
    static PREVIOUS: OnceLock<Vec<[u8; 32]>> = OnceLock::new();
    PREVIOUS.get_or_init(|| note_build(cache.root(), build()))
}

/// Notes `current` as the newest build in `dir`'s list and returns the others,
/// newest first. A list that cannot be read or written is only a lost shortcut.
fn note_build(dir: &Path, current: &[u8; 32]) -> Vec<[u8; 32]> {
    let path = dir.join(BUILDS_FILE);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut previous: Vec<[u8; 32]> = text
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let mut b = [0; 32];
            (l.len() == 64 && l.is_ascii()).then_some(())?;
            for (i, byte) in b.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&l[i * 2..i * 2 + 2], 16).ok()?;
            }
            Some(b)
        })
        .filter(|b| b != current)
        .collect();
    previous.dedup();
    previous.truncate(PREVIOUS_BUILDS);
    let mut out = String::new();
    for b in std::iter::once(current).chain(&previous) {
        out.push_str(&blake3::Hash::from_bytes(*b).to_hex());
        out.push('\n');
    }
    if out != text {
        let tmp = dir.join(format!("{BUILDS_FILE}.{}.tmp", std::process::id()));
        let written = std::fs::write(&tmp, &out).and_then(|()| std::fs::rename(&tmp, &path));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&tmp);
            tracing::debug!(%error, "shader cache: list of builds not written");
        }
    }
    previous
}

/// `prepare-shaders --digests`: translate afresh and note each output's digest.
static RECORDING: AtomicBool = AtomicBool::new(false);
static RECORDED: Mutex<Vec<([u8; 16], [u8; 16])>> = Mutex::new(Vec::new());

/// From now on, translates every program afresh (the cache is still written)
/// and notes its output's digest for [`write_digests`].
pub fn record_digests() {
    RECORDING.store(true, Ordering::Relaxed);
}

/// Writes the digests noted since [`record_digests`] as this build's table for
/// this PC's settings (ship it in `shader-digests/` beside the executable);
/// returns how many programs it names.
pub fn write_digests(path: &Path) -> std::io::Result<usize> {
    let table = Digests::new(std::mem::take(&mut *lock(&RECORDED)));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, table.to_bytes(build()))?;
    Ok(table.entries.len())
}

/// This build's digest table for this PC, if one beside the executable is for it.
fn digests() -> Option<&'static Digests> {
    static TABLE: OnceLock<Option<Digests>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let dir = std::env::current_exe().ok()?.with_file_name("shader-digests");
            let table = Digests::find(&dir, build());
            match &table {
                Some(t) => tracing::info!(programs = t.entries.len(), "shader cache: digest table for this build"),
                None => tracing::debug!(dir = %dir.display(), "shader cache: no digest table for this build and PC"),
            }
            table
        })
        .as_ref()
}

const TABLE_MAGIC: &[u8; 4] = b"VSD1";

/// A build's digest table: for one translator and its settings ([`build`]),
/// the digest of each program's translation ([`payload_digest`]), sorted by
/// program. It names only hashes, nothing of the title.
#[derive(Debug, PartialEq)]
struct Digests {
    entries: Vec<([u8; 16], [u8; 16])>,
}

impl Digests {
    /// Sorted; a program noted with two outputs (it should not be) is left out.
    fn new(mut entries: Vec<([u8; 16], [u8; 16])>) -> Self {
        entries.sort_unstable();
        entries.dedup();
        let mut kept = Vec::with_capacity(entries.len());
        for run in entries.chunk_by(|a, b| a.0 == b.0) {
            if let [one] = run {
                kept.push(*one);
            }
        }
        Digests { entries: kept }
    }

    fn to_bytes(&self, build: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(40 + self.entries.len() * 32);
        out.extend_from_slice(TABLE_MAGIC);
        out.extend_from_slice(build);
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (id, digest) in &self.entries {
            out.extend_from_slice(id);
            out.extend_from_slice(digest);
        }
        out
    }

    /// The table in `bytes` if it is whole, sorted and for `build`.
    fn parse(bytes: &[u8], build: &[u8; 32]) -> Option<Self> {
        let rest = bytes.strip_prefix(TABLE_MAGIC)?;
        let (made_by, rest) = rest.split_first_chunk::<32>()?;
        let (count, rest) = rest.split_first_chunk::<4>()?;
        if made_by != build
            || rest.len() != (u32::from_le_bytes(*count) as usize).checked_mul(32)?
        {
            return None;
        }
        let entries: Vec<([u8; 16], [u8; 16])> = rest
            .chunks_exact(32)
            .map(|e| (e[..16].try_into().unwrap(), e[16..].try_into().unwrap()))
            .collect();
        entries
            .windows(2)
            .all(|w| w[0].0 < w[1].0)
            .then_some(Digests { entries })
    }

    /// The first table in `dir` for `build`.
    fn find(dir: &Path, build: &[u8; 32]) -> Option<Self> {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "vsd"))
            .find_map(|e| Self::parse(&std::fs::read(e.path()).ok()?, build))
    }

    fn get(&self, id: &[u8; 16]) -> Option<[u8; 16]> {
        let i = self.entries.binary_search_by(|e| e.0.cmp(id)).ok()?;
        Some(self.entries[i].1)
    }
}

const MAGIC: &[u8; 4] = b"VSH2";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Bind the complete entry, including its magic, to the requested conversion.
/// A valid shader copied from another variant must also fail verification.
fn entry_digest(key: &CacheKey, body: &[u8]) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(key.as_bytes());
    hash.update(body);
    hash.finalize()
}

/// Little-endian words and length-prefixed lists followed by the digest.
fn encode(key: &CacheKey, s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.half_views.len() as u32);
    for &(slot, dword) in &s.half_views {
        word(&mut out, u32::from(slot));
        word(&mut out, dword);
    }
    word(&mut out, s.half_accesses);
    for n in s.lds_meetings {
        word(&mut out, n);
    }
    word(&mut out, s.constant_reads.len() as u32);
    for &(slot, dword, end, computed) in &s.constant_reads {
        for value in [u32::from(slot), dword, end, computed] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.slot_views.len() as u32);
    for &(slot, entry) in &s.slot_views {
        word(&mut out, u32::from(slot));
        word(&mut out, entry);
    }
    let digest = entry_digest(key, &out);
    out.extend_from_slice(digest.as_bytes());
    out
}

fn decode(key: &CacheKey, bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let (body, digest) = bytes.split_last_chunk::<{ blake3::OUT_LEN }>()?;
    let payload = body.strip_prefix(MAGIC)?;
    if entry_digest(key, body).as_bytes() != digest {
        return None;
    }
    let mut r = Reader(payload);
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    let n = r.word()? as usize;
    let mut half_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        half_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let half_accesses = r.word()?;
    let lds_meetings = [r.word()?, r.word()?];
    let n = r.word()? as usize;
    let mut constant_reads = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        constant_reads.push((u8::try_from(r.word()?).ok()?, r.word()?, r.word()?, r.word()?));
    }
    let n = r.word()? as usize;
    let mut slot_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        slot_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_indexed_views,
        half_views,
        half_accesses,
        lds_meetings,
        constant_reads,
        slot_views,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: PathBuf,
        cache: ShaderCache,
        path: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("bogdy-shader-cache-{name}-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let cache = ShaderCache::new();
            cache.open(root.clone());
            // Compute the original converter's key independently of cache_key().
            let mut input = vec![3; 32];
            input.extend([1, 0]);
            input.extend([7; 32]);
            input.extend(b"container");
            let key = CacheKey::for_version("shader.dxil", 2, &input);
            let path = cache.disk.get().unwrap().path_for(&key);
            Self { root, cache, path }
        }

        fn key() -> CacheKey {
            cache_key(variant_id(false), &[3; 32], true, false, &[7; 32], b"container")
        }

        fn failures(&self) -> u64 {
            self.cache.store_failures.load(Ordering::Relaxed)
        }

        fn load(
            &self,
            translate: impl FnOnce() -> Result<HostShader, String>,
        ) -> Result<HostShader, String> {
            self.cache.cached(b"container", Self::key, |bytes| {
                assert_eq!(bytes, b"container");
                translate()
            })
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn shader() -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: vec![1, 2, 3, 4],
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: vec![2],
            root_srvs: vec![3],
            root_uavs: vec![4],
            root_indexed_views: Vec::new(),
            half_views: vec![(1, 2)],
            half_accesses: 1,
            lds_meetings: [3, 1],
            constant_reads: vec![(1, 2, 3, 4)],
            slot_views: vec![(2, 1)],
        }
    }

    /// A key like [`Fixture::key`] under the build `build`.
    fn key_of(build: &[u8; 32]) -> CacheKey {
        cache_key(
            variant_id(false),
            build,
            true,
            false,
            &[7; 32],
            b"container",
        )
    }

    #[test]
    fn an_update_keeps_earlier_entries_only_with_the_same_output() {
        let fixture = Fixture::new("carry");
        let cache = &fixture.cache;
        let disk = cache.disk.get().unwrap();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        let entry_id = || [5; 16];
        let old_key = |b: &[u8; 32]| key_of(b);
        let get = |table: Option<&Digests>, fresh: bool| {
            let carry = CarryOver {
                previous: &[[1; 32], [2; 32]],
                table,
                old_key: &old_key,
                entry_id: &entry_id,
                fresh,
            };
            cache.cached_with(b"container", Fixture::key, Some(carry), translate)
        };
        // Build [2; 32] cached it; the current build is [3; 32].
        let old = key_of(&[2; 32]);
        let entry = encode(&old, &shader());
        disk.store(&old, &entry).unwrap();
        let digest = payload_digest(&entry).unwrap();
        assert_eq!(
            digest,
            payload_digest(&encode(&Fixture::key(), &shader())).unwrap(),
            "same under every key"
        );

        // No table, or one naming another output or not naming it: translated.
        let other = Digests::new(vec![([5; 16], [0; 16])]);
        let unnamed = Digests::new(vec![([6; 16], digest)]);
        for table in [None, Some(&other), Some(&unnamed)] {
            let _ = std::fs::remove_file(&fixture.path);
            assert_eq!(get(table, false).unwrap(), shader());
        }
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        assert_eq!(cache.carried.load(Ordering::Relaxed), 0);

        // One naming the same output: the entry is kept under the new key.
        let _ = std::fs::remove_file(&fixture.path);
        let right = Digests::new(vec![([5; 16], digest)]);
        assert_eq!(get(Some(&right), false).unwrap(), shader());
        assert_eq!(runs.load(Ordering::Relaxed), 3, "kept without translating");
        assert_eq!(cache.carried.load(Ordering::Relaxed), 1);
        assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));

        // A damaged earlier entry is never kept.
        let _ = std::fs::remove_file(&fixture.path);
        let mut damaged = entry.clone();
        damaged[8] ^= 1;
        std::fs::write(disk.path_for(&old), &damaged).unwrap();
        assert_eq!(get(Some(&right), false).unwrap(), shader());
        assert_eq!(runs.load(Ordering::Relaxed), 4);

        // Fresh translates even with an entry there and notes the digest.
        assert_eq!(get(Some(&right), true).unwrap(), shader());
        assert_eq!(runs.load(Ordering::Relaxed), 5);
        assert!(lock(&RECORDED).contains(&([5; 16], digest)));
    }

    #[test]
    fn the_list_of_builds_keeps_the_newest_first() {
        let fixture = Fixture::new("builds");
        let dir = &fixture.root;
        assert_eq!(note_build(dir, &[1; 32]), Vec::<[u8; 32]>::new());
        assert_eq!(note_build(dir, &[2; 32]), vec![[1; 32]]);
        assert_eq!(
            note_build(dir, &[2; 32]),
            vec![[1; 32]],
            "the same build again"
        );
        assert_eq!(note_build(dir, &[1; 32]), vec![[2; 32]]);
        for b in 3..=6 {
            note_build(dir, &[b; 32]);
        }
        assert_eq!(note_build(dir, &[7; 32]), vec![[6; 32], [5; 32], [4; 32]]);
        // Damaged lines are skipped.
        let path = dir.join(BUILDS_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("zz\n{text}nothex\n")).unwrap();
        assert_eq!(note_build(dir, &[8; 32]), vec![[7; 32], [6; 32], [5; 32]]);
    }

    #[test]
    fn digest_tables_round_trip_and_reject_other_builds() {
        let a = ([1; 16], [2; 16]);
        let b = ([3; 16], [4; 16]);
        let table = Digests::new(vec![b, a, b]);
        assert_eq!(table.entries, vec![a, b], "sorted, one each");
        assert_eq!(table.get(&[3; 16]), Some([4; 16]));
        assert_eq!(table.get(&[2; 16]), None);
        let bytes = table.to_bytes(&[7; 32]);
        assert_eq!(Digests::parse(&bytes, &[7; 32]), Some(table));
        assert_eq!(Digests::parse(&bytes, &[8; 32]), None, "another build");
        assert_eq!(Digests::parse(&bytes[..bytes.len() - 1], &[7; 32]), None);
        let mut unsorted = Digests {
            entries: vec![b, a],
        }
        .to_bytes(&[7; 32]);
        assert_eq!(Digests::parse(&unsorted, &[7; 32]), None);
        unsorted[..4].copy_from_slice(b"VSD0");
        assert_eq!(Digests::parse(&unsorted, &[7; 32]), None);
        // A program noted with two outputs is left out.
        let torn = Digests::new(vec![a, ([1; 16], [5; 16]), b]);
        assert_eq!(torn.entries, vec![b]);
        // Found by extension, the first for this build.
        let fixture = Fixture::new("tables");
        let dir = &fixture.root;
        std::fs::write(dir.join("short.vsd"), b"VSD1").unwrap();
        std::fs::write(dir.join("amd.vsd"), &bytes).unwrap();
        std::fs::write(dir.join("amd.txt"), &bytes).unwrap();
        assert_eq!(
            Digests::find(dir, &[7; 32]).map(|t| t.entries),
            Some(vec![a, b])
        );
        assert_eq!(Digests::find(dir, &[8; 32]), None);
    }

    #[test]
    fn unopened_cache_skips_probes_and_counts_only_requested_open_failure_once() {
        let fixture = Fixture::new("unavailable");
        let blocked = fixture.root.join("blocked");
        std::fs::write(&blocked, b"file").unwrap();
        let cache = ShaderCache::new();
        let no_key = || -> CacheKey { panic!("unexpected cache key computation") };
        assert_eq!(cache.cached_dxil(no_key), None);
        assert_eq!(cache.store_failures.load(Ordering::Relaxed), 0);
        cache.open(blocked.clone());
        cache.open(blocked);
        let result = cache.cached(b"container", no_key, |_| Ok(shader()));
        assert_eq!(result.unwrap(), shader());
        assert_eq!(cache.cached_dxil(no_key), None);
        assert_eq!(cache.store_failures.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn disk_probe_reads_only_the_persisted_variant_without_changing_stats() {
        let fixture = Fixture::new("probe");
        let cache = &fixture.cache;
        assert_eq!(cache.cached_dxil(Fixture::key), None);
        assert!(!fixture.path.exists());
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));
        let normal = variant_id(false);
        let quad = variant_id(true);
        let stripped = postfx_key([7; 32], Strips { dof: true, ..Strips::default() });
        for (id, wave, diagnostics, rules) in [
            (quad, true, false, [7; 32]),
            (normal, false, false, [7; 32]),
            (normal, true, true, [7; 32]),
            (normal, true, false, [8; 32]),
            (normal, true, false, stripped),
        ] {
            let key = || cache_key(id, &[3; 32], wave, diagnostics, &rules, b"container");
            assert_eq!(cache.cached_dxil(key), None);
        }
        let quad_key = || cache_key(quad, &[3; 32], true, false, &[7; 32], b"container");
        let mut masked = shader();
        masked.dxil = vec![8, 9];
        let disk = cache.disk.get().unwrap();
        let key = quad_key();
        disk.store(&key, &encode(&key, &masked)).unwrap();
        assert_eq!(cache.cached_dxil(quad_key), Some(masked.dxil));
        assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));
        // A valid DXIL prefix with truncated metadata is not a usable entry.
        let mut corrupt = encode(&Fixture::key(), &shader());
        corrupt.truncate(corrupt.len() - blake3::OUT_LEN - 1);
        let digest = entry_digest(&Fixture::key(), &corrupt);
        corrupt.extend_from_slice(digest.as_bytes());
        std::fs::write(&fixture.path, &corrupt).unwrap();
        assert_eq!(cache.cached_dxil(Fixture::key), None);
        assert_eq!(std::fs::read(&fixture.path).unwrap(), corrupt);
        assert_eq!(cache.hits.load(Ordering::Relaxed), 0);
        assert_eq!(cache.misses.load(Ordering::Relaxed), 1);
        assert_eq!(fixture.failures(), 0);
        // The gameplay path can still translate again and repair the entry.
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));
        assert_eq!(cache.misses.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn refused_lane_pairs_cannot_reuse_an_older_or_wave64_translation() {
        let fixture = Fixture::new("lane-pairs");
        let cache = &fixture.cache;
        // A loop barrier can require pairing even when no rule by hash applies.
        let key = |build, wave32| {
            cache_key(variant_id(false), &[build; 32], wave32, false, &[0; 32], b"container")
        };
        let previous = || key(1, true);
        let wave64 = || key(2, false);
        let wave32 = || key(2, true);
        for existing in [previous(), wave64()] {
            cache.cached(b"container", || existing, |_| Ok(shader())).unwrap();
        }
        assert_eq!(cache.cached_dxil(wave32), None);
        let refused = cache.cached(b"container", wave32, |_| Err("lane pairs refused".into()));
        assert_eq!(refused.unwrap_err(), "lane pairs refused");
        assert_eq!(cache.cached_dxil(wave32), None);
        assert_eq!(cache.cached_dxil(wave64), Some(shader().dxil));
        assert_eq!(cache.cached_dxil(previous), Some(shader().dxil));
    }

    #[test]
    fn damaged_entries_miss_both_reads_and_rebuild_once() {
        let fixture = Fixture::new("integrity");
        let cache = &fixture.cache;
        let key = Fixture::key();
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        let clean = std::fs::read(&fixture.path).unwrap();
        let (body, digest) = clean.split_last_chunk::<{ blake3::OUT_LEN }>().unwrap();
        assert!(body.starts_with(b"VSH2"));
        let expected = blake3::hash(&[&key.as_bytes()[..], body].concat());
        assert_eq!(digest, expected.as_bytes());

        // All three changes preserve the stage, lengths and list structure.
        let dxil_start = MAGIC.len() + 8; // stage and DXIL length
        assert_eq!(&body[dxil_start..dxil_start + 4], &shader().dxil[..]);
        let last_slot_entry = body.len() - 4;
        for offset in [dxil_start, last_slot_entry, body.len()] {
            let mut damaged = clean.clone();
            damaged[offset] ^= 1;
            std::fs::write(&fixture.path, &damaged).unwrap();
            assert_eq!(cache.cached_dxil(Fixture::key), None);
            assert_eq!(std::fs::read(&fixture.path).unwrap(), damaged);
            assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
            assert_eq!(std::fs::read(&fixture.path).unwrap(), clean);
            assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));
            assert_eq!(fixture.load(|| panic!("expected warm hit")).unwrap(), shader());
        }
        assert_eq!(cache.misses.load(Ordering::Relaxed), 4);
        assert_eq!(cache.hits.load(Ordering::Relaxed), 3);
        assert_eq!(fixture.failures(), 0);
    }

    #[test]
    fn valid_base_and_quad_entries_cannot_be_swapped() {
        let fixture = Fixture::new("swapped");
        let cache = &fixture.cache;
        let disk = cache.disk.get().unwrap();
        let quad = || cache_key(variant_id(true), &[3; 32], true, false, &[7; 32], b"container");
        let mut masked = shader();
        masked.dxil[0] ^= 1;
        let base_bytes = encode(&Fixture::key(), &shader());
        let quad_bytes = encode(&quad(), &masked);
        assert_eq!(decode(&Fixture::key(), &base_bytes), Some(shader()));
        assert_eq!(decode(&quad(), &quad_bytes), Some(masked.clone()));
        disk.store(&Fixture::key(), &quad_bytes).unwrap();
        disk.store(&quad(), &base_bytes).unwrap();
        assert_eq!(cache.cached_dxil(Fixture::key), None);
        assert_eq!(cache.cached_dxil(quad), None);
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        let rebuilt = cache.cached(b"container", quad, |_| Ok(masked.clone())).unwrap();
        assert_eq!(rebuilt, masked);
        assert_eq!(cache.cached_dxil(Fixture::key), Some(shader().dxil));
        assert_eq!(cache.cached_dxil(quad), Some(masked.dxil));
        assert_eq!(cache.misses.load(Ordering::Relaxed), 2);
        assert_eq!(cache.hits.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn truncated_and_legacy_entries_are_rejected() {
        let key = Fixture::key();
        let mut bytes = encode(&key, &shader());
        for end in 0..bytes.len() {
            assert!(decode(&key, &bytes[..end]).is_none(), "length {end}");
        }
        bytes.truncate(bytes.len() - blake3::OUT_LEN);
        bytes[..4].copy_from_slice(b"VSH1");
        assert!(decode(&key, &bytes).is_none());
        // Even a matching digest cannot make an unsupported format valid.
        let digest = entry_digest(&key, &bytes);
        bytes.extend_from_slice(digest.as_bytes());
        assert!(decode(&key, &bytes).is_none());
    }

    #[test]
    fn failed_publication_keeps_the_shader_and_retries_after_recovery() {
        let fixture = Fixture::new("blocked");
        // A regular file blocks creation of the shard even as administrator.
        let shard = fixture.path.parent().unwrap();
        std::fs::write(shard, b"blocked").unwrap();
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(fixture.failures(), 1);
        assert_eq!(fixture.cache.cached_dxil(Fixture::key), None);
        assert_eq!(
            fixture.load(|| Err("validation failed".into())).unwrap_err(),
            "validation failed"
        );
        assert_eq!(std::fs::read(shard).unwrap(), b"blocked");
        assert_eq!(fixture.failures(), 1);
        std::fs::remove_file(shard).unwrap();
        // The temporary file can now be written, but rename cannot replace a directory.
        std::fs::create_dir_all(&fixture.path).unwrap();
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(fixture.failures(), 2);
        assert_eq!(fixture.cache.cached_dxil(Fixture::key), None);
        std::fs::remove_dir(&fixture.path).unwrap();
        assert_eq!(std::fs::read_dir(shard).unwrap().count(), 0);
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(
            std::fs::read(&fixture.path).unwrap(),
            encode(&Fixture::key(), &shader())
        );
        assert_eq!(fixture.load(|| panic!("expected a hit")).unwrap(), shader());
        assert_eq!(fixture.cache.cached_dxil(Fixture::key), Some(shader().dxil));
        assert_eq!(fixture.failures(), 2);
    }

    #[test]
    fn invalid_entries_are_replaced_only_after_translation_succeeds() {
        let fixture = Fixture::new("corrupt");
        let mut corrupt = encode(&Fixture::key(), &shader());
        corrupt.pop();
        std::fs::create_dir_all(fixture.path.parent().unwrap()).unwrap();
        std::fs::write(&fixture.path, &corrupt).unwrap();
        assert_eq!(
            fixture.load(|| Err("bad shader".into())).unwrap_err(),
            "bad shader"
        );
        assert_eq!(std::fs::read(&fixture.path).unwrap(), corrupt);
        assert_eq!(fixture.load(|| Ok(shader())).unwrap(), shader());
        assert_eq!(fixture.load(|| panic!("expected repair")).unwrap(), shader());
    }

    #[test]
    fn concurrent_misses_return_whole_shaders_and_leave_one_readable_entry() {
        let fixture = Fixture::new("writers");
        // Both callers must have missed before either can publish.
        let translated = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    let result = fixture.load(|| {
                        translated.wait();
                        Ok(shader())
                    });
                    assert_eq!(result.unwrap(), shader());
                });
            }
        });
        assert_eq!(fixture.load(|| panic!("expected a hit")).unwrap(), shader());
        let shard = fixture.path.parent().unwrap();
        assert_eq!(std::fs::read_dir(shard).unwrap().count(), 1);
    }

    #[test]
    fn only_a_stripped_program_gets_a_key_of_its_own() {
        let none = Strips::default();
        // Nothing left out: the key part is the rules' own, as before the strips existed.
        assert_eq!(postfx_key([7; 32], none), [7; 32]);
        assert_eq!(postfx_key([0; 32], none), [0; 32]);
        let keys = [
            postfx_key([7; 32], Strips { vignette: true, ..none }),
            postfx_key([7; 32], Strips { gradient: true, ..none }),
            postfx_key([7; 32], Strips { dof: true, ..none }),
            postfx_key([7; 32], Strips { heat_haze: true, ..none }),
            postfx_key([7; 32], Strips { vignette: true, gradient: true, ..none }),
            postfx_key([7; 32], Strips { vignette: true, gradient: true, dof: true, heat_haze: true }),
        ];
        for (n, key) in keys.iter().enumerate() {
            assert_ne!(*key, [7; 32]);
            assert!(keys[n + 1..].iter().all(|other| other != key));
        }
        // And of the rules too.
        assert_ne!(postfx_key([8; 32], Strips { vignette: true, ..none }), keys[0]);
    }

    #[test]
    fn each_effect_left_out_is_its_own_strip() {
        let none = Strips::default();
        // Every effect kept, as by default: nothing is left out.
        assert_eq!(strips_of(true, true, true, true), none);
        assert!(!strips_of(true, true, true, true).any());
        assert_eq!(strips_of(false, true, true, true), Strips { dof: true, ..none });
        assert_eq!(strips_of(true, false, true, true), Strips { vignette: true, ..none });
        assert_eq!(strips_of(true, true, false, true), Strips { gradient: true, ..none });
        assert_eq!(strips_of(true, true, true, false), Strips { heat_haze: true, ..none });
        assert_eq!(
            strips_of(false, false, false, false),
            Strips { vignette: true, gradient: true, dof: true, heat_haze: true }
        );
    }
}
