# Naphtha

Play GTA VI on PC as an anime character. Naphtha is a mod menu (a fork of Kerosene) plus a patch for the
compatibility layers that lets the game draw custom player models, with voices and emotes.

Free, and always will be.

## Supported ports

| Port | Version | Notes |
|---|---|---|
| VIctory Suspect | 1.2.0 | NVIDIA cards. Tested in game. |
| larp-more-better | 0.9.1 | Tested in game. |
| larp-more-better | 0.8.1 | Tested in game. |
| VIctory Bogdy | 3.1.1 | AMD Radeon RX 6000 or newer only. Not tested in game yet. |

You need the port already installed and working, with your own copy of the game.

## Install

1. Download `ModInstaller.exe` from the [latest release](https://github.com/Rizeeep/Naphtha/releases/latest).
2. Close the game and the port's launcher.
3. Run the installer, press **Detect** and then **Install**. It finds the port, keeps a restore point of the
   original files and replaces the port's program with the patched one.
4. Get the character packs (below) and add them from the same window.
5. Start the game from the port's own launcher, as always.

When the port updates, run the installer again. **Uninstall** puts the original files back.

## Characters

The character packs are not in this repository. Links and install order:
<https://www.patreon.com/rizeep/posts/naphtha-packs-179327778>

Do not unzip or rename the packs; the installer reads them as they are.

## Good to know

- Naphtha can get in the way of other mod menus. On VIctory Suspect the installer asks to switch off the
  port's own menu and switches it back on when you uninstall.
- On VIctory Suspect the first start after installing takes a long time: the port prepares its shaders again.
- On larp-more-better 0.9.1 the port's launcher asks to run its setup again after installing or removing the mod.
  It keeps the texture packs you already have.
- larp-more-better may ask once for an NVIDIA setting with administrator rights. That comes from the port.
- larp-more-better ignores the draw distance, pedestrian and traffic settings that other ports have.

## Source

- `installer` – the installer. Build it with `build.ps1`; it needs nothing but Windows.
- `larp-more-better` (0.8.1), `larp-more-better-0.9.1`, `victory-bogdy`, `victory-suspect` – the patched sources of each port. `BUILD-PATCHED.txt`
  in each folder says how its executable was built.

Everything here is GPL-3.0. See [CREDITS.md](CREDITS.md) and the `licenses` folder.
