# VIctory Suspect 1.0.0 - motor (NVIDIA Edition)

Capa de compatibilidad para ejecutar el título en Windows x64 con tarjetas NVIDIA. Desarrollado por Suspect a partir del
código de VIctory Bogdy V2.5.0. En un PC sin tarjeta NVIDIA el motor se detiene y lo explica.

| Tarjeta | Escalado | Generación de fotogramas | Reflex |
|---|---|---|---|
| RTX 50 / RTX 40 | DLSS, DLAA, Ray Reconstruction | DLSS (RTX 40: 2x; RTX 50: hasta 6x, sin probar por encima de 2x), FSR o XeSS | sí |
| RTX 30 / RTX 20 | DLSS, DLAA, Ray Reconstruction | FSR o XeSS (2x) | sí |
| GTX 16 | FSR | FSR o XeSS (2x) | sí |

FSR sigue dentro porque es el escalador de las tarjetas NVIDIA sin DLSS y, con XeSS, la única generación de fotogramas de
las RTX 20 y 30. Las bibliotecas de NVIDIA (DLSS, Streamline) no van en el paquete.

- Compilar: `..\scripts\build-engine.ps1`. Empaquetar: `..\scripts\package-engine.ps1`.
- Pruebas: `scripts\check.ps1`. Qué está probado y qué falta: `..\TEST_RESULTS.md`.
- Variables de entorno: `docs\environment-variables.md`. Cambios: `CHANGELOG.md`.
- Se usa con `VIctory-Suspect-Launcher.exe`; el ejecutable del motor es `victory-suspect.exe`.
- Los nombres internos (`bogdy-*`, `SUSPECT_*`) son los del programa del que procede.
- Licencia: GPL-3.0-or-later (`LICENSE`). Créditos y avisos de terceros: `NOTICE.md` y `packaging\licenses`.
