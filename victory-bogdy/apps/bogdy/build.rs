//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), and compiles the replacement shaders.
//!
//! The replacement shaders (`shaders/replace/`, its `README.md`) are loaded
//! by the layer from `target/shader-replace/`, compiled. They are compiled
//! here so that no build of the program leaves them out or behind their
//! sources: each `<16 hex>.<stage>.hlsl` into `<16 hex>.<stage>.dxil` when
//! that is missing or older than the source or than any include (`*.hlsli`,
//! `*.h` under `shaders/`); and a `.views` or `.interface` file beside a
//! source is copied beside the output. A file that fails, or is misnamed,
//! fails the build.
//!
//! The compiler is dxc: the one `DXC` names, else on a Windows host the
//! newest of the Windows Kits, else `dxc` on the path. Flags: `-O3` (dxc's
//! default, stated), plus a separate -Od tiled-shadow variant for affected
//! Blackwell drivers. Validation is on and also writes the container's hash
//! (native D3D12 refuses a container without one outside developer mode);
//! `-Qstrip_reflect` drops the reflection part, which no runtime reads.
//!
//! The script runs again when anything under `shaders/` changes, and when
//! the output folder does: a compiled file taken out of it (to see a fault
//! go with a replacement) is put back by the next build. A build that
//! wrote into that folder is therefore followed by one more run of the
//! script, which writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

#[path = "build_support/shader_output.rs"]
mod shader_output;
#[allow(dead_code)]
#[path = "../../crates/bogdy-gpu/src/branding.rs"]
mod branding;

// VIctory Bogdy: the VI icon as the program's resource 1.
fn icon_resource() {
    use std::path::PathBuf;
    println!("cargo:rerun-if-changed=../../crates/bogdy-gpu/src/branding.rs");
    println!("cargo:rerun-if-changed=../../crates/bogdy-gpu/assets/bogdy-vi.ico");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let icon = out.join("bogdy-vi.ico");
    std::fs::write(&icon, branding::icon_file()).expect("write original project icon");
    let script = out.join("bogdy-icon.rc");
    std::fs::write(
        &script,
        format!(
            "1 ICON \"{}\"\n",
            icon.display().to_string().replace('\\', "/")
        ),
    )
    .expect("write icon resource script");
    let resource = out.join("bogdy-icon.res");
    let rc = resource_compiler().expect("Windows SDK rc.exe is required for the application icon");
    let result = std::process::Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&script)
        .output()
        .expect("start Windows resource compiler");
    assert!(
        result.status.success(),
        "icon resource compilation failed: {} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    println!("cargo:rustc-link-arg-bins={}", resource.display());
}

fn resource_compiler() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Some(path) = std::env::var_os("RC")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    if let Some(path) = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join("rc.exe"))
            .find(|p| p.is_file())
    }) {
        return Some(path);
    }
    let mut roots = Vec::new();
    if let Some(sdk) = std::env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk));
    }
    if let Some(programs) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(PathBuf::from(programs).join("Windows Kits/10"));
    }
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root.join("bin")) else {
            continue;
        };
        let mut versions: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        versions.sort();
        if let Some(path) = versions
            .into_iter()
            .rev()
            .map(|p| p.join("x64/rc.exe"))
            .find(|p| p.is_file())
        {
            return Some(path);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_support/shader_output.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPropioV2");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoHuesosV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoLadoV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoLectorV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPosadoV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoModoV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoManosV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoBocaV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoCaraV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoLuzV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPruebaV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoBrisaV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoLlanoV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoRatonV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoCamaraNuestraV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoCamaraV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoOjosV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPrimeraV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoRayosV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoModeloV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoModeloEstadoV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoArmaV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoArmaModeloV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoHuecosV1");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoModeloV2");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoModeloEstadoV2");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPropioV3");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoPosadoV2");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoLectorV2");
        println!("cargo:rustc-link-arg-bins=/EXPORT:DibujoBocaV2");
        icon_resource();
        // Bogdy Menu's handshake (src/menu_exports.rs), looked up by name.
        println!("cargo:rustc-link-arg-bins=/EXPORT:bogdy_engine_menu_open");
        println!("cargo:rustc-link-arg-bins=/EXPORT:bogdy_menu_hold");
        // V3.0: the settings exports (docs/settings-v3.md), for Bogdy Menu's Engine page.
        for name in ["bogdy_setting_schema", "bogdy_setting_list", "bogdy_setting_get", "bogdy_setting_set"] {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{name}");
        }
    }
    replacements();
    build_id();
}

/// Embeds `BOGDY_BUILD_ID` (set by a release build to the commit and a
/// per-build nonce; `dev` otherwise) as `BUILD_ID` in `main.rs`. The
/// release script looks for that exact text in the executable it packages,
/// so it cannot ship an executable left over from an earlier build.
fn build_id() {
    println!("cargo:rerun-if-env-changed=BOGDY_BUILD_ID");
    let id = std::env::var("BOGDY_BUILD_ID").ok().filter(|v| !v.is_empty());
    println!("cargo:rustc-env=BOGDY_BUILD_ID={}", id.as_deref().unwrap_or("dev"));
}

/// A replacement's stage names and dxc's target profiles.
const STAGES: [(&str, &str); 4] = [("compute", "cs_6_6"), ("pixel", "ps_6_6"), ("vertex", "vs_6_6"), ("mesh", "ms_6_6")];

/// The target profile of a file named `<16 hex>.<stage>` (without its
/// extension); `None` for any other name.
fn profile(name: &str) -> Option<&'static str> {
    let (hash, stage) = name.split_once('.')?;
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    STAGES.iter().find(|(s, _)| *s == stage).map(|(_, p)| *p)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The newest include under `dir`, by modification time.
fn newest_include(dir: &Path, newest: &mut Option<SystemTime>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            newest_include(&path, newest);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("hlsli" | "h")) {
            *newest = (*newest).max(modified(&path));
        }
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// One file compiled; written beside the output and renamed, so a reader
/// never sees half a file, and on failure the old output stays.
fn compile(dxc: &Path, from: &Path, to: &Path, profile: &str, opt: &str, defines: &[&str]) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    let mut command = Command::new(dxc);
    command.args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", opt, "-Qstrip_reflect"]);
    for define in defines {
        command.args(["-D", &format!("{define}=1")]);
    }
    let run = command
        .arg(from)
        .arg("-Fo")
        .arg(&part)
        .output()
        .map_err(|e| format!("dxc ({}) did not start: {e}; name the compiler in DXC", dxc.display()))?;
    if !run.status.success() {
        return Err(format!("{}:\n{}", from.display(), String::from_utf8_lossy(&run.stderr)));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// The loader checks beside the executable and two directories above it.
/// Only the usual `target/<triple>/<profile>` layout reaches the packager's
/// shader folder that way. Stage the same files beside other Cargo builds.
fn stage_replacements(out: &Path, built: &[PathBuf], variants: &[(&str, Vec<PathBuf>)]) {
    let cargo_out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    // <profile>/build/bogdy-<hash>/out
    let Some(bin) = cargo_out.ancestors().nth(2)
        .filter(|p| p.ends_with("build")).and_then(Path::parent) else {
        println!("cargo:warning=Cannot locate the profile folder from {}", cargo_out.display());
        return;
    };
    if bin.ancestors().nth(2) == out.parent() {
        return;
    }
    let dir = bin.join(out.file_name().expect("shader output folder name"));
    println!("cargo:rerun-if-changed={}", dir.display());
    let stage = |dir: &Path, files: &[PathBuf]| {
        if !shader_output::stage(dir, files).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            println!("cargo:warning=Leaving custom shader folder intact: {}", dir.display());
            return false;
        }
        true
    };
    if stage(&dir, built) {
        let sidecar = out.join("nvidia-od").join("191ecaed66eea3b1.compute.dxil");
        if sidecar.is_file() {
            stage(&dir.join("nvidia-od"), &[sidecar]);
        }
        for (folder, files) in variants {
            stage(&dir.join(folder), files);
        }
    }
}

// The output directory is locked across builds. Within a build every job
// owns a distinct destination (and staging file). Limit parallel DXC memory
// use even on large machines, and keep cargo -j1 serial.
fn compile_pending(jobs: Vec<(&Path, PathBuf, &str, &str, &[&str])>, failed: &mut Vec<String>) {
    if jobs.is_empty() {
        return;
    }
    let compiler = dxc();
    let workers = std::env::var("NUM_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 4)
        .min(jobs.len());
    let queue = std::sync::Mutex::new(jobs.into_iter());
    let worker = || {
        std::iter::from_fn(|| queue.lock().unwrap().next())
            .filter_map(|(from, to, profile, opt, define)| compile(&compiler, from, &to, profile, opt, define).err())
            .collect::<Vec<_>>()
    };
    std::thread::scope(|scope| {
        let others: Vec<_> = (1..workers).map(|_| scope.spawn(worker)).collect();
        failed.extend(worker());
        for handle in others {
            failed.extend(handle.join().unwrap());
        }
    });
    failed.sort_unstable();
}

/// The switchable forms of the AMD replacements: the folder each is compiled into (inside the set's folder) and
/// the define that selects the form in the HLSL. `BOGDY_RT_CAND_CAP=0` reads `rt-uncapped` (no 4095-candidate
/// stop in the ray query loops); `BOGDY_SHADOW_TILE_MERGE=1` reads `shadow-merge` (both Wave32 halves of a
/// local shadow tile decide together). V2.8: `BOGDY_RT_HIT_GUARD=1` reads `hit-guard` (what only a committed
/// triangle hit has is read behind the hit test; ported from vodka-rdna 14e5066) and, with `BOGDY_RT_CAND_CAP=0`
/// too, `rt-uncapped-hit-guard` (both defines). A form is compiled for a source that names all of its defines.
/// The layer's `shader_replace.rs` names the same folders.
const AMD_VARIANTS: [(&str, &[&str]); 4] = [
    ("rt-uncapped", &["AMD_VARIANT_NO_CAND_CAP"]),
    ("shadow-merge", &["AMD_VARIANT_SHADOW_TILE_MERGE"]),
    ("hit-guard", &["AMD_VARIANT_HIT_GUARD"]),
    ("rt-uncapped-hit-guard", &["AMD_VARIANT_NO_CAND_CAP", "AMD_VARIANT_HIT_GUARD"]),
];

/// V3.1: AMD programs that a switch adds to the set (`shaders/replace-amd-<folder>` compiled into
/// `shader-replace-amd\<folder>`). `lod-depth`: the 13 LOD crossfade pixel programs of PR #403 (DominickDuh), the
/// dither drop as a depth reject instead of `discard`; read only with `BOGDY_LOD_DEPTH_REJECT=1` (shader_replace.rs).
const AMD_ADDED_SETS: [&str; 1] = ["lod-depth"];

/// V3.1 Deluxe: a second form of an added set's programs: the set, the folder the form is compiled into and its
/// define. `lod-whole`: the LOD crossfade programs without any rejection (no depth reject, no `discard`), which
/// RX 7000 cards use (`BOGDY_RDNA3_LOD_WHOLE`, shader_replace.rs; #490).
const AMD_ADDED_FORMS: [(&str, &str, &[&str]); 1] = [("lod-depth", "lod-whole", &["AMD_VARIANT_LOD_WHOLE"])];

fn replacements() {
    // upstream's set (NVIDIA and other cards) and, VIctory Bogdy, the AMD set
    // (shaders/replace-amd, our V2.1/V2.2 replacements for the 1,000,000-view heap).
    replacements_in("replace", "shader-replace");
    replacements_in("replace-amd", "shader-replace-amd");
}

fn replacements_in(set: &str, out_name: &str) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let shaders = repo.join("shaders");
    let sources = shaders.join(set);
    let out = repo.join("target").join(out_name);
    println!("cargo:rerun-if-changed={}", shaders.display());
    println!("cargo:rerun-if-changed={}", out.display());
    println!("cargo:rerun-if-env-changed=DXC");
    let Ok(entries) = std::fs::read_dir(&sources) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    // Debug, release and cross-target builds share this output, even with
    // separate Cargo target directories. Serialize the freshness check and
    // publication so another build cannot rename the same DXC staging file.
    let guard = std::fs::File::options().create(true).truncate(false).read(true).write(true)
        .open(repo.join("target").join("shader-replace.lock"))
        .expect("open shader replacement build lock");
    guard.lock().expect("lock shader replacement outputs");
    let mut include = None;
    newest_include(&shaders, &mut include);
    let mut jobs: Vec<(&Path, PathBuf, &str, &str, &[&str])> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut built = Vec::new();
    let mut variant_built: Vec<(&str, Vec<PathBuf>)> = Vec::new();
    for path in &files {
        let (Some(name), Some(kind)) =
            (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if !matches!(kind, "hlsl" | "views" | "interface") {
            continue;
        }
        let Some(profile) = profile(name) else {
            failed.push(format!("{}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.{kind}", path.display()));
            continue;
        };
        let from = modified(path);
        let extension = if kind == "hlsl" { "dxil" } else { kind };
        let to = out.join(format!("{name}.{extension}"));
        built.push(to.clone());
        if kind != "hlsl" {
            if modified(&to) < from
                && let Err(e) = std::fs::copy(path, &to)
            {
                failed.push(format!("{}: {e}", to.display()));
            }
            continue;
        }
        let fresh = |to: &Path| modified(to).is_some_and(|made| Some(made) >= from && Some(made) >= include);
        if !fresh(&to) {
            jobs.push((path.as_path(), to, profile, "-O3", &[]));
        }
        if name == "191ecaed66eea3b1.compute" {
            let dir = out.join("nvidia-od");
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            println!("cargo:rerun-if-changed={}", dir.display());
            let od = dir.join(format!("{name}.dxil"));
            if !fresh(&od) {
                jobs.push((path.as_path(), od, profile, "-Od", &[]));
            }
        }
        // VIctory Bogdy, AMD set only: a program with a switchable form is compiled once more with its
        // define, into a folder of its own that the layer reads when the switch asks (shader_replace.rs).
        if set == "replace-amd"
            && let Ok(text) = std::fs::read_to_string(path)
        {
            for (folder, defines) in AMD_VARIANTS {
                if !defines.iter().all(|define| text.contains(define)) {
                    continue;
                }
                let dir = out.join(folder);
                std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
                println!("cargo:rerun-if-changed={}", dir.display());
                let variant = dir.join(format!("{name}.dxil"));
                match variant_built.iter_mut().find(|(f, _)| *f == folder) {
                    Some((_, files)) => files.push(variant.clone()),
                    None => variant_built.push((folder, vec![variant.clone()])),
                }
                if !fresh(&variant) {
                    jobs.push((path.as_path(), variant, profile, "-O3", defines));
                }
            }
        }
    }
    // V3.1, AMD set only: programs that only a switch adds (not forms of a usual program). Their sources live in
    // shaders/<set>-<folder> so the usual set never picks them up; they are compiled into <out>\<folder>.
    let added_sources: Vec<(&str, Vec<PathBuf>)> = if set == "replace-amd" {
        AMD_ADDED_SETS
            .iter()
            .filter_map(|folder| {
                let entries = std::fs::read_dir(shaders.join(format!("{set}-{folder}"))).ok()?;
                let mut added: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                added.sort();
                Some((*folder, added))
            })
            .collect()
    } else {
        Vec::new()
    };
    {
        let usual = added_sources.iter().map(|(set, added)| (*set, added, &[] as &[&str]));
        let forms = added_sources.iter().flat_map(|(set, added)| {
            AMD_ADDED_FORMS.iter().filter(move |form| form.0 == *set).map(move |form| (form.1, added, form.2))
        });
        for (folder, added, defines) in usual.chain(forms) {
            let dir = out.join(folder);
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            println!("cargo:rerun-if-changed={}", dir.display());
            let mut outputs = Vec::new();
            for path in added {
                let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                if path.extension().and_then(|e| e.to_str()) != Some("hlsl") {
                    continue;
                }
                let Some(profile) = profile(name) else {
                    failed.push(format!("{}: not named <16 hex digits>.<stage>.hlsl", path.display()));
                    continue;
                };
                let from = modified(path);
                let to = dir.join(format!("{name}.dxil"));
                if !modified(&to).is_some_and(|made| Some(made) >= from && Some(made) >= include) {
                    jobs.push((path.as_path(), to.clone(), profile, "-O3", defines));
                }
                outputs.push(to);
            }
            variant_built.push((folder, outputs));
        }
    }
    compile_pending(jobs, &mut failed);
    assert!(failed.is_empty(), "replacement shaders:\n{}", failed.join("\n"));
    stage_replacements(&out, &built, &variant_built);
}
