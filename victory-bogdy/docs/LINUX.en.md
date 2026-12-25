# VIctory Bogdy 3.1.1 Deluxe on Linux

> **Experimental.** There is no launcher for Linux: you use the terminal. **We have not opened 3.1.1 on any Linux**, nor on a Steam Deck. The scripts were checked on Windows, not on a real Linux, so it may not start or may not look right. If you try it, tell us how it went.

There is no program made for Linux: the same Windows one runs through Proton, which turns Direct3D 12 into Vulkan.

[Español](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/v3.1.1/LINUX.es.md)

## What you need

- **An AMD Radeon RX 6000 or newer**, with a recent Mesa (RADV), 25.0 or later. It does not start on NVIDIA or Intel cards.
- **A 64-bit processor with AVX2.**
- **umu-launcher** (the `umu-run` program), from your distribution's packages.
- **Proton:** GE-Proton 11-16 or newer, unpacked into `~/.local/share/Steam/compatibilitytools.d`, or an official one installed from Steam (Proton Experimental, or Proton 10 or newer).
- `bash`, `curl`, `unzip`, `cabextract` and `sha256sum`. `vulkan-tools` is worth having too, so that your card is recognised properly.
- **Your own copy of the game**, the folder that holds `game_scarlett_master.exe`. No game files are included here.
- **Disk space**, besides the game: the program takes less than 1 GB, but the prepared shaders take a good deal more. Mesa's cache alone can reach 10 GB.

## 1. Download and check

No account is needed. The ZIP is cut into four parts on the [release page](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/tag/v3.1.1). From the terminal, in a new folder:

```bash
web=https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/v3.1.1
zip=victory-bogdy-v3.1.1-windows-x64-x86-64-v3.zip
for n in 001 002 003 004; do curl -fLO "$web/$zip.$n"; done
curl -fLO "$web/SHA256SUMS.txt"
cat "$zip".00[1-4] > "$zip"
sha256sum -c --ignore-missing SHA256SUMS.txt
```

The line of the `.zip` and those of the four parts must say `OK`. If one does not, delete that part, download it again and repeat the last two commands.

## 2. Unpack

All of it, into an empty folder inside your home folder:

```bash
mkdir -p ~/victory-bogdy-3.1.1
unzip "$zip" -d ~/victory-bogdy-3.1.1
cd ~/victory-bogdy-3.1.1
```

Type the commands below from there. The path of the program and that of the game cannot hold colons or backslashes.

## 3. Set up

```bash
bash linux/setup.sh --install-compiler
bash linux/setup.sh --check
```

The first one downloads the `D3DCompiler_47` shader compiler from Microsoft, checks its SHA-256 and puts it beside the program; Microsoft's licence applies. The second one only looks: it says `ok` or `MISSING` for each thing, and shows the cards and the folders that will be used.

## 4. Play

```bash
bash linux/play.sh --print-env "/path/to/your/game"
bash linux/play.sh --prepare "/path/to/your/game"
bash linux/play.sh
```

- `--print-env` shows what it would do. It starts and writes nothing.
- `--prepare` prepares the shaders without opening the game. It is optional: otherwise the first start does it. Either way it takes a good while; wait for the count at the top to finish.
- The game folder is remembered, so later the last command is enough.
- `--intro` keeps the game's intro and `--console series-s` uses the Series S mode. `--help` sums it up.

The picture options are in the game, with F10.

## Where everything is

| What | Folder |
|---|---|
| Saved games and settings | `~/.local/share/VIctoryBogdy/data` |
| Logs | `~/.local/share/VIctoryBogdy/logs` |
| Prepared shaders | `~/.cache/victory-bogdy/bogdy-cache` |
| Proton's folder | `~/.local/share/VIctoryBogdy/proton` |

Copy the first one now and then: your saved game is there.

## Update

Unpack the new version into **another empty folder**, not over the old one, and repeat step 3. Your saved games and settings are not in that folder, so they are kept. Copy your saved game first.

## If something fails

- **Something is missing:** run `bash linux/setup.sh --check` again.
- **It closes:** on leaving it says a code (`exit ...`) and where the logs are. 20 and 22 are about the card or its driver; 21, about missing files (unpack the whole ZIP again); 23, about a game version it does not know; 25, that there is no AMD card; 30, about a processor without AVX2; 32, about files of two versions mixed together.
- **With two cards** it may start on the wrong one. Choose with `VKD3D_FILTER_DEVICE_NAME` and `DXVK_FILTER_DEVICE_NAME`, giving part of the right card's name.
- **To use another Proton**, put its folder in `PROTONPATH`.

To tell us, on [Discord](https://discord.gg/Q2qbVBvW9c) or, if you have an account on the site, in an [issue](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues/new): say your distribution, card, Mesa version and the Proton you used, and attach the three files of that run from the logs folder (the `.log`, the `.stdout.log` and the `.exit.json`). They usually hold your user name in the paths: delete it if you do not want to show it. Do not send saved games or game files. Knowing that it went well helps us too.

## What we know is missing

- There is no launcher: no downloads, no automatic updates, no copies of saved games.
- The F2 menu is in the ZIP, but on Windows the launcher turns it on. We have not tried it on Linux.
- The diagnosis of a card hang gives less data than on Windows.
- On a Steam Deck the system and the graphics share the memory, so there is far less for the game. The picture will have to be lowered in F10, and we do not know if that is enough.
- What is not repaired on Windows is not repaired here either: see the [release notes](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/tag/v3.1.1).

More details in `linux/README.md`, inside the ZIP.
