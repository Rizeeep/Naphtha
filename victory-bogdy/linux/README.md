# VIctory Bogdy on Linux (experimental, AMD first)

**Not tested on Linux.** These scripts were written and checked on Windows. They follow how upstream
vodka runs under Proton, and set the same `BOGDY_` environment as the Windows start scripts. Nobody has yet
confirmed that the game starts or renders this way with this program. Reports with logs are welcome.

The Windows program runs under Proton; Direct3D 12 is translated to Vulkan by vkd3d-proton. There is no
published Linux launcher (no binary is released). The launcher's source has an experimental Linux build,
described in `launcher/linux/README.md` of the source tree; you would have to compile it yourself, and it
only starts this package's `linux/play.sh`. Without it, you start the game from a terminal. The F10 menu in the game holds the picture options.

## What you need

- x86-64 processor with AVX2, and a recent Mesa (RADV) for a Radeon card. `vulkaninfo --summary` must list
  your real GPU. VIctory Bogdy is AMD only (see below).
- umu-launcher (`umu-run`; install it from your distribution's package manager), and GE-Proton 11-16 or
  newer (unpack it into `~/.local/share/Steam/compatibilitytools.d`), or an official Proton from Steam
  (Proton Experimental, or Proton 10 or newer). `PROTONPATH` picks one.
- `bash`, `curl`, `cabextract`, `sha256sum`; `vulkan-tools` or `pciutils` to name the card.
- The Windows release ZIP, extracted whole into a writable folder, and your own game files.

## Start

```bash
bash linux/setup.sh --install-compiler   # once: Microsoft's D3DCompiler_47, checked by SHA-256
bash linux/setup.sh --check
bash linux/play.sh --print-env "/path/to/game folder"   # starts and writes nothing
bash linux/play.sh --prepare "/path/to/game folder"     # optional: shaders and pipelines, without the game
bash linux/play.sh                                      # the folder is remembered
```

The shader compiler comes from the Microsoft Windows SDK; its licence terms apply.

## Where things are

| What | Folder |
|---|---|
| Saves and `settings.ini` | `~/.local/share/VIctoryBogdy/data`, the launcher's folder too (`VICTORY_LINUX_DATA` moves the parent). V3.0: the first start copies a pre-V3.0 `~/.local/share/victory-bogdy/data` here once and leaves the old folder as it is |
| Logs | `~/.local/share/VIctoryBogdy/logs` |
| Shader and pipeline cache | `~/.cache/victory-bogdy/bogdy-cache` (`VICTORY_LINUX_CACHE` moves the parent) |
| Proton prefix | `~/.local/share/VIctoryBogdy/proton` (`VICTORY_LINUX_PREFIX`); a pre-V3.0 `~/.local/share/victory-bogdy/proton` is used where it is |

`settings.ini`, `settings.schema.json`, `effective.json` and `settings.request` sit together in
`data/7952987A`. The launcher (native) and the engine (under Proton, through `Z:\`) read and write
the same files, so a change made in the launcher while the game runs reaches it under Wine as on
Windows (`docs/settings-v3.md`).
| Remembered game folder | `~/.config/victory-bogdy/game-folder.txt` |

Each run writes `…-runtime.log` (the program's log), `.stdout.log` (Proton's and umu's output) and `.exit.json`.
Linux keeps only the low byte of a Windows exit code.

## Switches

`BOGDY_*` and `VICTORY_*` variables work as on Windows, for example
`BOGDY_RT=off bash linux/play.sh`. Variables that name a folder take Windows paths (`Z:\home\...`).

- `VICTORY_LINUX_WIN11=0`: by default, on a Radeon, the prefix reports Windows 11 to `victory-amd.exe` alone.
- On a PC with two GPUs the program uses the first one Direct3D lists; `DXVK_FILTER_DEVICE_NAME` and
  `VKD3D_FILTER_DEVICE_NAME` choose it. When the GPUs are of different makers (AMD or Intel plus NVIDIA),
  `play.sh` prints a warning with the card names; it sets nothing.
- `MESA_SHADER_CACHE_MAX_SIZE`: on AMD and Intel `play.sh` sets Mesa's own shader cache limit to `10G`
  (Mesa's default is about 1 GiB, so a large game's shaders can be dropped and compiled again). It only caps
  disk use in `~/.cache/mesa_shader_cache`; set it yourself to choose another size. Not set on NVIDIA.
- `VICTORY_LAUNCHER_SWITCHES`: since V2.6 `play.sh` no longer forces `REVERB_BYPASS=1` (V2.5.0 did; the Windows scripts
  stopped in V2.5). The bypass is the probable cause of the low volume in calls. To ask for it, set
  `VICTORY_LAUNCHER_SWITCHES=REVERB_BYPASS=1`; the engine then levels the dry voice (`BOGDY_REVERB_BYPASS_GAIN`, default `auto`).
- Proton's own options pass through as well (for example `PROTON_FSR4_UPGRADE=1`); none are set for you.
- After a start that ends in a GPU hang with `BOGDY_COPY_SLAB_REUSE` on (AMD), the next 3 starts run with
  `BOGDY_COPY_SLAB_REUSE=0`, then as before, as on Windows (the count is `gpu-hang-slab-reuse-off.txt` in the logs
  folder). `VICTORY_HANG_FALLBACK=0` turns this off.

## AMD only

Since V2.8 VIctory Bogdy runs on AMD Radeon graphics only (a PC with an AMD card beside another one starts
on the AMD card). Without an AMD card the program stops before it starts the game, with exit code 25, and
`play.sh` prints, in Spanish and in English:

```
VICTORY BOGDY ES SOLO AMD. Si quieres jugar con NVIDIA, prueba nuestro port VIctory Suspect en nuestra web: https://git.victorybogdy.com/victory-bogdy/victory-suspect
VICTORY BOGDY IS AMD ONLY. If you want to play on NVIDIA, try our VIctory Suspect port on our website: https://git.victorybogdy.com/victory-bogdy/victory-suspect
```

## Steam Deck (experimental, not tested)

- Switch to Desktop Mode and open Konsole. SteamOS keeps its system folders read-only, so install
  everything in your home folder: extract the release ZIP whole into a folder under `~/` (not the SD card
  if it is formatted for Windows), and install `umu-run` the way your SteamOS setup allows without touching
  the system (for example a user-level or Flatpak package).
- Proton: the official Proton from Steam (`steamapps/common/Proton*`) is found by `play.sh`; GE-Proton
  goes in `~/.local/share/Steam/compatibilitytools.d`. `PROTONPATH` chooses one.
- Run the Start steps above in Konsole. The game folder must be on a Linux file system with a normal path.
- Limits: the Deck's APU shares 16 GB of memory between the system and the GPU, so the program has far less
  video memory than a graphics card. Expect to lower the picture options in the F10 menu, and expect the
  first start (pipelines) to be long. Frame rate on this hardware is not measured.
- This is experimental. Nothing here has been run on a Steam Deck; report what you see with the logs.

## Differences from Windows

Not ported: the launcher (and what only it does: updates, downloads, the save manager), the DRED diagnostics
(vkd3d-proton has no data for them; use `VKD3D_CONFIG=fault VKD3D_DEBUG=err`), and `PLAY_AMD.ps1`'s test
arguments (set the variable by hand).

## How it runs, and what is built (read this before compiling)

There is **no native Linux build of the engine**. `victory-amd.exe` is a Windows program (target
`x86_64-pc-windows-msvc`, Win32 and Direct3D 12 hooks, `windows` crates). On Linux the same `.exe` of the
Windows release runs under Proton, with Direct3D 12 translated to Vulkan by vkd3d-proton. What is Linux-native
is only this folder (`play.sh`, `setup.sh`, `common.sh`, `env_amd.sh`) and, optionally, the launcher (see its
own `launcher/linux/README.md`).

Consequences, with exact steps:

1. **Build the engine on Windows** (the supported way, the one the releases use):
   `pwsh scripts/BUILD_AMD.ps1` (Rust toolchain pinned in `rust-toolchain.toml`, MSVC build tools). The result
   is `build/artifacts/<commit>-x86-64-v3-<time>/victory-amd.exe` plus its SHA-256.
2. **Package it** with `pwsh scripts/PACKAGE_AMD.ps1`. The package already carries this `linux/` folder and
   `scripts/engine-switches.txt`, which `env_amd.sh` reads at run time.
3. **Copy the whole extracted package to Linux** and follow "Start" above.
4. **Building the `.exe` on Linux is not supported and was never tried.** In theory the MSVC target can be
   cross-compiled from Linux (for example with `cargo-xwin` and the `x86_64-pc-windows-msvc` target), but the
   build also compiles C/C++ (Opus, libdeflate, D3D12 Memory Allocator, Tracy) and uses PowerShell scripts for
   packaging, so expect to fix things. Nothing here promises it works; if you try, report what you find.
5. The bash scripts need no build. `bash -n linux/*.sh` (syntax) and `shellcheck linux/*.sh` (if you have
   it) are the only checks that need nothing else.

State of testing (honest): the scripts are checked on Windows by `scripts/CHECK_LINUX_PARITY.ps1` (below),
which runs the bash side in Git Bash on about ninety simulated PCs (93 today, play and prepare) and compares it with the PowerShell side.
That proves the *environment, arguments and settings* are the same. It does **not** prove the game starts or
renders under Proton: nobody has run it on a Linux PC with this program yet.

## For developers: keeping Windows and Linux the same

`env_amd.sh` is a port of `scripts/ENV_AMD.ps1` and part of `PLAY_AMD.ps1`. After changing the Windows
scripts, port the change and run, on Windows:

```powershell
pwsh scripts/CHECK_LINUX_PARITY.ps1 -Update
```

It runs both sides on simulated PCs and fails when the environment, the engine's arguments or the written
`settings.ini` differ.

### Adding a new switch (for example a V3.0 option): which file to touch

| What you add | Touch | Then run |
|---|---|---|
| A `BOGDY_*` the engine reads from the environment and nothing in the scripts sets (the usual case) | Only the Rust code. `scripts/engine-switches.txt` is the single list; `env_amd.sh` reads it at run time, so Linux gets it for free | `pwsh scripts/CHECK_SWITCHES.ps1 -Update` (rewrites `engine-switches.txt`) |
| A launcher key (`VICTORY_LAUNCHER_SWITCHES`, e.g. `NAME=value`) | `scripts/ENV_AMD.ps1` **and** the same `case` in `linux/env_amd.sh` (`bogdy_launcher_switches`) | `CHECK_SWITCHES.ps1 -Update`, then `CHECK_LINUX_PARITY.ps1 -Update` |
| A `BOGDY_*` / `VICTORY_*` the scripts themselves set or read (defaults by VRAM, RAM, vendor) | `scripts/ENV_AMD.ps1` / `PLAY_AMD.ps1` / `PREPARE_AMD.ps1` **and** `linux/env_amd.sh` / `linux/play.sh`; add a scenario to the list in `CHECK_LINUX_PARITY.ps1` | `CHECK_LINUX_PARITY.ps1 -Update` |
| A key of `settings.ini` the F10 menu or Bogdy Menu writes | The engine's settings table (Rust). The scripts only touch a few keys (`ray_tracing`, `resolution`, `picture_mode`, `skip_intro`, ...); if yours is one of them, port it as in the row above | `CHECK_LINUX_PARITY.ps1 -Update` |
| Something that only makes sense on Windows | Add it to the `$windowsOnly` list in `CHECK_LINUX_PARITY.ps1` with the reason | `CHECK_LINUX_PARITY.ps1` |

`CHECK_LINUX_PARITY.ps1` fails (`DRIFT ...`) if a name is in the Windows scripts and not here, if a launcher key
has no `case` here, or if a Windows script changed after the last port (`windows-scripts.sha256`). The
fingerprint file is regenerated only with `-Update`, **after** the port: never regenerate it to silence a failure.

`bash linux/tests/syntax.sh` runs the checks that need no Windows (syntax of every script, line endings,
`--help` of both entry points, the `engine-switches.txt` format); it is cheap and safe in any CI.

---

# VIctory Bogdy en Linux (experimental, primero AMD) - resumen en espanol

**No probado en Linux.** El juego corre con Proton (Direct3D 12 a Vulkan con vkd3d-proton) usando el mismo
`victory-amd.exe` de la version de Windows. **No hay version nativa de Linux del motor**: el `.exe` se compila
en Windows (`pwsh scripts/BUILD_AMD.ps1`), se empaqueta (`scripts/PACKAGE_AMD.ps1`) y el paquete entero se copia
a Linux, donde `linux/play.sh` lo arranca con `umu-run` y GE-Proton 11-16 o superior (o Proton oficial).
Compilar el `.exe` desde Linux no esta soportado ni probado.

Pasos: `bash linux/setup.sh --install-compiler` (una vez), `bash linux/setup.sh --check`,
`bash linux/play.sh --print-env "/ruta/del/juego"` (no arranca nada), `bash linux/play.sh`.
Solo AMD (Radeon con Mesa RADV 25.0 o superior): sin tarjeta AMD el programa se detiene con el codigo 25.

Para desarrolladores: tras tocar `scripts/ENV_AMD.ps1`, `PLAY_AMD.ps1` o `PREPARE_AMD.ps1`, porta el cambio a
`linux/env_amd.sh` / `linux/play.sh` y ejecuta `pwsh scripts/CHECK_LINUX_PARITY.ps1 -Update`. Para un interruptor
`BOGDY_*` nuevo que solo lee el motor basta con `pwsh scripts/CHECK_SWITCHES.ps1 -Update`: Linux lo recibe solo,
porque `env_amd.sh` lee `scripts/engine-switches.txt`. La tabla de arriba dice que fichero tocar en cada caso.
