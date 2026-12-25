<p align="center"><img src="docs/logo.png" alt="VIctory Bogdy" width="136" height="136"></p>

# VIctory Bogdy · Engine 3.1.1 Deluxe (open source)

Source code of the **3.1.1 Deluxe engine** of VIctory Bogdy: the compatibility layer (`victory-amd.exe`) that runs the title on Windows x64 with AMD Radeon RX 6000 cards and newer (Linux through Proton is experimental). It is free software under the GPL-3.0, published here separately from the launcher.

[Español](README.es.md) · [Discord](https://discord.gg/Q2qbVBvW9c) · [Ko-fi](https://ko-fi.com/bybogdy) · [Support](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues) · [Release notes](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/src/tag/v3.1.1/docs/releases/v3.1.1.en.md) · [Changelog](CHANGELOG.md)

## Open source: engine and launcher

| Part | Source code | Download |
| --- | --- | --- |
| **Engine 3.1.1 Deluxe** (`victory-amd.exe`) | this repository | installed by the launcher |
| **Launcher 2.5.0** | [`launcher/`](https://radicle.network/nodes/iris.radicle.network/rad:z32RxRLfr3AgQvW27KqZi7xypXt76/tree/HEAD/launcher) in `rad:z32RxRLfr3AgQvW27KqZi7xypXt76` | [VIctory-Bogdy-Launcher.exe](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/launcher-v2.5.0/VIctory-Bogdy-Launcher.exe) (not signed) |

Launcher SHA-256: `f2856c56c3e8ae1a106a3fff8897352c6cd0309ac679c2f178fd4737129a458d`

Radicle stores source code, not release files, so the ready-to-run packages are downloaded from the project web; the hashes let you check them.

## Just want to play?

You do not need to build anything. Download [Launcher 2.5.0](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/launcher-v2.5.0/VIctory-Bogdy-Launcher.exe): it downloads and verifies 3.1.1 Deluxe by itself. No game files are included.

- ZIP SHA-256: `fe9aff2762a2bd1983fa89e34d20e9466702994a91cab015452163415c4ebdd6`
- `victory-amd.exe` SHA-256: `b8bba70c52eb726016372f81a73412a76e6bbee6915ac97667ca3ad0a852d6df`

## What is in this repository

| Folder | Content |
| --- | --- |
| `apps/` | the `victory-amd` executable |
| `crates/` | engine libraries: GPU, shader translation, HLE modules, formats, core |
| `shaders/` | replacement shaders |
| `scripts/` | build, prepare, play and package scripts |
| `linux/` | experimental Linux (Proton) start |
| `docs/`, `packaging/`, `locales/`, `tests/`, `third-party/` | notes, packaging, translations, tests, vendored libraries |

## Build

Windows x64 with the Rust toolchain pinned in `rust-toolchain.toml`, Visual Studio Build Tools (C++ and Windows SDK) and PowerShell 7. Run `pwsh scripts\BUILD_AMD.ps1`; see [CONTRIBUTING.md](CONTRIBUTING.md).

Keep your game files and saves out of this tree.

## License and credits

GPL-3.0 (see [`LICENSE`](LICENSE)). VIctory Bogdy is a modified version of other GPL-3.0 programs (VODKA and others); every upstream and author is named in [`NOTICE.md`](NOTICE.md), and third-party libraries in [`THIRD_PARTY_NOTICES.txt`](THIRD_PARTY_NOTICES.txt). The project does not imply endorsement by those upstream authors.

## Community

Join [Discord](https://discord.gg/Q2qbVBvW9c) or [support development on Ko-fi](https://ko-fi.com/bybogdy). To report an issue, [open one on the project web](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues/new) with the version, GPU, driver and error message.