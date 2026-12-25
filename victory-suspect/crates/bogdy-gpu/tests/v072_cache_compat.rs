//! Release guard for v0.7.2 (VODKA eeb86ae, brought with 8ae22b0). VIctory Suspect pins its own values:
//! those of its first v1.0.2 delivery (2fc13b2), so a later port that moves a cache input fails here.
//! Pins taken anew after the VODKA 0.7.7 port (v1.1Beta): `translator`, `warm identity`, `root
//! signature and blob inputs` (static-only root signature 1.1, 75441f2) and
//! `replacement sources and compiler options` moved with 0.7.7 (new translation keys, one
//! translation and preparation on updating), and 6f225b64 is new in 0.7.7 (our DXC's bytes).
//! The switch rename to SUSPECT_ (v1.1Beta) moved again every pin whose sources name a switch
//! (only the names changed): the same single translation on updating.
//! Pins taken anew after the VODKA 0.8.0 port (v1.2): `translator` (0.8.0's translation), `per-program rules`
//! (new `by_hash` tables), `replacement sources and compiler options` (14 replacement shaders changed) and the
//! SHA-256 of those same 14 `.dxil`. Every other pin (warm identity, keys, root signature, blobs, samplers) is unchanged.
//! Run after building bogdy with the release DXC.
//! Set SUSPECT_SHADER_REPLACE_DIR to check a staged package instead of the build tree.
//! Before building, use `-- --skip shipped_replacements` to check just the source invariants.
//! A new executable still changes the manifest identity. These checks guard the
//! formats and key inputs, not actual driver acceptance or a warm launch.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

include!("../src/retired_shaders.rs");

const SHADER: &str = include_str!("../src/shader_cache.rs");
const MANIFEST: &str = include_str!("../src/pipeline/manifest.rs");
const BLOBS: &str = include_str!("../src/pipeline/blobs.rs");
const CREATED: &str = include_str!("../src/pipeline/created.rs");
const SAMPLERS: &str = include_str!("../src/pipeline/samplers.rs");
const MAKE: &str = include_str!("../src/pipeline/make.rs");
const HOST: &str = include_str!("../src/pipeline/host.rs");

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
}

#[test]
fn disk_formats() {
    for (source, declaration) in [
        (SHADER, r#"const MAGIC: &[u8; 4] = b"VSH5";"#),
        (SHADER, "CacheKey::for_version(id, 2, &input)"),
        (
            MANIFEST,
            r#"const FILE_PREFIX: &str = "warm-manifest-v2-";"#,
        ),
        (MANIFEST, r#"const MAGIC: &[u8; 8] = b"VICMAN02";"#),
        (MANIFEST, r#"const VERSION: &[u8] = b"warm-manifest-v2";"#),
        (MANIFEST, "const IDENTITY: usize = 32;"),
        (MANIFEST, "const HEADER: usize = MAGIC.len() + IDENTITY;"),
        (MANIFEST, "const RECORD: usize = 32;"),
        (BLOBS, r#"const TAG: &[u8; 8] = b"VICBLOB1";"#),
        (BLOBS, "const HEADER: usize = 8 + 8 + 16;"),
        (CREATED, r#"const TAG: &[u8; 8] = b"VICPSOS1";"#),
        (CREATED, r#"const SHADERS_TAG: &[u8; 8] = b"VICPSHD1";"#),
        (
            CREATED,
            r#"const STAGES: [&str; 8] = ["vertex", "pixel", "domain", "hull", "geometry", "compute", "amplification", "mesh"];"#,
        ),
        (SAMPLERS, "const GENERATION: u32 = 1;"),
        (
            HOST,
            "Version: windows::Win32::Graphics::Direct3D12::D3D_ROOT_SIGNATURE_VERSION_1_1,",
        ),
    ] {
        assert!(
            source.lines().any(|line| line.trim() == declaration),
            "changed v0.7.2 declaration: {declaration}"
        );
    }
    let key = bogdy_pipeline::CacheKey::for_version("shader.dxil", 2, b"v072");
    assert_eq!(
        key.to_hex(),
        "0c0ea0fe3bb6cd93cb1ae92edfbc83b044a9e31106b0912894c3b327ae465a83"
    );
}

// Conservative source snapshots. Normalize checkout line endings and frame
// inputs separately so moving bytes from one input to the next is visible.
fn pin(label: &str, inputs: impl IntoIterator<Item = impl AsRef<str>>, expected: &str) {
    let mut hash = blake3::Hasher::new();
    for input in inputs {
        let text = input.as_ref().replace("\r\n", "\n");
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    let actual = hash.finalize().to_hex();
    assert_eq!(actual.as_str(), expected, "{label} changed since v0.7.2");
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            paths.extend(files(&entry.path()));
        } else {
            paths.push(entry.path());
        }
    }
    paths.sort();
    paths
}

#[test]
fn translation_inputs() {
    // build() hashes both the translator and shader_cache.rs itself.
    pin(
        "translator",
        bogdy_shader::sources().iter().copied().chain([SHADER]),
        "caa09f7f5dfc26d1336b00439797d5cf6b774bd691488b0d7278ab715ccdeacf",
    );
    // Per-program rules are deliberately excluded from sources().
    let src = repo().join("crates/bogdy-shader/src/emit");
    let rules = files(&src.join("by_hash"))
        .into_iter()
        .filter(|path| {
            path.extension().is_some_and(|e| e == "rs")
                && !path.ends_with("reflection_tests.rs")
                && !path.ends_with("sun_tile_tests.rs")
        })
        .chain([src.join("sites/table.rs")])
        .map(|path| fs::read_to_string(path).unwrap());
    pin(
        "per-program rules",
        rules,
        "997937fa90b925d779ef169cf9e453305caba73869bb8c45507ed362594e16e1",
    );
}

// The private key builders have no single version number. Limit the snapshots
// to the relevant sections so e.g. changing the worker queue stays possible.
fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let from = source
        .find(start)
        .unwrap_or_else(|| panic!("missing {start}"));
    source[from..]
        .split_once(end)
        .unwrap_or_else(|| panic!("missing {end} after {start}"))
        .0
        .trim_end_matches('\r')
}

#[test]
fn pipeline_keys() {
    pin(
        "warm identity",
        [
            section(MANIFEST, "impl Parts {", "fn exe_hash()"),
            section(
                include_str!("../src/shader_replace.rs"),
                "pub(crate) fn identity()",
                "fn folder()",
            ),
        ],
        "1bea7c85640c10ab69132fe5e9b064b4962b1451505f2bbf6471afa39786294d",
    );
    pin(
        "pipeline keys",
        [
            section(MAKE, "pub(crate) fn key_of", "\n}"),
            section(MAKE, "fn quad_key(", "\n}"),
            section(BLOBS, "pub(crate) fn name(", "\n}"),
            section(BLOBS, "fn path_of(", "\n}"),
            section(CREATED, "const FILE:", "const STAGES:").trim(),
            section(HOST, "pub(crate) fn describe(", "#[cfg(test)]"),
        ],
        "da18a23c96a1a7b0de75bc4a59cf12b788a5a72117003a08a6b8633f0f2440ec",
    );
    // Stage selection, shared SRVs and descriptor flags affect the serialized
    // root even before the first root parameter is pushed. Start at fn build(
    // because HostPipeline::new intentionally routes only the two NVIDIA
    // sun-tile compute shaders to lean=true without altering fn build or any
    // other pipeline's root signature or blob key.
    pin(
        "root signature and blob inputs",
        [
            section(HOST, "const RECTANGLES:", "pub(crate) struct Stage"),
            section(HOST, "pub(crate) fn table_srv_range_flags(", "\n}"),
            section(HOST, "fn build(", "let make = |desc:"),
            section(HOST, "fn code_bytes", "\n#[cfg(test)]"),
        ],
        "b73696c118842443d9c5424ca26adc84d3bb230eb236c787a5e912e267b72c90",
    );
    // Include the conversion both to and from sampler words, as well as
    // the ordered table and the places appended to the serialized root.
    pin(
        "static sampler encoding",
        [section(SAMPLERS, "type Words =", "\n#[cfg(test)]")],
        "d93adc5a379986f74f0adceec1f9cbf24cc2384c01fde1423bb9f0ff35937bbf",
    );
    // Identical keys still miss if the host bucket or payload format moves.
    pin(
        "pipeline blob directory and payload",
        [
            section(
                BLOBS,
                "pub fn use_pipeline_cache(",
                "pub(crate) fn save_created(",
            ),
            section(BLOBS, "const TAG:", "fn hex_pair("),
        ],
        "5fd62137430a8b0d9804e5d61106493350da9db0e39b9e329d18a59fd6d8c074",
    );
}

#[test]
fn replacement_inputs() {
    // A stale build tree must not hide a source edit, addition or removal.
    let dir = repo().join("shaders/replace");
    let sources = files(&dir)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e != "md"))
        .flat_map(|path| {
            [
                path.strip_prefix(&dir)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/"),
                fs::read_to_string(path).unwrap(),
            ]
        });
    let build = include_str!("../../../apps/bogdy/build.rs");
    pin(
        "replacement sources and compiler options",
        sources.chain([
            section(build, "const STAGES:", "fn modified(").to_owned(),
            section(build, "fn compile(", "fn stage_replacements(").to_owned(),
            section(build, "fn replacements()", "compile_pending(jobs,").to_owned(),
        ]),
        "19d05c56a08a5502a2917a27c2f6ee81b5255f7bb410f5a10bfd9a760d7f61e0",
    );
}

// bogdy-gpu has no SHA-256 dependency. Use one batch of the platform's
// checksum tool, with file names passed as data, never as shell code.
fn sha256(dir: &Path, names: &[String]) -> Vec<String> {
    #[cfg(windows)]
    let output = Command::new("powershell.exe")
        .current_dir(dir)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"$ErrorActionPreference = 'Stop'
            foreach ($name in $env:SUSPECT_HASH_FILES.Split('|')) {
                (Get-FileHash -LiteralPath $name -Algorithm SHA256).Hash.ToLowerInvariant()
            }"#,
        ])
        .env("SUSPECT_HASH_FILES", names.join("|"))
        .output()
        .unwrap();
    #[cfg(not(windows))]
    let output = Command::new("sha256sum")
        .current_dir(dir)
        .arg("--")
        .args(names)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hashes: Vec<_> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| line.split_whitespace().next().unwrap().to_owned())
        .collect();
    assert_eq!(hashes.len(), names.len());
    hashes
}

#[test]
fn shipped_replacements() {
    let package = std::env::var_os("SUSPECT_SHADER_REPLACE_DIR");
    let dir = package
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| repo().join("target/shader-replace"));
    assert!(
        dir.is_dir(),
        "missing {}: build bogdy first or set SUSPECT_SHADER_REPLACE_DIR to a staged shader-replace folder",
        dir.display()
    );
    let expected: BTreeMap<_, _> = SHA256SUMS
        .lines()
        .map(|line| {
            let (digest, name) = line.split_once("  ").unwrap();
            (name, digest)
        })
        .collect();
    assert_eq!(expected.len(), 183);
    let mut names = Vec::new();
    for path in files(&dir) {
        let name = path
            .strip_prefix(&dir)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "dxil" | "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs"
        ) {
            continue;
        }
        // apps/bogdy builds retired shaders too. Only the packager excludes them.
        if package.is_none() && RETIRED.contains(&stem) {
            continue;
        }
        assert!(
            expected.contains_key(name.as_str()),
            "unexpected replacement: {name}"
        );
        names.push(name);
    }
    names.sort();
    for name in expected.keys() {
        assert!(
            names.binary_search_by(|s| s.as_str().cmp(name)).is_ok(),
            "missing replacement: {name}"
        );
    }
    for (name, digest) in names.iter().zip(sha256(&dir, &names)) {
        assert_eq!(
            digest,
            expected[name.as_str()],
            "v0.7.2 SHA-256 mismatch: {name}"
        );
    }
}

// VIctory Suspect: the shader-replace folder of its first v1.0.2 delivery (engine 2fc13b21),
// the same 182 names as VODKA's published v0.7.2 package; Suspect's own DXC build gives other bytes.
const SHA256SUMS: &str = "\
de3daa9ed4448c0a306cff3dc79f18f15428899816ecbdde098fea1123be51bd  002e93a6cc2aa355.compute.dxil
6966a9bf74af8a97bd952c3130005f3454dd7bbd10531dcb146c7825ef1fa9b4  002e93a6cc2aa355.compute.interface
0694d3cf4d668885086090694e2df4e54acd1b50ec8faba2c91b3738da7bc890  002e93a6cc2aa355.compute.views
3c8229cb935c48aac4aa437f4c009710399874f9bf46faab8859ea2409ae60e8  02737aba304c298a.compute.dxil
5ce5d266ed52f99f228d49938d7b7ce23511aac1b999d70ef44da85c6875dac6  02737aba304c298a.compute.views
26f77c07f86637ee3987ef438ac2899547018e2e54ed160f49fa37889f92f84f  07c93bfb77fecebb.compute.dxil
5e27d940fcf62c283b5940330170041d732a099b5198be6e5400b9c504d07553  07c93bfb77fecebb.compute.interface
def182a6eccc4e230efbaf5463da4a40246a70b6c93b20ac5d0b555c10354979  07c93bfb77fecebb.compute.views
f18974b2d75cbb4a7914078a9403428b71c0850f100ac00615c3a9035e9e2e7d  07fb4c723c4241ed.compute.dxil
fc22d5847a358bc57bb6d5b33ffe8f093d4487eff3c8bdcf0017e62ddc16e594  0873f80dd84a3c5c.compute.dxil
dccf0ad09ae51baa5e15b6336ed72ff4a5e480ee2f0669b3011af419f1b98402  0873f80dd84a3c5c.compute.views
274a993c544a6f22565033ff4a8db99e740d845cd5adbfe8aaf6531d0d2286fd  08e50a381bf0a55d.compute.dxil
f40ebddba940798f8261f5fa5d2dd8cf55d44acf88462ae315874ff92292d0b3  08e50a381bf0a55d.compute.views
e18d7675be3fe02bafd37e77da180ede343d36c1f28a7ff10d3b4bbd6062cca3  0908c3a85098c08c.compute.dxil
ee22288faafb63950e59a6386ece66719fa1995cbd631f997db21ac5404f8b44  0aa7934094794dbf.compute.dxil
63cf667104a90d0ac6fdd27801d77fab2b4cefb508df65b0ff4704e0fe6fda1f  0e64f14fae060d04.compute.dxil
bed308a782cc550eec2139e6a168f1201505b37232a5c4c8783c153dd0a4c4d5  0e64f14fae060d04.compute.interface
07a6a56ef8081fedb054154abc5caa90debfe3db377e2ce1dbcb694e95f736ca  0e64f14fae060d04.compute.views
754c740e938d57797e7d92ed357c50e28cdd7d70ab10d2fe56c4878ff72a685f  0f9382de73901605.compute.dxil
cd835a6f6753c9e4edc8c671e444c5be1012a85f81baf7639278b6d9259a72eb  0f9382de73901605.compute.views
5da71a9e366215257da50526d61ae7987e5eb0d8083a64852a1003bfc81f093a  0fa0a1fcb90a8d21.compute.dxil
da249b45f77f4bec799b31f06db0c1763697c90305970e0c272b056541a00d7c  0fa0a1fcb90a8d21.compute.views
c8b62a1eb34995a03d110cd3c3a23d278e9ae392687ca9e7e2ed36047b071525  1250dc0656b3c091.compute.dxil
de73eaa758fad2c0e4a55e0d39a3d5f29932c0fc0d3899e7a1b2feaba2c36670  1250dc0656b3c091.compute.views
a18afaaec5b07e741e5f7ff2a1e2c689f2a79f6e52138afaf46c9113b0d82a83  136986812880cead.compute.dxil
0e64167f4421b4d21ebae25806494f873bf8be56dd164df7ee9ca9d982cf5626  17829ac71aab4e8d.compute.dxil
755be56bd17ca178df03d5068a82e7f871e97553f6c9e0f93ed046d3606bcaa4  17829ac71aab4e8d.compute.views
4fda3d7a6f808d71c5fba0b600c0008e4ef76138248e7918ecd1ea34c8fb9d1a  191ecaed66eea3b1.compute.dxil
b168302fea8bf1c70e9805c1863323992486e8356960153581df225090286c80  1aa247ed3653b616.compute.dxil
77d4d84216f4e3df078fcd687e597dcff446351456d765f1f5b5e4679ea346c1  1f1fbd86759b3da2.compute.dxil
2a22fb4aa058ab2a4bc65d925ba878e2d9af429163cae9f35313a8f83dacc719  221925bf9ed4e06e.compute.dxil
e990425751e47790bf2cb141915968e58618f37954592c3634a953274b171e2c  221925bf9ed4e06e.compute.views
dfe47a046771e2ef0d32aa97f95b4f0436aff1466c0e82d0cba770dfaa011088  22f3f0f74693bff9.compute.dxil
257b11f2c30b0edeee9606422e3d0c02f6c10469db7b9e707dd3c5d12ebc7090  22f3f0f74693bff9.compute.views
2b2144a46ffd536f288755d332279e9993db13b7069d1c43dccbfabd9aa756bf  2561af9577c47289.compute.dxil
3ab6ba2d15c3b19de301ab737c06395931cfcd616b697560b2a1f87d7156713c  2dc364df5d3278b8.compute.cbvs
1dead51cd3fc111835d5cf7c31b7a7948781802631873f1af435b88f3099fa60  2dc364df5d3278b8.compute.dxil
f9fa7c5a957679e82bbc71c58876bb8aa4f77ad3f1ff15df305e053498db89aa  2dc364df5d3278b8.compute.srvs
e8a9e9e7c187d46b2fd4f1fe833448801e9fb10c3f51ab1284d0fe11795fd96a  2dc364df5d3278b8.compute.tsrvs
b6278e47bf62a41455afea4ff537355986365a4b1d62f0801f4f44d2ce79db51  2dc364df5d3278b8.compute.tuavs
07ee6b56b7f71352024b48cc9c8a18e1d67beead22201adf3b0e817ef4620075  306e8053bb5c7b83.compute.dxil
559c0dc4c830eb3d4d08bcc072edd826633972a4d6e44e99d4c0436d274b221f  306e8053bb5c7b83.compute.views
9a134469c1f4a7fb99836716156a1e447a0d028570c46be6d90446c638a9112e  32ed072b9f845048.compute.dxil
fd77e535ebd0d5b9ff4979196d2648489921e3d2dfe803ebb327f0327de49d71  32ed072b9f845048.compute.views
263fe8a1076c8d02e4884568126f944bfd40fb252230d5fa1d3b25fc730a74e5  34fb51b8a0312e82.compute.cbvs
00abc2bb5426b86056f16736fb7ce2ac74ccbe4d5bf96186959e2dd3f50785f4  34fb51b8a0312e82.compute.dxil
588c9d502849876853d5342914ab70ed92d6b79eadc9757433ea4cc6d158b8e6  34fb51b8a0312e82.compute.srvs
a4bf2c4862347108f0b6d3149dfb6c23be10d8b5634a5b20383949e820c53307  34fb51b8a0312e82.compute.tsrvs
791a1e13ffb5dc1779fd1480c9444c4b10ea13feec9fbbf81265b21c74c3cdcc  34fb51b8a0312e82.compute.tuavs
301a46a3632f2db0d94317812601579d2b8205996ed7e588abcfb9174be080f6  3592426e3e9142d8.compute.dxil
a68d650b56dc0c9e07602d5956bf2a01d938e40254231dc3771727634b3d08e0  3592426e3e9142d8.compute.views
f5efde495cc6bef86088f5a1706e2e6e80a46d7caecb025c82a8fa3da3b9c73a  36f04a4ed0ad1d9b.compute.dxil
9f7d6e95ea1400b4df9bb9795394dedf86ee5e64a3c9e9335efb9ab1be4ba45b  36f04a4ed0ad1d9b.compute.views
caebb7be6d310d3d6967e051af9e959a5936b12b0a6110d733affb02b4a8c2f7  381ef16494cc782d.compute.dxil
81aec84ef1ad0581d8176ffb27f2a625181fe34339918fa1a31140bbc3aa995d  381ef16494cc782d.compute.views
44ff0de05bd069200ae1184f64fa8cc2454031314dd3cedc92c706c782fa5b5c  3adb6fc86da11a5b.compute.dxil
9a7d6f30c5e89433516bcf11dc51f94955c97702dae1ed276dd78b860bbc3f32  3adb6fc86da11a5b.compute.views
8bd9b119a3ab8fc1edf3807469f1866562d3f67c403d2cb9ca71586645b96fd2  3d121c93c7f9a057.compute.dxil
39bd22beeb4c3b6dfaa66ff3dc6b478ad8a2dd0c3b4fde249dc38d1798dbbbbe  3d121c93c7f9a057.compute.views
88f8b9c12ec020b2c9c60d67da2870acbc8f9993215824b4c49c619fd4e70daa  41d9434155880e8a.compute.dxil
c3a36e4999f2fa3c5f1a5836d523b9a617403ba7e40a1c8849f2bde9c2f3e069  41d9434155880e8a.compute.views
3ea54ba5b15b6269b824bb10e53a69ff17875d3a841d0f448b61c6b6eb412b9c  43ce3255529b200a.compute.dxil
950eb83d8833d2d9ace127d29a81100451d974b85caf1a12cd3c9cda020207bf  43ce3255529b200a.compute.views
dc8a61ce561ac1f01c03a85095ae631c1f84c4860f216e32fd79fb8932801144  47c46db387f30d7e.compute.dxil
060fa5c40fcf96c6e182d1faf2f86309e30d496d0a2b9a2bc4d99f86f90d0ba2  47c46db387f30d7e.compute.views
336c32ba82b94e7b172ca32bb59f9b5dfa8067a4257caa1dacde4c4dc33b606c  4e816e1ef600ddcf.compute.dxil
8cfd2807ff00c3ec4d7e7eeac31ac2e2f60d720d7e126a84ea4381b4167d18dc  4e816e1ef600ddcf.compute.views
dd51702e3d325fa83c6bb70f02234b0ea7253d12e3fe7d9ea28316df8f788886  51ada146938b49a2.compute.dxil
dccf0ad09ae51baa5e15b6336ed72ff4a5e480ee2f0669b3011af419f1b98402  51ada146938b49a2.compute.views
d844d50d132dbb66030bf777045ab9c025401b03cb54fcde1be7ab41c34042b3  534b3645dd344ab2.compute.dxil
438a1cdb9f3964b50effc31dec12a5856c493d50bd919e023ae981f6eee15399  534b3645dd344ab2.compute.views
8212fde51f65f11d4f92d88e9d8f7c294a0c70e34a7cf689cde7b69e9d4272ae  559d9f0184e15fe3.compute.dxil
eb8231d2dc6b47f5878dba9e47ebdedfca2d9098c8f73d0d1f351effd825d790  559d9f0184e15fe3.compute.views
a8e5df7a39f600e241f1504795f05451db1d7adbdcc3e50387514cccb8f1134b  5f13c9550dc4ab39.compute.dxil
3369e75620ab7bc3534e6e47df2dc0c04177ef81795b969a182a17cd50ec2799  5f13c9550dc4ab39.compute.views
a138cc76dc1d4d4c33a14a3fda1dc5141a307986312650444141689cf2e52635  645f920002a6a43f.compute.dxil
2212f5068355d78f487bd3cef85fa88228656504306e7a69de30b790b6693549  645f920002a6a43f.compute.views
4ea09ac3276ed428362a11e0b8a123d71b35fe67c1252d5663dd35e00d00cb0a  6871d6e4b3ac9a10.compute.dxil
14f776ab49318aed18cd36f4d4c8ab767907c90a9afa06569c1baa8b07b3182c  693d1d787d4a22eb.compute.dxil
3110bc3c3d0a6b2a78599f0fd0a476da24417e9f7ddd08ca7890d584210d67e1  693d1d787d4a22eb.compute.views
d0d115b9ae23028a35d7bed2002a75f3bd5a2f9f6fa556e041c97a250e34641f  6d7fe7745ab9c6d8.compute.dxil
0becc4dda929ecae4474756eab4eb6f1490df9c5512cf67afcd3956db236ac05  6d7fe7745ab9c6d8.compute.views
e5272dd3f50b797b16588a7bcce4ea8e4ff20028e520d0e7602bcbe7eaaedd26  6f225b641c5b0708.compute.dxil
e6c0d426e3de539a423d71b26f4214dded58c7a2473dc3ea453c6bad017c01dd  7c1419b5888b6d38.compute.dxil
3f8f6d98b5080bb337212e0bde2cf40dd069fbb05be940c1905b0864f3c0258c  7c649c422f6208e4.pixel.dxil
d6871bca3c9ad4e1cb0b14dcfd511f26d135b71532ab6f8bcb0e0ce587528455  7ec122fc9eedf367.compute.dxil
b6b2ed92e901bf81a8a688cde2caa07ec55b37f09cdb3887fd0e33c59fbe30f7  7ec122fc9eedf367.compute.views
ca13b230d9c1cbb77cb2b1e48fcccb53a7cc0339acd7968c6094f67bdbdde70c  813783478ebb80e6.compute.dxil
a5b0a7ef1da45cde0399b4eaff2c654e2c3dd583b5571698abe014867b2d18fa  813783478ebb80e6.compute.views
805ccd02b248f8e0604219189e1b13f579d4d5ca395c8a421d6f4b4963f5e70e  881646f629ed5b13.compute.dxil
ff9e5c562d38e404780e46b3da5757695d3939524f32087eaba5875f23a824f7  881646f629ed5b13.compute.views
ff62744528900a9dbee01da3279c061b99bd013f2af35eab40ad6c26294db92d  8e5d070d8d4793ea.compute.dxil
a81f22f176a967040b0cf3218035a6033b7d8bd52f5312cb840a65e0a6623426  8e5d070d8d4793ea.compute.views
3c430989aace01a84b125431d5681badf04a48e0f3bc2b7334064eb8cfb37b72  926c46bab3b86bd6.compute.dxil
07aa70956a08631f1ce8e2aa4c8352ee5bfb309f9b818f29bbf1ac5cd010a481  940c2635dc1312f4.compute.cbvs
a51006becc1e6ade02297fd20beb8a7ce7adaf023b61b0d8f695f03919122e55  940c2635dc1312f4.compute.dxil
4c37b06ab9fbcfd276dd1d231f4faf84997cb55a5f8384b83c6672dc1a092335  940c2635dc1312f4.compute.srvs
67fa050f4c5b80605847cb8bf75989ae891544a183954f973f3f8874d55bd1b6  940c2635dc1312f4.compute.tsrvs
feac2e1a39a8ffdb4d10c533a45143e5dd6925b659978bb669379ed3e47e564a  940c2635dc1312f4.compute.tuavs
8de0eb51ea9f26e480372046337db0ebbd893dda70c0551a34f4db8772f86494  96ccb14ef981fd85.compute.dxil
25677f5d15a51a38a087ef2beb41d4466366f3b941ed3aa2156753c18452d154  96ccb14ef981fd85.compute.interface
c169b8c3c33f97d77cbe8df831bf2571ffb8859ad72f345a0f603f37ed197c7d  96ccb14ef981fd85.compute.views
e66a81bddfeeaa03b1f306afc8d85043d3e886b9a8871f6d2c6c8ead0689f6a9  9701445db7a7e2f9.compute.dxil
1e9a33983fcabb6cbd822feb4c5060d66d1cfa9cbf01db4bb8b84687cbd0cd42  9701445db7a7e2f9.compute.views
a3e09227665d9b9b03d617f8120d06ee11edddd0fe3929955cfdececdbee128e  9ac4b1d124bf5473.compute.dxil
dfe1e22d022d76d22a95529637510e5bbd9d40fa6d9e657c217ba37736560196  9ac4b1d124bf5473.compute.views
b5e3887eb4417a4ab9256bb5dc77f8db6831495d0e1c3b6b5e69a68e4c5fc93e  9ad3577822ed8af2.compute.dxil
17d3659c4770899d12def69ca7b7795156439bacae4c65df6ff1a0669914f745  9ad3577822ed8af2.compute.views
70b85e3682abffb7e2afe04718ea78eeadbf78c5f7635c23614e55633b88a0b5  a10179ab7eda0dc3.compute.dxil
b46d39629aecabbb7ba0e8c1bc0d2e951391d066636b614b6d980a168f943efe  a1b20bc47e3c9597.compute.dxil
60a0ae625445f43508fc832a5c00c06c16f7d4dc029f5a442962a9ff39aa54ae  a1b20bc47e3c9597.compute.views
137fb01372d10cba41ab9a55e625188f0c4c7a9b78bca747c21e0df4fb8fc420  a1bf269d5b19f025.compute.dxil
e9824eed406c57bf1fdf534ec2b9eec782ca1053040653badf800a91ea6667b2  a25ed0e3d4d521ba.compute.dxil
1291679f57035327ba286a46fd7c16853991a33bc721b3721653a3efeb1de955  a41f0b553a07e79d.compute.dxil
1ef7a318a7708b89dacd840f5daefd0b86b8079c3025b8ac75e6325ca52025db  a41f0b553a07e79d.compute.views
f163e1dbc102f45f6bd402241ed1a6a5b1e533737458c513057d6d4a576a7e35  a74a0746279f960d.compute.dxil
36d34a66e2a89bb7e188a36582918c12d393a00448f8aa86ef84fe0153457b9e  a74a0746279f960d.compute.views
72ccbe68966be4de78f26cb19f94b992a4648241700f5be5eb39df271a4dc6d1  a96bb7e19625fc8d.compute.dxil
953d7d99daf34c87389230aff6d16bb19965c5714440f69f70d828fe566f4b9c  a96bb7e19625fc8d.compute.views
cf633fa546381802538fb374a6e04dc0f5018a9997e747a34f90ef61910204db  aeb93e0888250bd3.compute.dxil
36d34a66e2a89bb7e188a36582918c12d393a00448f8aa86ef84fe0153457b9e  aeb93e0888250bd3.compute.views
3ad7cc0fd3a05b143e66f68b75913da87566c7a8cd6ae5fcee9fc8d99f478514  afeea48bbb9913ad.compute.dxil
1d8b63b9c006caec74bd5a99d07b43d3afa4855beeaf0887e136664b25fd22a7  afeea48bbb9913ad.compute.views
de7447c3287fa43c0e9e31813ea7f7c619186d136fc0f6cfd69abcbf8752500d  b0f711280e298008.compute.dxil
cf1cfaa12817a72745b6da9133ce4c9983caee0b6b2287b8aa0ac7ced54411dc  b0f711280e298008.compute.views
ee8235bac8ffa540313928b23fe373c9fdc2225ad6767073af8bc994cb8c0ce1  b1317a69b11072be.compute.dxil
843b3e8bf17ecefe03b2c924062e2ce6f591178dd87d1acf4bc9413b466802b9  b1e1f8b58b12a8bb.compute.dxil
59f7c3690e7f50a83e608c39038f4410b8fba6a11ae1dc55f973a86b1d4f22c9  b1e1f8b58b12a8bb.compute.views
70482204b2e7d9a5cb3fd79e5f58ec31a6c479a9c5e2d8a60c094627e056f74f  b1eb5db361c10621.compute.dxil
a0d292fe3d75ab0801b877908869264c13e5d88e0c619dc5e2b319fee4468bd3  b58eb3ca6ee46427.compute.dxil
a68d650b56dc0c9e07602d5956bf2a01d938e40254231dc3771727634b3d08e0  b58eb3ca6ee46427.compute.views
25fad1ab1456768fc2c18bc4e61ee03649a9c4b672d8fcb7abbf1783de2d88f9  b8f3f7979d6bbc50.compute.dxil
2fd9bd4d7a58b80838af3304737f12a5adb18c7232322408ad27868a4bfae676  b96880482a17f632.compute.dxil
27956a425722c1558879fc36b33493a3936a8941f30bbc03adf9cbf6ee109ebd  be1e7049f0bd75d0.compute.dxil
220e6d1292fb91d352972a030aaab3fe1aa947aecf88a556de88013bb402695d  be1e7049f0bd75d0.compute.views
8cffc939e1c54aee8f564c9d212e88521498d306fe140717c2ba742eea685ac9  be59cd593738e557.compute.dxil
aabaf83916b7ba0df5302f9275d0a4ae4f0c11de99ce6a3dd3c24cdb7f6da018  be59cd593738e557.compute.views
405b814f14ea04a727d42d1bf57f7f8a2bd86ebf573b3c2bf45758b2c5805cb5  c07823591d4c66c0.compute.dxil
8789c1873ec8883a9be0c8d510f79c37eadb5e5a882ec5361b36b082511e04e6  c2d3fdeffa839418.compute.dxil
bc9cba98501220aab033617aa1a82d34df6e7c3ce62891c2a106b956b5d9df4d  c2d3fdeffa839418.compute.views
dc24a4bba3c202483fc2753fc00ffdaafe65b8f95b5f1a76afe3aa12badc02a3  c3f65a5eb6b8cbb3.pixel.dxil
3c5890bb1cd0fcee08211bf8da4ccb30eff90f8bf296588bb47ae43c5b9972f9  c4183d3cbee28e8e.compute.dxil
27956a425722c1558879fc36b33493a3936a8941f30bbc03adf9cbf6ee109ebd  c44697c4f620d86e.compute.dxil
220e6d1292fb91d352972a030aaab3fe1aa947aecf88a556de88013bb402695d  c44697c4f620d86e.compute.views
a17e409347f82a6ba96db048a358a2b6dd5206121fd55bf6c7412c716f2deb40  ca91c1392fd098a4.compute.dxil
0d558d0d5b03276d37ebd62d074564f12b80b01acd57715ddf09d2fe5338f30e  ca91c1392fd098a4.compute.views
9769002ad14f7436cee667d8930ad2642d947b25cb34ce4d2a1df30d234ecaaf  caf96a3229145fa6.compute.dxil
157563441e3f0547aeafd7fcfd46d77bf24ecff93b8ea67d0564b701447a2f20  caf96a3229145fa6.compute.views
ba243058a6c4d6b6089d907252b9a36dece4fe0b92f0f396a715a9575be106fd  d3c330847c597f3c.compute.dxil
9f103971dbb5b1bb76dbf4e27103a393e36a8039e439bb2e90fb9495bea9717d  d50c03da6d935d87.compute.dxil
7ef577d66712aa1179396624ad5dc4103d117ee22e2a63710f37737e358b7f80  d50c03da6d935d87.compute.views
a17e409347f82a6ba96db048a358a2b6dd5206121fd55bf6c7412c716f2deb40  d5f6125b52723fc9.compute.dxil
15ce69f9b71202d83b3048b7bf6308ec8a2c4098858804a56935cf54859769bd  d5f6125b52723fc9.compute.views
a827029ca6f8d02de5772995a7e3700dc4053cee21ff5c8ae8a0b7b8116c21c9  d72397c79be4bd1a.compute.dxil
a40363b69dfaf47a6dc38a2aa930cf25cc5a171727a9ece8df4a0c69a347a7e4  dbdbf36298727135.compute.dxil
9b8f516fc98e901b055893712d5806bb4ab8550315e24a0f9098a0d2d1d12dc5  dbdbf36298727135.compute.interface
ec1d216bf4128d1c3d74126bf2194cdcfc591cb677ce8b28e6051b5af8a4f8c4  dbdbf36298727135.compute.views
55979c2dfe2c370afe5273f24778d2345825d17f1de99d429282683a4fd76e74  e4a9f58e3acfcf7b.compute.dxil
7f318032e5f6a62eb156563074d8ed66bcf99a68d4fed2962250dae683037124  e4a9f58e3acfcf7b.compute.interface
58bf2ea144050d057f2a7f6c78520e77d609faf4c3127653f4380a5bc7e95aa5  e8c962358d862e3f.compute.dxil
f0813cdae4d06a4f837e9302ca1738f4205843138f75688ca9f74b510d03ffe2  e8c962358d862e3f.compute.views
f6b59ce81757ed564408728c0b44ec70558c9c95d13feff9944e6f8c59222c1e  e9c39e7efe3c508d.compute.dxil
0dc50cd9ebd53cbf1627df3f7c4b3ae62f90e3dda065b1fcf6a8b41129787bd3  e9c39e7efe3c508d.compute.views
2b87107db60cf563e7187a483eefb7d761627f97006e88dc28304a82c062ba68  eae3498e6553afa8.compute.dxil
314d9424dc424045974061580182b53fa41487d674ff37d192e66fe2c9c38892  ecbdc68c0c21db6f.compute.dxil
ea97f235f62c45c0e6a9ff8f7d77b4ecafce891c9738b44e35cc0bd3ae95a008  f0c91b4d2578f5bf.compute.cbvs
a05153ec4664ea219135db6cc2c1c12cb3b6d20056dd64c86865dd07cf71ef11  f0c91b4d2578f5bf.compute.dxil
96e9a094a8b6502b3fb389b4111a873eb9cac8d2c67b4ee31ba6169aa9ad7d03  f0c91b4d2578f5bf.compute.srvs
25c26b541adf19c3eb0d890fea6ea1468dcd9dcfd05ae94db208d44670c3ab00  f0c91b4d2578f5bf.compute.tsrvs
f17cb8e57c176cce1bea2ec88f95bd281ed8ef18a5480f1c4db6fb2c86e98b3d  f0c91b4d2578f5bf.compute.tuavs
c4908e3eec116755f718bfa680df59b483e23a4392bd260c298303ae67ed9f24  f22a76fcb967ee59.compute.dxil
b7684cbc57897c4dffa4fa9a78878ab217da8b1f41a36294adc7383915543d7b  f22a76fcb967ee59.compute.views
33fce96b0c054c9d1f43d0d3d04814a18ed43ac88250e75a38059279d0639133  f607780aa8e502d0.compute.dxil
c7c66b35da4ad9482a3305119455e7685d0898106e492358a4663dd1267f721a  f607780aa8e502d0.compute.views
29ad94593890c8afe97669626943eeb07f59826ede249d56146667b2446dd923  f656e96a62bb116b.compute.dxil
ac53950bf1fa8f2f7808de8923e794b0f57d9afee22e78c75c59e91b81a1877b  f656e96a62bb116b.compute.views
754c740e938d57797e7d92ed357c50e28cdd7d70ab10d2fe56c4878ff72a685f  f76abe011ea678b3.compute.dxil
3b1b5dba8ec8e207e232ce3952a748acda5c7d0e7e38d4145772cddc14749fbc  f76abe011ea678b3.compute.views
b4019e2461185d53154074d2b7aaec26c194260e14a7051e979f67008f4bffa1  fb515ca95d694c18.compute.dxil
bd80b02ebb430507d2e48411f2ffac5aadf8275dbed9c41a9017690730448902  fb515ca95d694c18.compute.views
8f8c7ae9b8c26007cad4cd7ea9ff2737f7b79b86c25e232ad840804e6f0b54e9  ffd9788ba9fec033.compute.dxil
b062bcbae0784633e844c091168ccc1a0abd39a49ced1e243ce3b8761eae179e  ffd9788ba9fec033.compute.views
b6c24a376807276cc34813b1553979ceb4e0f41c9370dbc07b6a45945fb0449e  nvidia-od/191ecaed66eea3b1.compute.dxil";
