# VIctory Bogdy 3.1.1 Deluxe

## Español

**Descomprime y doble clic.** Este ZIP trae lo necesario para jugar sin el launcher: el programa,
`SDL3.dll`, `D3D12\D3D12Core.dll` (DirectX Agility SDK 1.620.2), `fsr\` (AMD FSR SDK 2.4.0), `xess\`
(Intel XeSS SDK 3.0.2), los shaders de sustitución y los scripts.

1. Descomprime el ZIP completo (con sus carpetas) en una carpeta tuya, por ejemplo `C:\VIctoryBogdy`.
2. Doble clic en **`JUGAR.cmd`**. La primera vez te pide la carpeta del juego (la que contiene
   `game_scarlett_master.exe`) y la guarda en `game-folder.txt`. Para cambiarla, borra ese archivo.
3. **`PREPARAR.cmd`** crea sin abrir el juego los shaders y pipelines; la siguiente partida los reutiliza.

Necesitas Windows x64, un procesador con AVX2/BMI2/FMA, tu propia instalación autorizada del juego,
[PowerShell 7](https://aka.ms/powershell-release?tag=stable) y el
[Visual C++ Redistributable x64](https://aka.ms/vs/17/release/vc_redist.x64.exe). Solo AMD Radeon. Registros: `%LOCALAPPDATA%\VIctoryBogdy\amd-preload-v1\logs`.

**Linux (experimental, sin probar):** arranque por terminal con Proton, ver `linux/README.md`.

Licencias: `LICENSE` (GPL-3.0-only, GNU GPL version 3), `NOTICE.md`, `THIRD_PARTY_NOTICES.txt` y
`licenses\THIRD-PARTY.txt`.

## English

**Extract and double-click.** This ZIP holds what is needed to play without the launcher: the program,
`SDL3.dll`, `D3D12\D3D12Core.dll` (DirectX Agility SDK 1.620.2), `fsr\` (AMD FSR SDK 2.4.0), `xess\`
(Intel XeSS SDK 3.0.2), the replacement shaders and the scripts.

1. Extract the whole ZIP (with its folders) to a folder of your own, for example `C:\VIctoryBogdy`.
2. Double-click **`PLAY.cmd`**. The first time it asks for the game folder (the one holding
   `game_scarlett_master.exe`) and keeps it in `game-folder.txt`. Delete that file to choose another.
3. **`PREPARAR.cmd`** makes the shaders and pipelines without the game; the next start reuses them.

You need Windows x64, a CPU with AVX2/BMI2/FMA, your own authorized game installation,
[PowerShell 7](https://aka.ms/powershell-release?tag=stable) and the
[x64 Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe). AMD Radeon only. Logs: `%LOCALAPPDATA%\VIctoryBogdy\amd-preload-v1\logs`.

**Linux (experimental, untested):** started from a terminal with Proton, see `linux/README.md`.

Licences: `LICENSE` (GPL-3.0-only, GNU GPL version 3), `NOTICE.md`, `THIRD_PARTY_NOTICES.txt` and
`licenses\THIRD-PARTY.txt`.
