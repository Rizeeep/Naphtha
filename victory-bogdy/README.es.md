<p align="center"><img src="docs/logo.png" alt="VIctory Bogdy" width="136" height="136"></p>

# VIctory Bogdy · Motor 3.1.1 Deluxe (código abierto)

Código fuente del **motor 3.1.1 Deluxe** de VIctory Bogdy: la capa de compatibilidad (`victory-amd.exe`) que ejecuta el título en Windows x64 con tarjetas AMD Radeon RX 6000 o más nuevas (Linux con Proton es experimental). Es software libre bajo GPL-3.0, publicado aquí aparte del launcher.

[English](README.md) · [Discord](https://discord.gg/Q2qbVBvW9c) · [Ko-fi](https://ko-fi.com/bybogdy) · [Soporte](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues) · [Notas de versión](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/src/tag/v3.1.1/docs/releases/v3.1.1.es.md) · [Cambios](CHANGELOG.md)

## Código abierto: motor y launcher

| Parte | Código fuente | Descarga |
| --- | --- | --- |
| **Motor 3.1.1 Deluxe** (`victory-amd.exe`) | este repositorio | lo instala el launcher |
| **Launcher 2.5.0** | [`launcher/`](https://radicle.network/nodes/iris.radicle.network/rad:z32RxRLfr3AgQvW27KqZi7xypXt76/tree/HEAD/launcher) en `rad:z32RxRLfr3AgQvW27KqZi7xypXt76` | [VIctory-Bogdy-Launcher.exe](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/launcher-v2.5.0/VIctory-Bogdy-Launcher.exe) (sin firmar) |

SHA-256 del launcher: `f2856c56c3e8ae1a106a3fff8897352c6cd0309ac679c2f178fd4737129a458d`

Radicle guarda código fuente, no archivos de versión, así que los paquetes listos para usar se descargan de la web del proyecto; los hashes permiten comprobarlos.

## ¿Solo quieres jugar?

No hace falta compilar nada. Descarga el [Launcher 2.5.0](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/launcher-v2.5.0/VIctory-Bogdy-Launcher.exe): baja y verifica la 3.1.1 Deluxe por sí mismo. No se incluyen archivos del juego.

- SHA-256 del ZIP: `fe9aff2762a2bd1983fa89e34d20e9466702994a91cab015452163415c4ebdd6`
- SHA-256 de `victory-amd.exe`: `b8bba70c52eb726016372f81a73412a76e6bbee6915ac97667ca3ad0a852d6df`

## Qué hay en este repositorio

| Carpeta | Contenido |
| --- | --- |
| `apps/` | el ejecutable `victory-amd` |
| `crates/` | librerías del motor: GPU, traducción de shaders, módulos HLE, formatos, núcleo |
| `shaders/` | shaders de sustitución |
| `scripts/` | scripts para compilar, preparar, jugar y empaquetar |
| `linux/` | arranque experimental en Linux (Proton) |
| `docs/`, `packaging/`, `locales/`, `tests/`, `third-party/` | notas, empaquetado, traducciones, pruebas, librerías incluidas |

## Compilar

Windows x64 con el compilador de Rust fijado en `rust-toolchain.toml`, Visual Studio Build Tools (C++ y Windows SDK) y PowerShell 7. Ejecuta `pwsh scripts\BUILD_AMD.ps1`; ver [CONTRIBUTING.md](CONTRIBUTING.md).

Deja tus archivos del juego y partidas fuera de esta carpeta.

## Licencia y créditos

GPL-3.0 (ver [`LICENSE`](LICENSE)). VIctory Bogdy es una versión modificada de otros programas GPL-3.0 (VODKA y otros); cada proyecto y autor está en [`NOTICE.md`](NOTICE.md), y las librerías de terceros en [`THIRD_PARTY_NOTICES.txt`](THIRD_PARTY_NOTICES.txt). El proyecto no implica el respaldo de esos autores.

## Comunidad

Entra en [Discord](https://discord.gg/Q2qbVBvW9c) o [apoya el desarrollo en Ko-fi](https://ko-fi.com/bybogdy). Para avisar de un fallo, [abre una incidencia en la web del proyecto](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues/new) con la versión, tarjeta, controlador y mensaje de error.