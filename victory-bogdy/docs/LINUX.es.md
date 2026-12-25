# VIctory Bogdy 3.1.1 Deluxe en Linux

> **Experimental.** No hay launcher para Linux: se usa la terminal. **Nosotros no hemos abierto la 3.1.1 en ningún Linux**, ni en una Steam Deck. Los guiones están comprobados en Windows, no en un Linux de verdad, así que puede que no arranque o que no se vea bien. Si lo pruebas, cuéntanos cómo te ha ido.

No hay un programa hecho para Linux: se usa el mismo de Windows a través de Proton, que pasa Direct3D 12 a Vulkan.

[English](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/v3.1.1/LINUX.en.md)

## Qué necesitas

- **Una AMD Radeon RX 6000 o más nueva**, con Mesa (RADV) reciente, 25.0 o superior. Con NVIDIA o Intel no arranca.
- **Un procesador de 64 bits con AVX2.**
- **umu-launcher** (el programa `umu-run`), de los paquetes de tu distribución.
- **Proton:** GE-Proton 11-16 o más nuevo, descomprimido en `~/.local/share/Steam/compatibilitytools.d`, o uno oficial instalado desde Steam (Proton Experimental, o Proton 10 o más nuevo).
- `bash`, `curl`, `unzip`, `cabextract` y `sha256sum`. Conviene tener también `vulkan-tools`, para que se reconozca bien la tarjeta.
- **Tu propia copia del juego**, la carpeta donde está `game_scarlett_master.exe`. Aquí no se incluye ningún archivo del juego.
- **Sitio en el disco**, aparte del juego: el programa ocupa menos de 1 GB, pero los shaders preparados ocupan bastante más. Solo la caché de Mesa puede llegar a 10 GB.

## 1. Descargar y comprobar

No hace falta cuenta. El ZIP está partido en cuatro trozos en la [página de la versión](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/tag/v3.1.1). Desde la terminal, en una carpeta nueva:

```bash
web=https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/v3.1.1
zip=victory-bogdy-v3.1.1-windows-x64-x86-64-v3.zip
for n in 001 002 003 004; do curl -fLO "$web/$zip.$n"; done
curl -fLO "$web/SHA256SUMS.txt"
cat "$zip".00[1-4] > "$zip"
sha256sum -c --ignore-missing SHA256SUMS.txt
```

La línea del `.zip` y las de los cuatro trozos tienen que decir que están bien (`OK`). Si alguna no, borra ese trozo, bájalo otra vez y repite las dos últimas órdenes.

## 2. Descomprimir

Entero, en una carpeta vacía de tu carpeta personal:

```bash
mkdir -p ~/victory-bogdy-3.1.1
unzip "$zip" -d ~/victory-bogdy-3.1.1
cd ~/victory-bogdy-3.1.1
```

Las órdenes que siguen se escriben desde ahí. La ruta del programa y la del juego no pueden llevar dos puntos ni barras invertidas.

## 3. Preparar el sistema

```bash
bash linux/setup.sh --install-compiler
bash linux/setup.sh --check
```

La primera baja de Microsoft el compilador de shaders `D3DCompiler_47`, comprueba su SHA-256 y lo deja junto al programa; se aplica la licencia de Microsoft. La segunda solo mira: dice `ok` o `MISSING` (falta) para cada cosa, y enseña las tarjetas y las carpetas que se usarán.

## 4. Jugar

```bash
bash linux/play.sh --print-env "/ruta/de/tu/juego"
bash linux/play.sh --prepare "/ruta/de/tu/juego"
bash linux/play.sh
```

- `--print-env` enseña lo que haría. No arranca ni escribe nada.
- `--prepare` prepara los shaders sin abrir el juego. Es opcional: si no, se hace en el primer arranque. En los dos casos tarda bastante; espera a que acabe la cuenta de arriba.
- La carpeta del juego se recuerda, así que después basta con la última orden.
- `--intro` deja la introducción del juego y `--console series-s` usa el modo Series S. `--help` lo resume.

Las opciones de imagen están en el juego, con F10.

## Dónde queda cada cosa

| Qué | Carpeta |
|---|---|
| Partidas y ajustes | `~/.local/share/VIctoryBogdy/data` |
| Registros | `~/.local/share/VIctoryBogdy/logs` |
| Shaders preparados | `~/.cache/victory-bogdy/bogdy-cache` |
| Carpeta de Proton | `~/.local/share/VIctoryBogdy/proton` |

Haz de vez en cuando una copia de la primera: ahí está tu partida.

## Actualizar

Descomprime la versión nueva en **otra carpeta vacía**, no encima de la vieja, y repite el paso 3. Tus partidas y ajustes no están en esa carpeta, así que se conservan. Haz antes una copia de la partida.

## Si algo falla

- **Falta algo:** repite `bash linux/setup.sh --check`.
- **Se cierra:** al salir dice un código (`exit ...`) y dónde están los registros. El 20 y el 22 son de la tarjeta o de su controlador; el 21, de archivos que faltan (descomprime otra vez el ZIP entero); el 23, de una versión del juego que no reconoce; el 25, de que no hay una tarjeta AMD; el 30, de un procesador sin AVX2; el 32, de archivos de dos versiones mezclados.
- **Con dos tarjetas** puede empezar en la que no es. Elige con `VKD3D_FILTER_DEVICE_NAME` y `DXVK_FILTER_DEVICE_NAME`, poniendo parte del nombre de la buena.
- **Para usar otro Proton**, pon su carpeta en `PROTONPATH`.

Para avisarnos, en [Discord](https://discord.gg/Q2qbVBvW9c) o, si tienes cuenta en la web, en una [incidencia](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/issues/new): di tu distribución, tarjeta, versión de Mesa y Proton usado, y adjunta los tres archivos de esa partida que hay en la carpeta de registros (el `.log`, el `.stdout.log` y el `.exit.json`). Suelen llevar tu nombre de usuario en las rutas: bórralo si no quieres enseñarlo. No mandes partidas ni archivos del juego. También nos sirve saber que te ha ido bien.

## Lo que sabemos que falta

- No hay launcher: ni descargas, ni actualizaciones solas, ni copias de partidas.
- El menú F2 viene en el ZIP, pero en Windows lo activa el launcher. En Linux no lo hemos probado.
- El diagnóstico de los cuelgues de la tarjeta da menos datos que en Windows.
- En una Steam Deck la memoria se comparte entre el sistema y los gráficos, así que hay mucha menos para el juego. Habrá que bajar la imagen en F10, y no sabemos si llega.
- Lo que está sin arreglar en Windows tampoco lo está aquí: mira las [notas de la versión](https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/tag/v3.1.1).

Más detalles, en inglés, en `linux/README.md`, dentro del ZIP.
