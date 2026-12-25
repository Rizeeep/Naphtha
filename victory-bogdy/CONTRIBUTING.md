# Contribuir / Contributing

**Español** · [English](#english)

Gracias por querer ayudar. El repositorio oficial es <https://git.victorybogdy.com/victory-bogdy/victory-bogdy>:
las incidencias y los PR van allí. Licencia GPL-3.0-only: al enviar un cambio aceptas que se publique bajo ella.

## Antes de empezar

- Solo AMD Radeon. Un cambio para otra marca no se acepta aquí.
- No subas ficheros del juego, volcados, capturas de contenido del juego, copias de seguridad, claves ni
  DLL/EXE (el `.gitignore` los excluye; no lo evites).
- Si tomas código de otro proyecto, comprueba su licencia. De proyectos GPL-3.0 (vodka, vodka-rdna, larp, larp-amd) se
  puede adaptar el código **acreditando** al autor en `NOTICE.md` (qué fichero, de dónde, commit o PR). Del código
  GPL-2.0 solo se toman ideas, nunca código. Xenia (BSD-3) se puede usar acreditando.
- Cada cambio de comportamiento lleva un interruptor `BOGDY_*`, una prueba y una línea de log que lo haga visible.
  Nunca se baja la calidad de las texturas.

## Cómo

1. Una rama por tema desde `main` (`feat/...`, `fix/...`, `docs/...`).
2. Commits tipo Conventional Commits (`fix(gpu): ...`). Tu correo no tiene por qué ser real: usa uno `noreply`.
3. Compila y prueba (ver el README): `cargo test --workspace` en verde, más las comprobaciones
   `scripts\CHECK_SWITCHES.ps1`, `scripts\CHECK_LINUX_PARITY.ps1` y `scripts\CHECK_OPEN_SOURCE.ps1`.
4. **Windows y Linux a la vez**: si tocas `scripts\ENV_AMD.ps1`, `PLAY_AMD.ps1` o `PREPARE_AMD.ps1`, porta el cambio a
   `linux/env_amd.sh` / `linux/play.sh` y ejecuta `CHECK_LINUX_PARITY.ps1 -Update`. La tabla de `linux/README.md`
   dice qué fichero tocar para cada tipo de interruptor.
5. Un interruptor nuevo para el motor: añade su uso en Rust y ejecuta `scripts\CHECK_SWITCHES.ps1 -Update`.
6. PR pequeños (idealmente menos de 200 líneas), con qué cambia, por qué y cómo se probó. Incluye logs si es un fallo.

## Seguridad

Para un fallo de seguridad no abras una incidencia pública: avisa en privado a quien mantiene el repositorio.

---

## English

Thanks for helping. The official repository is <https://git.victorybogdy.com/victory-bogdy/victory-bogdy>: issues and
pull requests go there. Licence GPL-3.0-only: by sending a change you agree it is published under it.

**Before you start.** AMD Radeon only; changes for other makers are not accepted here. Never commit game files, dumps,
game captures, backups, keys or DLL/EXE files (`.gitignore` excludes them; do not work around it). If you take code from
another project, check its licence: code from GPL-3.0 projects (vodka, vodka-rdna, larp, larp-amd) may be adapted
**with credit** in `NOTICE.md` (file, source, commit or PR); from GPL-2.0 projects take ideas only, never code; Xenia
(BSD-3) may be used with credit. A change of behaviour comes with a `BOGDY_*` switch, a test and a log line that makes it
visible. Texture quality is never lowered.

**How.** One branch per topic from `main`. Conventional Commits. Your email need not be real: use a `noreply` one.
Build and test (see the README): `cargo test --workspace` green, plus `scripts\CHECK_SWITCHES.ps1`,
`scripts\CHECK_LINUX_PARITY.ps1` and `scripts\CHECK_OPEN_SOURCE.ps1`. **Windows and Linux together**: if you change
`scripts\ENV_AMD.ps1`, `PLAY_AMD.ps1` or `PREPARE_AMD.ps1`, port the change to `linux/env_amd.sh` / `linux/play.sh` and run
`CHECK_LINUX_PARITY.ps1 -Update`; the table in `linux/README.md` says which file to touch for each kind of switch. For a
new engine switch, use it in Rust and run `scripts\CHECK_SWITCHES.ps1 -Update`. Keep PRs small (ideally under 200 lines),
say what changes, why and how it was tested; add logs for a bug.

**Security.** Do not open a public issue for a vulnerability: tell the maintainers privately.
