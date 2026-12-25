# Variables de entorno de VIctory Suspect v1.0beta (NVIDIA Edition)

El motor lee variables con prefijo `SUSPECT_` (heredado de VIctory Bogdy V2.5.0, su base) y unas pocas `VICTORY_*`.
La lista completa de las `SUSPECT_*` que lee está en `scripts\engine-switches.txt`; `scripts\CHECK_SWITCHES.ps1` avisa si
se queda atrás y `-Update` la escribe otra vez. Para jugar no hace falta ninguna: el launcher pone las suyas y F10 cambia
los ajustes. Una variable puesta gana al fichero de ajustes.

Toda `SUSPECT_*` fuera de `RUNTIME_ONLY` (`crates/bogdy-gpu/src/pipeline/manifest.rs`) entra en la identidad de la caché de
pipelines: cambiarla los prepara otra vez.

## Lo que pone el launcher

| Opción del launcher | Variable del motor | Notas |
|---|---|---|
| Modo de imagen | `VICTORY_PICTURE_MODE` | gana sobre `settings.ini`; solo si se elige un modo |
| Memoria de la tarjeta | `SUSPECT_NV_VRAM_GUARD`, `SUSPECT_VRAM_TARGET_PCT`, `SUSPECT_KEPT_MIPS_MB` | perfil Automática: `SUSPECT_NV_VRAM_GUARD=auto` (la guarda solo con menos de 10 GiB de presupuesto); arranque seguro: `1`; Personalizada: lo elegido |
| Presupuestos de streaming | `--stream-budget` / `--card-budget` (MB) | argumentos del motor |
| Caché de descompresión | `SUSPECT_INFLATE_CACHE_MB` | 0 o 128-2048 |
| Pruebas de rendimiento | `SUSPECT_NV_*`, `SUSPECT_FRAME_TIMES` | apagadas mientras no se activen |


## Interfaz F10 / F9 / carga

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_PRELOAD_HOLD | off | `1` = el jugador no tiene control hasta que todos los pipelines listados están hechos (tarjeta de carga centrada) |
| SUSPECT_PRELOAD_HOLD_MAX_S | 900 | segundos máximos de espera; después se devuelve el control |
| SUSPECT_MENU_EXPERT | sin definir | 1 = F10 muestra también la página "Avanzado" |
| SUSPECT_MENU_KEY, SUSPECT_MONITOR_KEY | F10, F9 | teclas del menú y del monitor: F1-F4, F9-F11, Insert o Home, y no la misma; filas F10 "Tecla del menú" y "Tecla del monitor" |
| SUSPECT_MONITOR_CORNER | top left | posición del monitor: top left, top centre (también `top center`), top right, bottom left, bottom right. Arriba en el centro se coloca bajo el progreso de shaders mientras se ve |
| SUSPECT_MONITOR_OPACITY | 85% | opacidad del fondo del monitor, 50%-100% |
| SUSPECT_MONITOR_GPU, _CPU, _MEMORY, _SENSORS, _GRAPH, _MODES | on | `off` = ese grupo de datos del monitor no se muestra (y los sensores no se leen) |
| SUSPECT_DRIVER_TIMES | on | Una vez por segundo pide al driver los informes de latencia de Reflex (NvAPI, solo lectura) de los últimos fotogramas: el monitor F9 avanzado muestra con ellos la carga real de la GPU, el render de un fotograma (mediana y p95) y simulación, envío y presentación; también van a la línea `driver times` del log. Necesita Reflex encendido o DLSS Frame Generation en marcha; sin ellos el monitor dice por qué no hay. Tras 5 rechazos del driver deja de pedir. `0` = no pide nada |
| SUSPECT_SETTINGS_FROM | sin definir | `stable` = este arranque parte de los últimos ajustes estables (`settings.stable.ini`); los anteriores quedan en `settings.before.ini` |
| SUSPECT_LANGUAGE | auto (idioma de Windows) | idioma de F10/F9/tarjeta: en, es (también fila F10 "Idioma") |
| SUSPECT_RT_PRESET | full | off / lite / full: valores de las opciones rt_* del juego (fila F10 "Trazado de rayos"). Desde la v1.0.1 beta2 off y lite ya no reajustan (refit) los BLAS en movimiento cada 2 frames: hacía parpadear a los personajes |
| SUSPECT_RT | hardware | hardware / off: off = los rayos trazan un TLAS vacío (fila F10 "Trazado de rayos (motor)", página Trazado de rayos; al arrancar). La variable gana a la fila |
| SUSPECT_FRAME_RATE | la del juego | 20/30/40/60/120/unlimited (= 240): límite de FPS del juego (fila F10 "Límite de FPS", en vivo) |
| SUSPECT_VSYNC | off | on = Present(1) (sin tearing, limita a la frecuencia de la pantalla); fila F10 "V-Sync" (al arrancar) |
| SUSPECT_RT_REFIT_EVERY | 1 | 1-8: frames entre dos refits de un BLAS, con cualquier preset (más de 1 hace parpadear a los personajes con RT) |
| SUSPECT_ANISOTROPY | 0 = la del juego | 2/4/8/16: anisotropia minima de los samplers lineales del juego (fila F10 Texturas) |
| SUSPECT_DLSS_PRESET | K | J/K/L/M (fila F10) |
| SUSPECT_EXPOSURE | 0.0 | -2.0..+2.0 EV sobre la imagen final, en vivo (fila F10 "Exposure"); con 0 la imagen se copia como antes |
| SUSPECT_FPS_MODE | off | off / on / max: 60% (max ~40%) de peatones y coches, sombras locales, reflejos y espejos bajos, objetos diminutos fuera (solo donde el fichero deja la opción en defecto); al inicio |
| SUSPECT_CVV | off | 1 = memoria de tarjeta visible por CPU via NVAPI (BAR1 > 256 MiB) donde no hay heaps GPU_UPLOAD; al inicio |
| VICTORY_PAD_A ... VICTORY_PAD_RIGHT | el propio botón | reasignación de botones del mando (A, B, X, Y, LB, RB, LS, RS, View, Menú, Up, Down, Left, Right; página F10 Mando), en vivo; `VICTORY_PAD_REMAP=0` las apaga todas |
| SUSPECT_FG_PACE_MADE | 0 | 1 = los pasos entre imagenes de FG (FSR/DLSS propio) empiezan cuando la GPU ha hecho la primera generada (como mucho un paso tarde); off por defecto: medido fuera, bajaba el juego de 60 a ~43 fps con FSR FG 2x |
| SUSPECT_FG_SHOWN_METER | on | 0 = sin la línea "frame generation shown" cada 5 s en el log (ritmo real de imagenes) ni las marcas de tiempo de la tarjeta al final de la lista que pone cada imagen en la ventana (parte `ready on the card` de esa línea: cuándo la cola de la swap chain llegó a cada present) |
| SUSPECT_DS_TRIGGER_STRENGTH_L | strong (o `SUSPECT_DS_TRIGGER_STRENGTH`) | fuerza de los efectos del gatillo izquierdo del DualSense: strong, medium, weak, off (fila F10 Mando "Fuerza del gatillo izquierdo"), en vivo |
| SUSPECT_DS_TRIGGER_STRENGTH_R | medium (o `SUSPECT_DS_TRIGGER_STRENGTH`) | igual para el gatillo derecho; por defecto medium porque strong era demasiado al disparar (fila F10 "Fuerza del gatillo derecho"), en vivo |
| SUSPECT_DS_LEFT_AIM | on | con un efecto de arma o resistencia del juego en R2 y nada en L2 (el juego de PC solo manda efectos a R2), L2 recibe una resistencia ligera de apuntar (zona 3+, fuerza 3); `0` = como antes |
| SUSPECT_VIGNETTE | on | `0`/off = sin viñeta en las esquinas de la imagen final (fila F10 Imagen "Viñeta"); al inicio |
| SUSPECT_AIM_VIGNETTE | on | `0`/off = sin viñeta oscura al apuntar o ir rápido (fila F10 Imagen, solo build 1.0.2.1); al inicio |
| SUSPECT_WEATHER_FIX | off | `1`/`on` = arreglos del tiempo dinámico (el tiempo vuelve a cambiar con las horas y estaciones; fila F10 Imagen "Corrección del tiempo dinámico"); parchea el juego al inicio |
| SUSPECT_RAIN_FIX | off | `1`/`on` = devuelve la lluvia que falta en el modo libre (VODKA 0.7.4); la fila F10 Imagen "Arreglo de la lluvia" lo cambia al momento; misiones y escenas conservan su propia lluvia |
| VICTORY_DISCORD_PRESENCE | on | Discord Rich Presence del motor (proceso auxiliar de PowerShell 7 por la pipe local). Esta edición aún no tiene aplicación propia en Discord, así que no se muestra nada todavía; `0`/off la quita (fila F10 Imagen "Discord Rich Presence", en vivo). Un solo dueño: el motor mientras el juego corre; el launcher no pone presence propia, solo pasa `VICTORY_DISCORD_PRESENCE=0` si el jugador la apaga |
| VICTORY_SKIP_INTRO | off | `1`/on = salta los vídeos de arranque (fila F10 Imagen "Saltar vídeos de introducción"); al inicio |
| VICTORY_SKIP_INTRO_LIST | `#3840x2160x450` | vídeos a saltar con `VICTORY_SKIP_INTRO`: nombres (`*` al final = prefijo) o forma `#ANCHOxALTOxFRAMES`; el juego abre los vídeos sin nombre legible, por eso el defecto es la forma del vídeo de arranque |
| VICTORY_PICTURE_MODE | (settings.ini `picture_mode`) | modo Xbox Series S/X: consola, salida (`SUSPECT_RESOLUTION`) y opciones (motor: gana sobre settings.ini). El launcher lo envia solo si se elige un modo en su lista |

F10 solo ofrece filas para tarjetas NVIDIA: DLSS, DLAA, modo y preset de DLSS, Ray Reconstruction, generación de
fotogramas (DLSS en RTX 40/50; FSR o XeSS en las demás), Reflex, Frame Warp y nitidez. El contador F9 de shaders hechos
en juego debe quedar en 0 después de prepararlos.

Otras: `SUSPECT_D3D12_DRED=1` tras un cuelgue de GPU (una vez), `SUSPECT_MIP_BIAS=-0.5`, `SUSPECT_ARENA_KEEP=256`,
`SUSPECT_DENORMALS=flush`, `SUSPECT_ADAPTER=<nombre>` para elegir una tarjeta concreta del equipo.

## Opciones de prueba (todas apagadas por defecto)

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_TEX_KEEP_RECENT | sin definir = off (`1`/`on` = 10 s, o segundos 1-600) | los recortes de texturas guardadas y el techo del guard paran en una textura guardada hace menos de N s; salvo uso >= 95% del presupuesto |
| SUSPECT_TEX_KEEP_FLOOR_MB | 512 (solo con TEX_KEEP_RECENT) | suelo de texturas guardadas que los recortes no bajan |
| SUSPECT_KEEP_QUAD | sin definir | `all` = `SUSPECT_KEEP_GRAPHICS_PIPELINES=all` si esta no está definida: mantiene hechos los pipelines gráficos y sus variantes quad (suelo 4 GiB de RAM) |
| SUSPECT_DSTORAGE_PRIORITY | sin definir = normal | prioridad de los hilos dstorage: `normal`, `above`, `below`, `lowest` |
| SUSPECT_THIN_BOOST | sin definir | `highest` = el traductor de listas al que espera un submit sube a +2 (en vez de +1) solo mientras se espera. Solo cambia prioridades, no imagen. Runtime-only |
| SUSPECT_THIN_REWRITE_BOOST | 0 | `1` = el hilo del título que reescribe una tabla global sube a HIGHEST mientras tiene los cerrojos y recupera su prioridad al soltarlos. Runtime-only |
| SUSPECT_THIN_SLOW_MS | 0 | umbral en ms de la línea de diagnostico `deferred lists: slow submission` (quien termino ultimo, tiempos y cerrojos). `0` = apagado. Runtime-only |
| SUSPECT_COPY_ON_GRAPHICS | 0 | copias de subida en la cola grafica (sin probar en juego) |
| SUSPECT_WHOLE_GEOMETRY | 0 | geometria streamed entera en VRAM, solo con >= 14 GiB dedicados |
| SUSPECT_FSR_FG_PROXY | 0 | `1` = la generación de fotogramas FSR usa la swap chain de FidelityFX en vez del ritmo propio. `SUSPECT_FSR_FG_PACING_TUNING=1` opcional |
| SUSPECT_FSR_HUDLESS | 0 | `1` = la generación de fotogramas FSR recibe la imagen sin HUD, contra su estela |
| SUSPECT_CMP_SAMPLER_FIX | 0 en NVIDIA | traductor: un sampler estatico de comparacion pierde su reduccion (min/max); entra en la clave de shaders |
| SUSPECT_NO_LIVE_QUADS | 0 | `1` = los pixeles descartados salen en el descarte en vez de seguir con su quad; entra en la clave de shaders |
| SUSPECT_COHERENT_VIEWS | 0 | `1` = vistas UAV coherentes en los programas compute con barreras de grupo; entra en la clave de shaders |
| SUSPECT_LDS_JOIN | sin definir = off | `1`/`on` = traductor (experimental, para A/B): en los programas compute cuya onda de consola de 64 corre como dos ondas de 32, las dos mitades se esperan menos veces alrededor de la memoria de grupo (LDS): entre escrituras de un mismo relleno constante y ante accesos a direcciones constantes que no tocan lo que otro acceso tocó desde la última espera. Donde no se puede probar, la espera se queda. Entra en la clave de shaders: sus traducciones se guardan aparte y no tocan las normales. **El primer arranque con ella encendida prepara otra vez los shaders afectados** (la clave cambia para todos, así que se traducen todos de nuevo una vez, aunque solo cambian de verdad esos programas compute); al quitarla vuelven las traducciones normales ya guardadas. Ponerla a `0` también tiene claves propias (otra preparación): para apagarla, déjala sin definir. Si aparecen parpadeos, puntos blancos o manchas negras en sombras, niebla, faros o agua, apágala |
| SUSPECT_D16_BIAS | 1 | el sesgo de profundidad de 16 bits de la consola se multiplica por 256 en la profundidad de 24 bits del PC; `0` = sin corregir |

Informe de fallo (solo de ejecución):

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_CRASH_MINIDUMP | 1 | tras una excepción que nadie maneja (p. ej. 0xc0000005), `crashes.log` lleva además una línea `host GPU; card ...; driver ...; card memory ...; settings: ...; N flights in the line, pipelines ...` (tarjeta, driver, VRAM, ajustes y pipelines en vuelo; con `SUSPECT_D3D12_DRED=1` el informe de un device removed ya incluye DRED) y se escribe `crash.dmp` junto a él: minidump pequeño (hilos y módulos; pilas recortadas a sus punteros de marco, rutas de módulos recortadas al nombre, sin heap ni memoria del juego ni entorno), uno solo (el siguiente lo reemplaza) y se borra si pasa de 24 MiB. `0`/`off` = sin minidump (la línea del informe se mantiene) |

Lecturas fuera de rango (solo de ejecución: no entra en la identidad del manifest; no cambia lo que dibuja un juego valido):

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_ZERO_UNSET_VIEWS | 0 (opt-in) | un constant buffer view de raiz que el título no puso o cuya dirección no tiene copia en el host, y las tablas de strides/desplazamientos de un shader que elige buffers por slot cuando no hay heap de vistas, se enlazan a un buffer de ceros (antes quedaban sin enlazar: lectura indefinida en el host). `1`/`on` lo enciende; apagado = como antes |
| SUSPECT_CUT_INPUT_VIEWS | 0 (opt-in) | una vista de vertex/index buffer más larga que su copia en el host se recorta a los bytes que la copia tiene desde la dirección de la vista (una vista más larga que su buffer no es válida en el host); un índice sin ningún byte detrás descarta ese draw y un slot de vértices sin bytes queda sin enlazar. Una vista válida no cambia. `1`/`on` lo enciende; apagado = como antes |

La línea periodica `N fps, ... draws/frame; dropped per frame: ...` termina, solo si hubo algo que contar, con `; list work cut per frame: A host lists
not sent (held nothing), empty draws B seen C skipped, empty dispatches D seen E skipped, empty mesh dispatches F seen G skipped (modo)`. "seen" se cuenta
también con el interruptor apagado (lo que cortaría); "skipped" solo con el encendido. "host lists not sent" ya estaba encendido de siempre
(una lista del título sin trabajo de GPU no se envia).

Tirones en explosiones o efectos con los shaders ya preparados: probar `SUSPECT_PRELOAD_NO_DEPTH=all` (mantiene cargados los
pipelines sin profundidad que no son sombras; suelo de 4 GiB de RAM).

Mouse y teclado: `SUSPECT_MNK=0` lo apaga; `SUSPECT_MNK_BINDINGS=<ruta>` elige otro `bindings.ini`. La reasignación de teclas
ya existe: se edita `bindings.ini` (se crea solo en la primera partida, se relee en caliente).
`SUSPECT_MNK_RADIO_KEYS` (defecto on; `0` = como antes): con la rueda de radio / vehículo abierta (mantener Q), las teclas de
mover (W/A/S/D) apuntan el stick derecho y eligen emisora sin ratón; mientras se pulsan, el coche no gira ni acelera.

## Rendimiento (CPU, tirones, preparación)

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_HEAP_DIRECT | 0 | el heap de descriptores alimentado se escribe directamente en memoria de tarjeta mapeada (sin copia por la copy queue ni espera); `1` lo enciende |
| SUSPECT_JOIN_WAKE | 1 (desde la v1.0.1, como LMB v0.7.0; antes 0) | `1` = cuando el hilo principal espera un task-graph sin terminar, despierta los workers dormidos si hay trabajo en cola (pools 0 y 1); `all` despierta todos; `report` solo cuenta; `0` = nada, como en 1.0.0. Solo la build conocida, comprobando antes 8 trozos de su código. No cambia prioridades (LMB sube la del hilo principal; eso no se ha traído). Log cada 5 s: `join wake per 5 s: main joins= ... wake_calls= woken pool0= pool1= spill= ... descriptor waits= wake_calls=` |
| SUSPECT_JOIN_WAKE_SPILL | on | Con `SUSPECT_JOIN_WAKE=1`: si en el pool 0 hay más trabajo que workers, despierta también workers del pool al que desborda, como LMB. `0` = solo pools 0 y 1 |
| SUSPECT_JOIN_WAKE_DESC | on | Con `SUSPECT_JOIN_WAKE`: el mismo aviso justo antes de que el hilo principal se bloquee en la espera de descriptores del juego (title+0x5df640), como LMB (`LARP_JOINWAKE_5DF640`). `0` = esa espera como la del juego |
| SUSPECT_JOIN_WAKE_LEAN | 0 | `1` = el aviso sin contar nada (sin la línea de 5 s) y leyendo las colas solo hasta donde hace falta, como `LARP_JOIN_WAKE_LEAN` |
| SUSPECT_WAIT_SPIN_US | 0 | microsegundos (0-200) de sondeo antes de bloquear en `WaitForSingleObject(Ex)` no alertables del título; p. ej. `50` |
| (sin variable) esperas en juego | - | la línea "pipeline: stall on draw/dispatch" dice `made_from` (from_blob / compiled / unknown) y la de episodios de espera suma las esperas en juego por tipo y sus ms en la llamada del driver |
| SUSPECT_PIPELINE_STUCK_S | 180 | si en la espera de pipelines del arranque no se hace ninguno en estos segundos (con algunos esperando), el juego deja de esperarlos y lo dice en el log (antes podía quedarse para siempre en la pantalla de carga); `0` = sin límite, mínimo 30 |
| SUSPECT_DSTORAGE_WORKERS | según la CPU y la RAM | Hilos que leen y descomprimen los datos del juego (1-64), todos con prioridad normal. Sin ella: hasta 8, y con 12 hilos de CPU o menos 2, más 2 de apoyo con poca prioridad |
| SUSPECT_DSTORAGE_ADAPTIVE | 1 (desde la v1.0; `0` = lo que pida el título) | DirectStorage con un mínimo de staging según la RAM (128 MiB con 20+ GiB, 64 con 14+, si no los 32 del título) y como mucho 8 workers por defecto (en CPUs de 12 hilos o menos ya son 2) |
| SUSPECT_DSTORAGE_STAGING_MB | (sin poner) | tamaño de staging de DirectStorage en MiB (16-1024), pida lo que pida el título |
| SUSPECT_DSTORAGE_ORDER | oldest (prueba v1.0.1) | `oldest` = de las 16 colas de streaming del juego empieza antes la lectura del lote más antiguo (el juego solo usa el lote más antiguo sin terminar); las demás colas conservan su parte. `share` = como antes, los bytes repartidos entre las colas. Mismo trabajo de disco; se juzga por `batch_mean_ms` y `batch_worst_ms` de la línea de lecturas |
| SUSPECT_DSTORAGE_JOIN_KB | 512 (prueba v1.0.1) | Las lecturas de una cola que siguen a la anterior en el mismo archivo (a 4 KB o menos) se leen de una vez, hasta este tramo en KB (64-1024) y 16 lecturas; cada una la descomprime el hilo que la leyó y se completa por separado. `0` = una lectura del disco por petición, como antes. Se juzga por `disk_reads`, `joins`, `per_join`, `split` y `p95_ms` de la línea de lecturas |
| SUSPECT_DSTORAGE_BURST | sin poner = como antes (2 de apoyo con 12 hilos de CPU o menos y sin E-cores) | Hilos de apoyo con poca prioridad que solo despiertan con cola larga o lecturas urgentes esperando: `0` = ninguno, de `1` a `14` = ese número (también en CPU con E-cores). Con `SUSPECT_DSTORAGE_WORKERS` puesto no hay hilos de apoyo; `SUSPECT_THREAD_CAP` sigue limitándolos. El log de arranque dice `burst` y `burst_asked` |
| SUSPECT_DSTORAGE_RESOURCE_RETRY | 1 | Una lectura de archivo que Windows rechaza por falta de recursos del sistema (error 1450) se parte en trozos más pequeños (hasta 64 KB) y se reintenta tras esperas de 10, 50 y 200 ms, como mucho 500 ms en total, en vez de fallar la petición (lo que para el juego). Cualquier otro error falla como antes. `0` = como antes. Cada reintento suma en `retries` de la línea de lecturas |
| SUSPECT_DSTORAGE_KEEP_FREE_GB | 10 (v1.0.1) | Reserva de espacio libre del almacén de resultados descomprimidos (`dstorage` dentro de la caché): deja de guardar entradas si guardar más dejaría su unidad con menos de estos GB libres. Mira el espacio libre con la primera entrada y después cada 256 MiB guardados; si Windows no sabe decirlo, tampoco guarda más. Lo dice una vez en el log (`dstorage store: its drive is nearly full`) y no borra nada: lo ya guardado se sigue usando. `0` = sin reserva, como antes (solo el límite de `SUSPECT_DSTORAGE_CACHE_GB`, 256 por defecto). Las líneas `dstorage store: read` y `new` dicen `keep_free_gb` y `drive_free_gb` |
| SUSPECT_DSTORAGE_STORE_ZLIB | on (como VODKA 0.7.7) | `0`/off = sin él; por defecto el almacén de resultados descomprimidos guarda también las peticiones solo zlib (hasta ahora solo BCPack) y las sirve en la partida siguiente sin descomprimir. Solo las de 16 KiB o más de destino (en las pequeñas, buscar y leer más bytes puede costar más que descomprimir) y hasta `SUSPECT_DSTORAGE_ZLIB_CAP_MB`. Con menos de 15 GiB de RAM (o `SUSPECT_INFLATE_CACHE_MB=0`) las de hasta 4 MiB no pasan por el almacén. La línea `dstorage store: plain zlib requests so far` (en la primera búsqueda y luego a las 1024, 2048, 4096...) dice búsquedas, aciertos y MB servidos, entradas y MB guardados, rechazadas por límite o por cola llena y MB zlib en el almacén. Pasará a defecto solo si la prueba A/B (`docs\v1.0.1\bench\6-cache-zlib.json`) muestra menos trabajo de disco o menos tirones |
| SUSPECT_DSTORAGE_ZLIB_CAP_MB | 8192 (salvo con `SUSPECT_DSTORAGE_STORE_ZLIB=0`) | Límite en MB de las entradas solo zlib del almacén, aparte de los GB de BCPack (`SUSPECT_DSTORAGE_CACHE_GB`): no les quita sitio. Cuentan también las entradas antiguas sustituidas, porque sus bytes siguen en el archivo. Al llegar deja de guardar entradas zlib (las BCPack siguen) y lo dice una vez (`plain zlib entries reached SUSPECT_DSTORAGE_ZLIB_CAP_MB`); no borra nada. La reserva de `SUSPECT_DSTORAGE_KEEP_FREE_GB` vale para las dos |
| SUSPECT_STAGING_IDLE_MS | 5000 | ms que se guarda una arena de subida sin usar antes de liberarla (`60000` evita re-crearlas en pausas y menus, a costa de algo de RAM) |
| SUSPECT_COMPARE_COALESCE | 1 | la comparacion de copias en memoria de tarjeta hace un solo dispatch por tramo de piezas seguidas de un buffer (antes uno por rango declarado; 4096 rangos = 1 dispatch); `0` = como antes |
| SUSPECT_PREPARE_WARMUP | 1 | solo PREPARE: al final crea una vez desde su blob cada pipeline de la lista (los que PREPARE solo compiló o salto por tener blob), para que la primera partida tras PREPARE vaya como la segunda; `0` lo salta (PREPARE más corto) |
| SUSPECT_PREPARE_MODE | sin valor | solo PREPARE: sin valor prueba en la tarjeta los shaders que ninguna preparación anterior probó con este driver (los apunta en `tried-shaders.bin`, junto a la caché); `full` los prueba todos otra vez; `balanced` y `fast` prueban menos o ninguno |
| SUSPECT_PREPARE_TRUST | 0 | solo PREPARE: `1` da por probados todos los shaders de esta preparación y los apunta; para un PC que una versión anterior, sin ese registro, ya preparó entero con este mismo driver |

## Sincronización de los hilos del juego (v1.0.1, de LARP More Better v0.7.0)

Cerrojos, esperas y despertares de los hilos del propio juego, como los cambió LMB v0.7.0 (créditos en `NOTICE.md`).
Solo de ejecución: no entran en la identidad de la caché, no cambian ningún pipeline ni ninguna traducción. Cada uno con
su interruptor; encendidos solo los que LMB lleva encendidos. Sin medir aquí: ninguna ganancia está comprobada en este
motor (`TEST_RESULTS.md`). Cada 5 s, si algo se contó, el log dice `title sync per 5 s: ...` con lo contado.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_LOCK_SHARD | on | Un cerrojo por bloque global de descriptores (62 en la build del juego) en vez de uno para todos, como LMB (`LARP_LOCK_SHARD`, encendido allí). Dos hilos siguen sin reescribir a la vez la tabla del mismo bloque; las de dos bloques distintos se reescriben a la vez. Con más de 64 bloques vuelve a uno solo. Con las listas diferidas (`SUSPECT_DEFER_LISTS`, que LMB no tiene) dos reescrituras retienen a la vez las tablas de sus bloques: combinación nueva, sin probar en el juego. `0` = un cerrojo para todos, como en 1.0.0. Log: `global tables: a lock per block` y, cada 5 s, `tables locked= waited= wait_us=` |
| SUSPECT_TTAS_SPINFIX | on | Tres puntos de sincronización muy usados del juego reescritos como en LMB (`LARP_TTAS_SPINFIX`, encendido allí): su cerrojo (`sysCriticalSectionToken::Lock`) mira antes de intentar tomarlo, espera de 1 a 4 `pause` entre miradas y gira como mucho `SUSPECT_TTAS_SPIN_CAP` veces antes de la espera del propio juego; la cola de trabajos hace `pause` al reintentar; el reparto de memoria por fotograma deja la división (alineación con máscaras y constantes) y, si no cabe o la alineación es rara, usa el del juego. Mismo cerrojo, misma cola, mismo estado de memoria que el juego. Se coloca la última, antes de arrancar el juego. Sin medir aquí. `0` = las del juego, como en 1.0.0. Log: `title spin fixes: placed` y, cada 5 s, `lock contended= spins= slow_waits= | queue pop retries= | frame heap retries= fallbacks=` |
| SUSPECT_TTAS_SPIN_CAP | 1024 (512 en Intel de 12.ª generación o híbridos) | Con `SUSPECT_TTAS_SPINFIX`: cuántas vueltas como mucho da el cerrojo del juego antes de su espera (nunca más que las del propio cerrojo). De 0 a 16384; otro valor = el de por defecto. En Intel de 12.ª generación en adelante `pause` dura el doble, por eso la mitad, como LMB |
| SUSPECT_JOB_FUTEX | on | Los hilos de trabajos del juego (SysDependency) dejan de dormir en un evento del juego sin límite: al quedarse sin trabajo giran un poco mirando su palabra de "despierto" y luego duermen en un evento propio o en esa palabra (`WaitOnAddress`) como mucho 50 ms seguidos; el aviso del juego marca la palabra y despierta a ese hilo. Como LMB (`LARP_JOB_FUTEX`, encendido allí). No cambia prioridades. Con él, `SUSPECT_WAIT_SPIN_US` ya no actúa en estas esperas. `0` = los eventos del juego, como en 1.0.0. Log: `SysDependency waits: placed` y, cada 5 s, `job wakes= woken= events= scans= extra= | workers spin_hits= parks= timeouts= linked_hits=` |
| SUSPECT_SYSDEP_EXACT_WAKE | on | Con `SUSPECT_JOB_FUTEX`: el aviso despierta solo los hilos que faltan (los pedidos menos los ya despiertos), tras una barrera completa, como LMB. Con más de 64 hilos en el grupo, o `0`, recorre todos como el juego |
| SUSPECT_SYSDEP_LINKED_RECHECK | on | Con `SUSPECT_JOB_FUTEX`: antes de dormir, un hilo cuyo grupo está enlazado a otro mira si allí hay un trabajo publicado y, si lo hay, se queda despierto, como LMB. `0` = no mira |
| SUSPECT_PHASE_AWARE_SPIN | on | Con `SUSPECT_JOB_FUTEX`: el giro antes de dormir es de 128 vueltas en la mitad de actualización y ninguna en la de render, como LMB. Necesita saber cuándo el hilo de render está en sus fases (`frame_run_render_phases`): hasta que ese aviso esté conectado (falta una llamada en `subrender.rs`), el giro es el del juego, 16, y este interruptor no cambia nada. `0` = siempre 16 |
| SUSPECT_SYSDEP_RENDER_PARK | 0 | `1` / `on`: sin `SUSPECT_PHASE_AWARE_SPIN`, ningún giro mientras el render está en sus fases (necesita el mismo aviso). Apagado, como en LMB |
| SUSPECT_SYSDEP_QUEUE_WAKE | 0 | `1` = si el aviso ya está cubierto pero hay trabajo publicado en la cola principal, despierta un hilo más; `cap2` = hasta dos; `exact` = tantos como trabajos publicados. Apagado, como en LMB. Log: `extra=` en la línea de 5 s |
| SUSPECT_SYSDEP_WAIT_MODE | event | Con `SUSPECT_JOB_FUTEX`: `event` = cada hilo duerme en un evento propio (solo en la build conocida y con `SUSPECT_SYSDEP_LINKED_RECHECK`); `address` (o `0`, `futex`, `default`) = duerme en su palabra con `WaitOnAddress`. Como LMB |

## Tarjetas NVIDIA: memoria y estabilidad (apagado por defecto)

Solo de ejecución: no entran en la identidad de la cache. Ninguno baja la calidad de imagen. Compilan y pasan sus pruebas
unitarias; su efecto en el juego esta por medir (`TEST_RESULTS.md`).

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_NV_ALIAS_SHARE_BY_NEED | 0 | `1` = las copias del alias pool comparten memoria también en una NVIDIA discreta de 10 a 16 GB (en Windows nativo, sin `SUSPECT_ALIAS_SHARE`) cuando, con memoria propia cada una, ocuparían más de un cuarto del presupuesto (a 4K nativo, hasta la mitad en 12 GB). Se decide una vez por colocación. Solo menos VRAM; no cambia la imagen |
| SUSPECT_NV_HOLD_FREED_VIEWS | 0 | `1` = un slot de vista que el título libera conserva su descriptor del host hasta que el pool lo recupera, para que las listas en vuelo que aun lo lean no encuentren un descriptor anulado antes de tiempo. Estabilidad (device removed por lecturas de un descriptor nulo) |
| SUSPECT_NV_DLSSG_RELEASE_WHEN_OFF | 0 | `1` = al apagar la generación de fotogramas DLSS, sus recursos se liberan si el presupuesto de la tarjeta es menor de 10 GiB (tarjetas de 8 GB). Por defecto se conservan siempre (volver a encender no da tirón). Cuesta un tirón al volver a activarla; devuelve su VRAM mientras está apagada |
| SUSPECT_NV_RESIDENCY_PRIORITY | 0 | `1` = los render targets, la profundidad y las texturas que escriben shaders reciben mayor prioridad de residencia que las texturas en streaming, para que bajo presión de VRAM el sistema mueva primero las de streaming a la RAM. Solo cambia el orden en que el sistema cede memoria |
| SUSPECT_NV_PRELOAD_L3 | 0 | SOLO por entorno (placement::start corre antes de cargar settings.ini y ningún SUSPECT_NV_* se lee del fichero de ajustes). `1` = en el calentamiento de arranque, las compilaciones de pipelines usan un procesador por núcleo físico, primero los del L3 mayor, en CPU con dos L3 de distinto tamaño (X3D de dos chiplets); cada compilación devuelve la máscara al acabar. No hace nada en otras CPU, ni con Wine, ni con máscara o CPU sets del proceso reducidos |
| SUSPECT_NV_WINDOW_WAIT | 0 | `1` = una barrera después del cómputo que decide qué ventanas iluminadas lejanas se ven, para que lo que escribe esté terminado antes de leerse (PR 72 de VIctory Bogdy, de mynzjerko; allí, parpadeo de ventanas de noche en AMD). Sin medir en NVIDIA |

## Reflex 2 Frame Warp (apagado por defecto)

Necesita `nvngx_latewarp.dll` de NVIDIA en `dlss\` o `streamline\`; no se incluye. Se enciende en F10 (`frame_warp`).
Sin probar en el juego (`TEST_RESULTS.md`).

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_FRAME_WARP_WITH_FG | (sin poner) | con DLSS Frame Generation solo actúa si el driver ya tenía el ajuste del heap de shaders al arrancar; `1` = actúa siempre, `0` = nunca |
| SUSPECT_FRAME_WARP_FG_FIELD | 1 | `0` = no le da a DLSS Frame Generation el campo de distorsión |
| SUSPECT_FRAME_WARP_MAX_DEG | 1.9 | grados que puede girar un fotograma (0.5-15) |
| SUSPECT_FRAME_WARP_EDGE_PAD | 96 | píxeles de borde reflejado por lado (0-256, en múltiplos de 8); `0` lo quita |
| SUSPECT_FRAME_WARP_INPUT_DELAY_MS | 0 | ms que se resta a la entrada del ratón (0-50) |
| SUSPECT_FRAME_WARP_ORBIT | 0 | parte (0-1) del giro de la cámara alrededor del personaje que se predice |
| SUSPECT_FRAME_WARP_PITCH | 0 | parte (0-1) del giro vertical del stick que se predice |
| SUSPECT_FRAME_WARP_TRACE | 0 | `1` = traza de cada fotograma en el log |

## Diagnostico de CPU (solo para medir)

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_PROFILE | 0 (apagado, coste cero) | `1` = perfilador de muestreo: cada ~1 ms un hilo propio (prioridad alta, duerme casi siempre) para los hilos más ocupados del proceso y el hilo principal del título unas decenas de microsegundos (`SuspendThread`/`GetThreadContext`/`ResumeThread`), mira donde están (módulo, función, si esperan en una llamada al sistema y desde que código) y cada 30 s escribe en el log un bloque `profile:` (reparto por clase de hilo y módulo, top 25 de sitios, top esperas con sus llamadores, hilos más ocupados) y al final el total; todo el recuento va a `<log>.profile.tsv` (o `%TEMP%\bogdy-profile-<pid>.tsv` sin `SUSPECT_LOG_FILE`). Solo en tiempo de ejecución (no entra en la identidad del manifest). Sin ETW, sin admin. Lee los resultados con `scripts\PROFILE_REPORT.ps1` (nombres de función Rust con el PDB que `scripts\build-engine.ps1` deja como `victory-suspect.pdb`; el código del título, sin símbolos, por páginas de 4 KiB). |
| SUSPECT_SYNC_LOG | off | 1 = el registro escribe cada línea en el momento (depuración); por defecto un hilo aparte escribe por lotes, como VODKA 0.7.6 |
| SUSPECT_DEFER_CLOSE | on | 0/false/off/no = el hilo de trabajo cierra cada lista del juego en el momento; por defecto el cierre va tras la última orden del juego, como VODKA 0.7.6 |
| SUSPECT_AUDIO_CORES | fast | Dónde van los hilos de audio: `fast` sigue a los hilos del fotograma; `primary` evita los hermanos SMT solo para el audio; `all` deja libres los hilos de audio de la capa, como VODKA 0.7.6 |
| SUSPECT_AUDIO_MMCSS | off | 1 = los hilos de APU, DSP y los críticos del juego entran en MMCSS (tiempo real); por defecto no, como VODKA 0.7.6 |
| SUSPECT_HDR_PAPER_WHITE | ajuste (150) | Brillo del HUD y de los menús en HDR, en nits (80 a 500); manda sobre la fila «HDR HUD brightness» de F10; no cambia la caché |
| SUSPECT_HDR_MAX_NITS | pantalla | Brillo máximo de la pantalla en HDR, en nits (200 a 10000); sin definir, el que informa Windows; no cambia la caché |
| SUSPECT_HDR_REFRESH | on | 0/off/false/no = sin el refresco HDR de un fotograma al arrancar, como VODKA 0.7.6 |
| SUSPECT_SDL | on | 0/off/false/no = mandos por XInput sin cargar SDL3.dll, como VODKA 0.7.7 |
| SUSPECT_DSP_SIMD | auto | Audio: AVX2+FMA si la CPU lo tiene; `0` = ruta escalar, como VODKA 0.7.7 |
| SUSPECT_SECONDARY_MIP_BIAS | on | Suma el sesgo de mip secundario del juego al muestreador (como antes); `0`/off lo quita para comparar, como VODKA 0.7.7 |
| SUSPECT_COPY_SLAB_REUSE | on | Reutiliza huecos de los slabs de copia; `0`/off lo apaga, como VODKA 0.7.7 |
| SUSPECT_COPY_SLAB_BINS | off | 1 = slabs de copia separados por productor y tamaño, como VODKA 0.7.7 |
| SUSPECT_COPY_SLAB_BUDGET | off | 1 = el crecimiento de los slabs de copia se ata al presupuesto de la tarjeta, como VODKA 0.7.7 |
| SUSPECT_BUNDLE_RECORD_CACHE | on (off en diagnóstico) | Caché de la grabación de bundles, como VODKA 0.7.7 |
| SUSPECT_CBV_SCRATCH_REUSE | off | 1 = revalida el scratch de CBV diferidos entre épocas indirectas, como VODKA 0.7.7 |
| SUSPECT_AMD_FAST_FP | sin definir | Reservado: esta edición del traductor no lo lee; solo entra en la clave de la caché (cambia la caché), como VODKA 0.7.7 |
| SUSPECT_AMD_GLASS_PREPASS | auto | Solo AMD (en NVIDIA no hace nada): sin definir, el prepaso del cristal roto se compila en las RX 7000 y se omite en RX 6000, RX 9000 y tarjetas no reconocidas; `1` fuerza compilarlo, `0` fuerza omitirlo; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_ASYNC_CLOSE | off | 1 = el cierre de las listas de comandos lo hace un hilo aparte, como VODKA 0.7.7 |
| SUSPECT_ASYNC_PRELUDE_SPLIT | on | Con cómputo asíncrono, expone la valla de subida antes del trabajo del título solo mientras hay cómputo activo; `0`/off/false/no lo apaga, como VODKA 0.7.7 |
| SUSPECT_BIND_SPARE_TRIM | on | Suelta los sobrantes inactivos del pool de binds cuando la tarjeta pasa su objetivo de memoria; `0`/off/false/no lo apaga, como VODKA 0.7.7 |
| SUSPECT_BVH_FENCES | auto | Solo AMD (en NVIDIA no hace nada): sin definir, on en AMD; los atómicos del constructor de estructuras RT van tras una valla de memoria del dispositivo; `1`/`0` lo fuerzan; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_CARD_CLOCK | off | 1 = mide la ocupación de la tarjeta para la línea de FPS (se activa solo con el overlay visible o en la compilación de diagnóstico), como VODKA 0.7.7 |
| SUSPECT_CLASSIFIER_UINT | auto | Sin definir, on solo en AMD (en NVIDIA pierde sombras en mosaico en algunas tarjetas): los clasificadores usan R32_UINT para las banderas de mosaico; `1`/on/true o `0`/off/false lo fuerzan; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_COALESCE_MIXED_BARRIERS | on | Junta también barreras globales y de textura compatibles de una lista; `0`/off lo apaga, como VODKA 0.7.7 |
| SUSPECT_COPY_ADMIT_RESERVE_MB | auto | MiB de VRAM que se dejan libres al admitir copias colocadas en la tarjeta; sin definir, 512 (768 con escalador) y 0 si el presupuesto es holgado; `0` restaura el tope original, como VODKA 0.7.7 |
| SUSPECT_HEAP_FIRST_LANE | auto | Solo AMD (en NVIDIA no hace nada): sin definir, on en AMD; el índice de descriptor uniforme no constante de un shader de píxeles se lee de la primera lane antes del clamp; `1`/`0` lo fuerzan; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_IDLE_INDIRECT_CAP_MB | 32 (16 con presupuesto justo) | MiB de memoria indirecta que puede retener cada lista libre antes de soltarla, como VODKA 0.7.7 |
| SUSPECT_INSTANCE_LIST_GUARD | off | 1 = protege el crecimiento de la lista de instancias del título (gancho que reserva y omite el paso si no cabe), como VODKA 0.7.7 |
| SUSPECT_JOIN_EDGES | auto | Solo AMD (en NVIDIA y en Wine no hace nada): sin definir, on en AMD nativa; salta los bordes vacíos del grafo antes del estructurador; `1`/`0` lo fuerzan; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_KILLS_GO_ON | auto | Solo AMD (en NVIDIA no hace nada): `0`, `all`, `rdna-exclusions` o lista de hashes de shaders; en esta edición solo entra en la clave de la caché (cambia la caché), como VODKA 0.7.7 |
| SUSPECT_LOADED_DETILE | off | `inline` = las texturas cargadas se destilean en el momento en vez de en un trabajador, como VODKA 0.7.7 |
| SUSPECT_LOOP_EXIT | off | 1 = guardas de salida en el latch de los bucles contados al traducir; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_NR_DIRECT_LEGACY | off | 1 = no bloquea la ruta NR directa en tarjetas «Legacy» con MFG Unlocker residente y DLSS FG, como VODKA 0.7.7 |
| SUSPECT_PLAIN_INTS | auto | Solo AMD (en NVIDIA no hace nada): sin definir, on en AMD; bitfields, mad de 24 bits y productos altos como desplazamientos, máscaras y multiplicaciones de 64 bits; `1`/`0` lo fuerzan; en esta edición solo entra en la clave de la caché (cambia la caché), como VODKA 0.7.7 |
| SUSPECT_PROMOTED_CBV_SHIFT | off | 1/on/true/yes = desplazamiento de los CBV promovidos; en esta edición solo entra en la clave de la caché (cambia la caché), como VODKA 0.7.7 |
| SUSPECT_RT_COMPACT_MOST | 64 (256 si la tarjeta pasa su objetivo de VRAM) | Máximo de estructuras RT que se compactan por pasada, como VODKA 0.7.7 |
| SUSPECT_RT_COMPACT_PREBUILT | auto | Compacta las estructuras RT ya construidas; sin definir, on solo en NVIDIA nativa; `1`/`0` lo fuerzan, como VODKA 0.7.7 |
| SUSPECT_RT_SLAB_HEAPS | on | Los slabs de estructuras RT de 4 MiB van a heaps fijos propios; `0` = vuelven a los heaps generales de la tarjeta, como VODKA 0.7.7 |
| SUSPECT_UNCAPPED_VIEWS | off | Solo AMD nativa (en NVIDIA nativa ya se sondea siempre): 1 = sondea un heap de descriptores grande, sin el tope portable; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_UNIFORM_FIRST_LANE | off | 1 = lectura de la primera lane cuando todas las lanes de la ola de consola valen lo mismo, para que el compilador lo vea; cambia la caché, como VODKA 0.7.7 |
| SUSPECT_TRANSITION_RUNS | on | Junta las transiciones de textura adyacentes en una sola barrera; `0`/off lo apaga, como VODKA 0.7.2 |
| SUSPECT_COALESCE_LIST_BARRIERS | on | Junta las barreras compatibles de una misma lista; `0`/off lo apaga, como VODKA 0.7.2 |
| SUSPECT_TWIN_VERSIONING | on | Seguimiento de hasta 8 pares profundidad/copia sincronizados, para no repetir copias de profundidad en 4K; `0`/off/false lo apaga; cambia la caché, como VODKA 0.7.2 |
| SUSPECT_PROFILE_US | 1000 | microsegundos entre muestras (200-20000) |
| SUSPECT_PROFILE_THREADS | 8 | cuántos de los hilos más ocupados se muestrean en cada pasada (1-32); el hilo principal del título siempre |
| SUSPECT_ZEROED_HEAPS | 0 | `1` = los buffers de 64-512 KiB que empiezan a cero van a heaps GPU_UPLOAD (ReBAR) en vez de recursos committed |
| SUSPECT_HEAP_SPARE_SECS | 0 | segundos que un heap de buffers de la capa puede estar vacío antes de soltarse; `0` lo conserva |
| SUSPECT_RESIDENCY_PRIORITY | 0 | `1` = prioridad de residencia alta a texturas, heap alimentado, tablas y generación de fotogramas |
| SUSPECT_ZERO_RETRY | 0 | `1` = los buffers de ceros que no se pudieron crear bajo presión de VRAM se reintentan después |

## Pipelines e hilos (pruebas A/B, todo apagado por defecto)

Son rendimiento sin medir: ninguno cambia lo que hace el juego salvo que se pida con `1` (`0` o sin definir = como antes).
Ninguno entra en la identidad de la cache (están en `RUNTIME_ONLY`): los pipelines ya preparados siguen valiendo.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_PIPELINE_FAMILY | 0 | `1` = cuando un dibujo pide por primera vez un pipeline que no está hecho, se piden también (en segundo plano, a los hilos que atienden lo pedido) los demás pipelines que comparten su vertex o mesh shader, hasta 64 por shader; los hechos se quedan hechos. Evita que un sitio nuevo haga esos pipelines uno tras otro en el hilo del juego con el fotograma parado. Riesgo: algo más de memoria del driver y de CPU al entrar en una zona nueva. |
| SUSPECT_KEEP_COMPUTE | 0 | `1` (o `dispatched`) = los pipelines compute que ningún dispatch de arranques anteriores pidió (lista `dispatched-pipelines.txt`, que el motor solo escribe si `SUSPECT_KEEP_COMPUTE` o `SUSPECT_PIPELINE_HOLD=drawn` están puestos; el primer arranque con el interruptor mantiene todos y deja la lista para el siguiente) se sueltan después de hacerse y devuelven la memoria del driver; se rehacen desde su blob cuando un dispatch los pide, con el dispatch esperando. Sin lista (primer arranque) se mantienen todos. Riesgo: un tirón puntual (hasta unos segundos) la primera vez que se usa uno soltado; además, al rehacerse un pipeline la espera del dispatch está acotada por el presupuesto del fotograma y, si no llega, ese dispatch se omite ese fotograma (posible parpadeo o efecto que falta un instante). NO se recomienda a jugadores: es una prueba para quien mide. `all` o `0` = como antes. |
| SUSPECT_PIPELINE_HOLD | all | `drawn` = el juego solo espera en el menú a los pipelines dibujados en arranques anteriores (`drawn-pipelines.txt`, con al menos 200 entradas; si no, espera a todos como siempre); el resto se hace cuando un dibujo lo pide, desde su blob (mismo modo que `SUSPECT_LAZY_PIPELINES`). Primer arranque con cache más corto; riesgo: más pipelines hechos en el hilo del juego durante la partida (combínalo con `SUSPECT_PIPELINE_FAMILY=1`). |
| SUSPECT_THREAD_CAP | 0 | `1` = los pools que el motor dimensiona solo (DirectStorage, workers de pipelines, traductores de listas, hilos de grabación subrender) se limitan a los núcleos físicos (mínimo 2); un número de 2 a 64 los limita a ese número. Un pool con su propia variable (`SUSPECT_DSTORAGE_WORKERS`, `SUSPECT_PIPELINE_WORKERS`, `SUSPECT_THIN_THREADS`, `SUSPECT_SUBRENDER_WORKERS`) conserva lo pedido. Hipótesis de tirones por sobresuscripción de hilos: sin medir. Con o sin él, el log dice al arrancar cuántos hilos tiene cada pool (`threads: a pool of the engine started`) y el total. |

## VIctory Suspect: rendimiento en NVIDIA (todo lo experimental apagado por defecto)

Cada interruptor es independiente, no cambia la imagen. Ninguno tiene todavía una
medida propia: ver `TEST_RESULTS.md`. Salvo `SUSPECT_PROMOTE_*`, son solo de
ejecución (no entran en la identidad de la cache: los pipelines preparados siguen valiendo).

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_FRAME_TIMES | sin definir (apagado) | ruta absoluta de un fichero: cada tiempo entre presents (microsegundos, uno por línea), escrito cada 5 s; la primera línea es `# settings` con los `SUSPECT_*`/`VICTORY_*` de la partida (sin rutas) y cada bloque empieza por `# <segundos> startup=<0/1> made_in_play=<pipelines> unix_ms=<hora>`. Para percentiles y lows |
| SUSPECT_VRAM_ZONES | off | `standard` / `early` / `late` (o cuatro números: 75,85,90,95) = la memoria sobrante se devuelve por pasos según el uso del presupuesto de Windows, sin tocar lo que se ve; fila F10 "Gestión de VRAM por zonas". Desde la zona de reciclaje la memoria sin uso vuelve a los 0,5 s en vez de 2 s |
| SUSPECT_TEXTURE_THINNING | on | `off` = el motor no pide texturas lejanas más pequeñas cuando falta memoria (más riesgo de tirones o cierre); fila F10 "Reducción automática de texturas" |
| SUSPECT_VSYNC_HOLD | 0 | `1` = con VSync y un límite que divide la frecuencia de la pantalla (30 en 60 Hz, 60 en 120 Hz) cada fotograma se mantiene 2, 3 o 4 refrescos exactos. No actúa con un generador, Frame Warp o sin VSync. Puede sumar hasta un refresco de latencia. Log: `presents: each frame held` |
| SUSPECT_HEAP_KIND_LOCKS | on | un bloqueo por cada tipo de montón de memoria (subidas, tarjeta, lectura) en lugar de uno común, como VODKA desde v0.7.4; `0` = uno común, como en 1.0.0. Log: `levers from the relatives` |
| SUSPECT_STREAMLINE_LAZY | on | Streamline (el que hace DLSS Frame Generation) solo se carga si la generación de fotogramas está encendida al arrancar, como LMB v0.7.0; con ella apagada, Reflex es el del driver y la presentación la del sistema, y encenderla con DLSS en F10 se aplica al reiniciar (lo dice la fila). Con FSR elegido y disponible se enciende al momento, como antes. `0` = se carga siempre, como en 1.0.0. Log: `Streamline: not loaded, frame generation is off at this start` |
| SUSPECT_DRIVER_CACHE_WARM | 0 | `1` = mientras se carga el juego y antes de crear el dispositivo, un hilo de prioridad de fondo lee (solo lectura: nunca escribe, recorta ni borra nada del driver) los ficheros de la cache de shaders de NVIDIA que el driver usó en partidas anteriores, para que sus páginas estén ya en la cache de archivos de Windows cuando el driver los use (idea de VODKA v0.7.6, que en cambio compila un pipeline nuevo en cada arranque). La primera partida con `1` solo apunta los ficheros (`driver-cache-files.txt` junto a los pipelines; necesita `SUSPECT_DRIVER_CACHE_TRIM`, encendido por defecto); la siguiente los lee. Se para al crear el dispositivo y lee como mucho una cuarta parte de la memoria libre. Sin medir. Log: `driver shader cache: its files read ahead` |
| SUSPECT_ROOT_ORDER | on | las firmas raíz (root signatures) de los pipelines del juego se crean en el mismo orden en cada partida: la lista se guarda en `root-signatures.bin` junto a los pipelines y, antes del primer pipeline, se crean las de partidas anteriores en ese orden; las nuevas se añaden al final. Según LMB (v0.6.2 en adelante, siempre activo allí), la cache de shaders del driver de NVIDIA guarda cada pipeline según las firmas raíz vivas y su orden, que en 1.0.0 cambiaba de una partida a otra. No cambia ningún pipeline ni ninguna traducción. Sin medir aquí. `0` = como en 1.0.0. Log: `host root signatures: those of earlier runs made again` |
| SUSPECT_PHASES_LONG_FIRST | sin poner = según la tarjeta (encendido hasta 17 000 MB de memoria propia) | los hilos de grabación empiezan antes las fases de render largas: justo antes de que un hilo tome la tarea más antigua de la cola del juego, pasa delante la fase más larga que ya puede empezar (no espera a nada), de 3 ms o más y más larga que la más antigua en más de un octavo. La duración de cada fase es una media de los últimos fotogramas (un octavo de cada tiempo nuevo), por fase y función. Como mucho 4 van por delante a la vez (`2`-`6` = ese número) y dos hilos toman siempre la más antigua; nunca pasa del final de su lote, ni 60 puestos, ni con pocas páginas de memoria temporal del juego libres, ni una fase que alguna vez construyó estructuras de trazado de rayos delante de otra anterior que también lo hizo; ante cualquier duda (una entrada que no es una tarea, números que no suben, una fase sin medir) se queda el orden del juego. El juego sigue enviando las listas a la tarjeta en su propio orden, y el paso de los buffers del heap de vistas se repite en una lista que se envía antes que la que lo hizo. No cambia la prioridad ni los núcleos de ningún hilo. Sin poner: encendido en tarjetas de hasta 17 000 MB (16 GB) en cuanto se conoce la tarjeta, apagado por encima (según Mandy, de quien viene: +4 a +9 % en una RTX 4060, una 4070 Laptop y una 5070 Ti donde la grabación limita, y fotogramas menos regulares en una RTX 5090 a 4K; medidas suyas, no nuestras). `1` = encendido, `0` = el orden del juego, como en 1.0.0. Necesita 6 o más hilos de grabación (`SUSPECT_SUBRENDER_WORKERS`) y la build 1.0.2.1. Con cualquier valor, cada 10 s el log da `render phases, per frame`: el tiempo del hilo de render en `frame_run_render_phases`, cuánto de él pasa hasta que se graba la última tarea, cuánto acaba el último hilo de grabación después del penúltimo, el tiempo grabado en total y las 5 fases más caras, para comparar `0` y `1`. Sin medir aquí. Log de arranque: `long phases first:` |
| SUSPECT_SMART_SPLIT | 0 | `1` = once programas de cómputo del juego pueden pedir más grupos en una dimensión de los que D3D12 ejecuta (65 535), y sus dispatches indirectos van siempre en cuatro partes, detrás de un paso nuestro que recorta el registro y de una espera. Con `1`, los nueve cuyos grupos dependen del tamaño de la imagen van en tantas partes como puede llenar la imagen más grande vista en la partida (por eje, la mayor entre la imagen de escena presentada y los tamaños de salida y de render que el juego pide a su escalador al rehacer sus objetivos, antes de grabar un fotograma de ese tamaño; hasta la primera presentación, cuatro); donde basta una, el registro se ejecuta tal como lo hizo el juego, sin paso ni espera: a 1920x1080 los nueve, a 2560x1440 siete (los dos del final gather en dos partes). Los dos que dependen de lo que se ve siguen en cuatro. El shader del recorte no cambia: los pipelines preparados siguen valiendo. Riesgo: con una sola parte el registro va sin nuestro recorte; si el juego llegara a renderizar por encima de todos esos tamaños sin pasar antes por su reinicio de tamaños, un registro podría pedir más grupos de los que caben. Sin medir aquí. De Mandy 1ea657128 (allí encendido por defecto desde v2.1.0), que lo tomó de LARP More Better (`LARP_SMART_SPLIT`). Log: cada 10 s, si hubo alguno, `indirect dispatches that can pass 65,535 groups` (cuántos fueron enteros y cuántos en partes) |
| SUSPECT_SEND_AS_PREPARED_THREADS | 16 | hasta cuántos hilos lógicos un envío del juego necesita peso 512 (y no 256) para partirse en grupos, como VODKA desde v0.7.4; `12` = como en 1.0.0. En un procesador de 12 hilos no cambia nada |
| SUSPECT_SEND_AS_PREPARED_MAX_INFLIGHT | 2 | con tantas señales de la cola o más sin alcanzar por la tarjeta, un envío va entero en vez de en grupos (la tarjeta ya tiene trabajo; cada grupo es un envío más), como VODKA v0.7.7; `0` = parte siempre, como en 1.0.0. Log: `busy_calls=` en la línea de `send as prepared` |
| SUSPECT_STAGED_MEMO | on | cada estado de dibujo guarda en una pequeña tabla propia (512 entradas, 8 KiB) la ranura preparada (staged) que ya encontró para cada descriptor del juego, y la vuelve a usar en la misma lista sin leer la tabla compartida; sigue preguntando cada vez si la vista está lista. Se vacía al cambiar de lista, de heap o cuando una ranura pudo moverse. Como VODKA v0.7.7 (907360f). `0` = se lee siempre la tabla compartida, como en 1.0.0. Log: `draw caches a frame: staged slot memo` |
| SUSPECT_TABLE_RAW_CACHE | on | cada lista guarda la vista `raw` que crea para unas constantes que están en un búfer (mismo heap, búfer, desplazamiento y tamaño) y la vuelve a usar en vez de crear otra vista y gastar otra ranura en cada tabla; los bytes se siguen pidiendo cada vez. Se vacía al acabar la lista o al cambiar sus refrescos, su época indirecta o las copias del host. Como VODKA v0.7.7 (907360f). `0` = una vista nueva en cada entrada, como en 1.0.0. Log: `raw views of constants` en la línea `draw caches a frame` |
| SUSPECT_ENTRY_BUSY_DIRECT | on | cuando otro hilo está creando la vista preparada (staged) de una entrada, el hilo que graba la lista prueba el bloqueo unas 96 veces (cediendo el turno a mitad) y, si la vista sigue sin publicarse, crea la suya en una ranura propia de la lista en vez de esperar; usa la publicada si aparece mientras tanto. Como VODKA v0.7.7 (976bcc1). `0` = se espera al bloqueo, como en 1.0.0. Log: `view entries ... made directly` en la línea `cpu frame work` |
| SUSPECT_TARGET_EPOCH_FILTER | on | la caché de vistas de render target y de profundidad de cada hilo solo se vacía cuando se retira un recurso que puede ser uno de esos destinos (o una textura del host, o al cambiar el tamaño de la ventana), no con cada búfer o vista que se retira. Como VODKA v0.7.4 (24c529a). `0` = se vacía con cada retirada, como en 1.0.0 |
| SUSPECT_HEAP_PASS_DEFER_WAIT | on | el repaso de las vistas de búfer del heap (una vez por fotograma) ya no para a los demás hilos que graban listas: si otro hilo lo está haciendo, la lista sigue grabando y solo espera a que termine justo antes de cerrarse o cortarse (o lo hace ella misma si quedó a medias). Como VODKA v0.7.7 (976bcc1). `0` = se espera en el dibujo, como en 1.0.0. Log: `heap pass ... waits (N owed to the close)` en la línea `cpu frame work` |
| SUSPECT_THIN_SKIP_EMPTY | on | con las listas apuntadas (`SUSPECT_DEFER_LISTS`), una lista que al cerrarse solo tiene estado para sus propias llamadas (viewports, scissors, factor de mezcla, heaps, constantes, búferes de índices y vértices, vistas raíz) y que no entregó nada antes (ni un trozo lleno ni una llamada de fuera, como un escalador o una estructura de trazado de rayos) no toma una lista nuestra, no se traduce y el envío la deja fuera. Una barrera, un dibujo, una copia, una consulta, una escritura o espera de memoria, un pipeline, una tabla o unos destinos la hacen lista normal; con las zonas de la tarjeta (`SUSPECT_CARD_TIMES`) o Tracy también. Las entradas de generación de fotogramas de una grabación abandonada se sueltan al soltar su lista nuestra. Como VODKA v0.7.7 (b96831a). `0` = cada lista toma una lista nuestra y se envía, como en 1.0.0. Log: `empty deferred lists skipped` en la línea `cpu frame work more` |
| SUSPECT_TRANSIENT_TABLE_CACHE | on | cada estado de dibujo guarda hasta 64 listas de tablas de descriptores transitorias (32 grupos de 2, de hasta 32 entradas y 256 ranuras) hechas en esta parte de la lista, y cuando el juego vuelve a llenar una tabla con los mismos descriptores usa la lista ya hecha en vez de construirla otra vez. Solo guarda listas cuyas entradas son ranuras preparadas (staged) que la lista ya nombró, o bytes y constantes que la tarjeta lee en su sitio; la preparación pendiente se vuelve a mirar en cada uso. Se vacía al cambiar de parte, de lista, de heap, cuando una ranura pudo moverse, cambió una copia o se hizo una vista, al acabar la lista y si se devuelven ranuras. Las lecturas de descriptores de cada tabla se hacen por lotes de 32 con una sola barrera. Como VODKA v0.7.7 (ae5890b, lecturas por lotes de 8a34cee). `0` = cada llenado construye su lista, como en 1.0.0 (las lecturas por lotes siguen). `probe` = solo cuenta (en una compilación diagnostics siempre es así). Log: `transient table lists found again` en la línea `cpu frame work more` |
| SUSPECT_HELD_DEDUP | on | cada estado de dibujo recuerda los 4 últimos recursos que guardó para las vistas hechas en ranuras propias de la lista (una textura neutra de reserva, un búfer visto otra vez); si el recurso de una vista nueva es uno de ellos no lo guarda otra vez, porque la lista ya lo tiene hasta que acaba. Se olvidan al acabar la lista, al vaciarla y al devolver ranuras de un fallo. Como `HeldRawBufs` de VODKA v0.7.7 (5ebf5bc). `0` = cada vista guarda su recurso, como en 1.0.0. Log: `held resources spared` en la línea `cpu frame work more` |
| SUSPECT_QUERY_CHUNK_POOL | on | los trozos de consultas de oclusión (un heap de consultas y su búfer de lectura) vuelven a una reserva común al reiniciarse la lista, hasta 32, y la lista siguiente que necesite uno lo toma de ahí en vez de crearlo en mitad de un fotograma; antes de que empiece el juego se crean 8. Como VODKA v0.7.7 (3f1f5ef). `0` = cada lista guarda los suyos para siempre, como en 1.0.0. Log: `perf: occlusion query chunks shared by the lists through a pool` |
| SUSPECT_DETILE_PREWARM | on | antes de que empiece el juego se compila el paso de destileado en la tarjeta (`SUSPECT_GPU_DETILE`) y se crea una zona de trabajo, que queda libre para las primeras mips, así no se hacen en mitad de un fotograma. Nada si la memoria de la tarjeta va por encima de su presupuesto. Como VODKA v0.7.7 (3f1f5ef). `0` = se hacen con la primera mip, como en 1.0.0. Log: `perf: detile pass and scratch made before the title starts` |
| SUSPECT_SENDPREP_LEAN | on | con el envío por grupos preparados (`SUSPECT_SEND_AS_PREPARED`), cada grupo enviado ya no se vuelve a comprobar contra los grupos siguientes en las compilaciones normales (los cortes ya se comprueban al planear); solo en una compilación diagnostics. El planificador también reutiliza su memoria de llamada en llamada (eso siempre). Como VODKA v0.7.7 (3f1f5ef). `0` = cada grupo enviado se comprueba otra vez, como en 1.0.0 (cuenta `sent_with_unsent_dependency`). Log: `perf: send as prepared: groups sent checked again only in diagnostics builds` |
| SUSPECT_SAFECOPY_BOUNDED | on | las lecturas en sitio de la memoria del juego (`safecopy`) copian con cargas y escrituras acotadas que nunca pasan del último byte, sin estado AVX por debajo de 64 bytes y sin `rep movs`; mismos bytes. Como VODKA v0.7.7 (8a34cee). `0` = las rutinas `rep movs` de 1.0.0. Log: `perf: reads in place by bounded loads and stores instead of rep movs` |
| SUSPECT_THIN_RETAIN_ONCE | on | una lista diferida retiene (AddRef) cada objeto COM que usa una sola vez por grabación, aunque lo vuelva a usar más tarde; antes solo se evitaba repetir el último. Se sueltan igual, al traducirse el CLOSE o al descartarse la grabación. Como VODKA v0.7.7 (2898e85). `0` = solo se evita repetir el último objeto, como en 1.0.0. Contador: `object pins spared` en `cpu frame work more a frame`. Log: `perf: objects a deferred list pins once each` |
| SUSPECT_RELAY_REMOVED_GUARD | on | si una fence lee `u64::MAX` (lo que contesta un dispositivo eliminado), el hilo que aterriza los envíos adelantados no aterriza nada y termina la partida con el informe de dispositivo eliminado (motivo, DRED si está activo), en vez de aterrizar listas que la tarjeta nunca ejecutó. Solo cambia algo cuando el dispositivo ya se ha perdido. Como VODKA v0.7.7 (d0ac26f). `0` = lo aterriza todo, como en 1.0.0. Log: `perf: the relay lands nothing on a removed device's fence values` |
| SUSPECT_HEAP_CHUNKS | on | las escrituras pequeñas del heap repartidas por hilos suben por envío en trozos de hasta 256 KiB: cada trozo se monta en memoria normal (cacheada) y se copia de una vez a la memoria de subida (write-combined), en vez de un corte de subida por bloque escrito byte a byte en ella; mismos bytes en la tarjeta. Como VODKA v0.7.7 (3f1f5ef). `0` = un corte por bloque escrito en sitio, como en 1.0.0. Log: `perf: sharded heap writes staged in 256 KiB chunks, one copy to upload memory each` |
| SUSPECT_CARD_TIMES | off | herramienta de medida, no de juego: con `1` las listas toman marcas de tiempo de la tarjeta en cada cambio de pipeline y el log da cada 5 s en qué se fue el tiempo de la tarjeta y las cuentas de tablas descritas por el título. Desde la v1.0.1 añade además la línea «binds a frame», con lo que tarda en el procesador preparar cada dibujo y despacho, sumado entre los hilos que graban: la parte de heaps, firma raíz y pipeline, la de las listas de las tablas y la del resto (vistas raíz, datos de usuario y memoria del título). Cuesta algo de tarjeta y de procesador, así que no sirve para comparar FPS; sí para ver dónde se va el tiempo de un dibujo. |
| SUSPECT_DLSS_KEEP_SR | auto | Super Resolution con Ray Reconstruction: sin definir = automático (se libera tras 3 s seguidos de RR en tarjetas con 10 GiB o menos de presupuesto, o con menos de 1 GiB libre; si hace falta de nuevo en menos de 15 s, se queda residente toda la sesión), como VODKA 0.7.6; 1/true/on/yes = siempre residente; 0/false/off/no = se libera en el primer éxito de RR |
| SUSPECT_NV_VRAM_GUARD | 0 | `1` = la guarda de VRAM en NVIDIA: el objetivo de memoria baja antes de pasar del presupuesto de Windows. `auto` = solo con menos de 10 GiB de presupuesto de Windows. Puede repetir cargas de texturas si el presupuesto es muy corto |
| SUSPECT_NV_FEED_QUEUES | 0 | `1` = la cola del heap alimentado por escritor se elige por su hilo, con menos bloqueo entre escritores |
| SUSPECT_NV_DSTORAGE_PRIORITY | sin definir | prioridad de los hilos que descomprimen (DirectStorage) en NVIDIA |
| SUSPECT_NV_DSTORAGE_YIELD_MS | sin definir | pausa de esos hilos entre trozos, en milisegundos |
| SUSPECT_NV_CORE_THREADS | sin definir | `main` = el hilo principal del juego en un núcleo propio; `busiest` = los hilos más ocupados |
| SUSPECT_NV_SKIP_EMPTY_DRAWS | 0 | `1` = los dibujos y dispatches vacios no se traducen |

## VIctory Suspect v1.0.1: tirones de streaming al conducir (VODKA 19c68e6)

Como VODKA v0.7.6 (19c68e6, #1896). Sin interruptor: los traductores de listas se dimensionan por los hilos del
juego (2 con 6 o menos, 3 con 8, la mitad hasta 8 por encima), las listas de copia y de cómputo se traducen antes
que las gráficas, un dibujo que espera una lista o un pipeline presta su prioridad al hilo que la hace, el hilo que
reescribe una tabla global sube a ABOVE_NORMAL mientras tiene los cerrojos, los hilos de ráfaga de DirectStorage
leen a NORMAL (no BELOW_NORMAL) y, con más de 16 hilos, los dos primeros a ABOVE_NORMAL para una lectura que espera
4 ms o con 8 en cola (sin `SUSPECT_NV_DSTORAGE_PRIORITY`), una lectura que Windows rechaza por falta de recursos suelta una vez la caché
descomprimida y se repite, y un presupuesto 0 de la tarjeta no cuenta como presión. Todo es solo de ejecución.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_THIN_STREAM_YIELD | off | `1` = con muchas lecturas de DirectStorage o destileados en cola, en procesadores de 12 hilos o menos (o de 6 núcleos o menos) los traductores de listas en segundo plano se limitan (la mitad, de 1 a 3), con presión crítica las listas se traducen en el hilo del juego, se limitan las subidas de prioridad, y el primer hilo de DirectStorage sube a ABOVE_NORMAL para una lectura que lleva 30 ms (10 ms si es de prioridad alta). Apagado por defecto como en VODKA bf7b00e: en su prueba (VIrage, 6C/12T y 8 GB) encendido retenía unos 400 MB más de VRAM y costaba un 3-4 % de FPS en ciudad; medidas suyas, no nuestras |
| SUSPECT_ALLOCATOR_RESETS | 600 con Wine, 0 en Windows | un asignador de listas se libera tras tantos reinicios, como mucho uno por fotograma, para que el driver devuelva los búferes de comandos que guarda; `0` = se guardan siempre. Log: `command allocators: each is released after` al arrancar si está activo, y `released for their age` en la línea de asignadores |
| SUSPECT_PIPELINE_HOLD_PRIORITY | sin definir (+1) | prioridad que toma el hilo que hace un pipeline mientras un dibujo lo espera: ABOVE_NORMAL; `normal` = NORMAL |
## VIctory Suspect v1.0.1: memoria de la tarjeta

Cada arreglo tiene su interruptor y es solo de ejecución (no prepara otra vez los pipelines). Al arrancar, el log dice
cuáles están activos (`card memory fixes`). Nada de esto está medido todavía.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_PRESSURE_FULL_POOL_CALM | on | con texturas lejanas reducidas, un fotograma con el pool de streaming del juego lleno (90 % o más) que no rechaza nada y la tarjeta bajo su objetivo cuenta como calma: tras la calma (450 fotogramas, más si rebota) las texturas lejanas recuperan detalle. Antes el pool lleno mantenía la reducción mientras siguiera lleno, y el juego lo mantiene lleno. Los rechazos y la tarjeta por encima del objetivo suben y mantienen el nivel como antes. `0` = como antes. Log: `full_pool_frames` en `card memory summary`. De LARP PR #6865 |
| SUSPECT_KEPT_MIPS_SCALED | on | el techo de las texturas mip guardadas (una caché en la tarjeta) crece con el objetivo de una tarjeta grande: de 512 MB a un décimo del objetivo, como mucho 2 GB. Solo con un objetivo de más de 12 GiB, 30 GiB de RAM instalada y en ese momento al menos 8 GiB libres y 512 MiB de margen de commit (se queda hasta bajar de 6 GiB o 256 MiB). Un PC de 16 GB o una tarjeta de 8 GB siguen con el techo de antes (128-512 MB). `SUSPECT_KEPT_MIPS_MB` gana; la expulsión por presupuesto y la guarda de VRAM siguen actuando antes. `0` = como antes. Log: `kept mip textures: ...` al entrar o salir y `kept_ceiling_mb` en `card memory summary`. De LARP eb32d257 |
| SUSPECT_TEX_RETRY | on | una textura que la tarjeta no pudo crear por falta de memoria (hoy se ve en negro, por ejemplo el cuerpo de un personaje, hasta que el juego la vuelve a colocar) se intenta otra vez: a los 10, 40 y 160 fotogramas, como mucho 3 veces, solo con la tarjeta bajo su presupuesto de Windows. Entre tanto se ve como antes (nula) y, al intentarlo, los huecos que quedaron nulos se rehacen. Un evento del juego en esa dirección o la liberación de su memoria cancela el intento. Como mucho 1024 direcciones esperando. `0` = como antes. Log: `texture events: host textures the card had no memory for ...` cada 5 s cuando hay algo. Idea de LARP More Better (`cardmem/commit.rs`, devolver memoria y reintentar), aquí con espera porque nuestra memoria se libera unos fotogramas después |

## VIctory Suspect v1.0.1: tarjetas de 8 GB (streaming y estabilidad)

Cada palanca tiene su interruptor y es solo de ejecución (no prepara otra vez los pipelines ni cambia ningún shader).
Al arrancar, el log dice sus valores (`8 GB levers: ...`) y, cada 900 fotogramas, junto a `card memory summary`,
la línea `8 GB check (...)` da lo que se compara entre una prueba con la palanca y otra sin ella:
`refused_budget_per_frame` y `refused_room_per_frame` (cargas que el pool del juego rechazó, por fotograma),
`mip_copies_per_frame`, `card_mb`/`budget_mb`/`target_mb`, `min_headroom_mb`, `pool_mb`/`pool_budget_mb`,
`category_target_mb`, `kept_ceiling_mb`, las comprobaciones del trazado de rayos (`rt_*`) y las lecturas del disco
a cada prioridad (`io_reads_low`, `io_reads_normal`). Nada de esto está medido todavía: todo salvo
`SUSPECT_RT_SANITIZE` está apagado hasta que una medida diga lo contrario.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_STREAM_BUDGET_FIFTHS | off | `1` = en una tarjeta de 7 a 8,5 GiB (RTX 3070, 4060 Ti 8 GB, 2080...), el objetivo de las categorías de streaming del juego pasa de dos quintos a tres quintos de la memoria que Windows da al proceso (o de la tarjeta, la menor): como mucho 4000 MB a 1920x1080 o menos, 160 bytes menos por cada píxel de salida por encima (unos 246 MB menos a 2560x1440, unos 950 MB a 3840x2160; una salida desconocida cuenta como 3840x2160), nunca más de dos tercios del presupuesto ni menos de los dos quintos de antes. Con 7400 MB de presupuesto a 1080p: 4000 MB en vez de 2960 MB, que pasa del pool propio del juego (3977 MB), así que a 1080p las categorías se quedan como las pide el juego, sin reducir (como en una tarjeta de 10 GiB o más; `category_target_mb` 0); a 2560x1440 unos 3750 MB y a 3840x2160 unos 3050 MB sí reducen, menos que antes. No sube el presupuesto total del pool (lo lleva el presupuesto elástico); solo deja más a las categorías para que la carretera rápida pida menos veces lo mismo, a cambio de más memoria de la tarjeta en uso. Sin efecto con un objetivo puesto a mano, sin presupuesto conocido, en otras tarjetas o en Wine. Log: `streamed memory: the category target for this card` y `category_target_mb`. De Mandy 00b273ef6 (`LEONIDA_STREAM_BUDGET_FIFTHS`) |
| SUSPECT_COMPACT_TIGHT | off | `1` = en una tarjeta de 10 GiB o menos, la compactación de texturas (mover texturas de montones medio vacíos para devolver memoria) busca montones medio vacíos desde el hilo de mantenimiento en cuanto el uso pasa del 72 % del presupuesto, en lugar de esperar al umbral normal (objetivo menos 256 MB; con `SUSPECT_COMPACT_TEXTURES` en `worker`, el defecto), y con la tarjeta por encima de su objetivo le basta con dos montones de espacio libre para compactar, como al reciclar. Un número de `50` a `90` = ese porcentaje (Tequila usó 65 antes de subir a 72). Más movimientos de copia a cambio de devolver antes la memoria. Log: `compact_tight_pct` al arrancar, `compaction_moved_total` en la línea de 8 GB. De Tequila a306054 y df6ba1f |
| SUSPECT_KEPT_MIPS_TIGHT | off | `1` = el techo de las texturas mip guardadas (la caché en la tarjeta) en una tarjeta de 10 GiB o menos es un cuarentaiochoavo del objetivo, entre 128 y 256 MB (unos 155 MB en una 3070 en vez de unos 310); en tarjetas mayores, al menos 512 MB. `SUSPECT_KEPT_MIPS_MB` gana; el nivel alto de `SUSPECT_KEPT_MIPS_SCALED` se respeta. Log: `kept_ceiling_mb`. De Tequila a306054 |
| SUSPECT_UPLOAD_SPARES_TWO | off | `1` = se guardan como mucho 2 montones de subida libres (memoria del sistema) en lugar de 8, y tras el recorte por inactividad 1 en lugar de 2: hasta unos 768 MB menos de RAM retenida, útil con 16 GB. Puede costar alguna creación de montón más en ráfagas de subida. De Tequila (límite de 2 de reserva) |
| SUSPECT_DSTORAGE_FEW_WORKERS | off | `1` = en una CPU sin E-cores apartados, 2 hilos principales de lectura hasta 16 hilos de CPU (antes 12) y 4 hasta 24; el resto como hilos de apoyo con poca prioridad que solo despiertan con cola larga (como mucho 2). Un 8 núcleos/16 hilos pasa de hasta 4 principales (16 GB de RAM) o 12 (32 GB) a 2 + 2 de apoyo: menos hilos compitiendo con el juego cuando el streaming está tranquilo, a riesgo de tardar más en una ráfaga. `SUSPECT_DSTORAGE_WORKERS` gana. Log: `few_workers` y `requested`/`burst` en `dstorage: decompression workers`. De Tequila 7adc418 |
| SUSPECT_DSTORAGE_IO_HINT | off | `1` = las lecturas del disco que no son mips ni de una cola High/Realtime van por un segundo juego de handles del archivo marcados con prioridad de E/S baja (`IoPriorityHintLow`); las mips y las colas urgentes siguen a prioridad normal, y un grupo de lecturas unidas que lleve una mip va entero a normal. El handle del juego no se toca y ninguna lectura hace una llamada de más. Nunca en Wine. Log: `io_hint` al arrancar, `io_reads_low`, `io_reads_normal` e `io_hints_refused_total` en la línea de 8 GB. De Tequila ae01ee1 (`LARP_DSTORAGE_LOW_IO_PRIO`), idea de larp-more-better |
| SUSPECT_RT_SANITIZE | on | un BLAS (geometría del trazado de rayos) hecho con posiciones comprobadas (las que el paso de posiciones pasa a NaN si son NaN, infinitas o de más de 1e10) nunca se actualiza en el sitio: se reconstruye entero, porque una actualización debe conservar qué triángulos están activos y un NaN nuevo lo cambia (comportamiento indefinido en D3D12, posibles cuelgues del driver). Si el hueco de scratch del BLAS es pequeño para la reconstrucción, usa el de su capa en lugar de saltarse el BLAS. Las comprobaciones de los pasos de GPU (índices, bloques y posiciones) ya estaban siempre activas y no dependen de esto. Encendido por defecto porque es un arreglo de un comportamiento indefinido, solo en el host, sin tocar shaders ni pipelines; su coste son reconstrucciones en lugar de refits de esos BLAS. `0` = como antes. Log: `rt_sanitize` al arrancar, `rt_kept_from_update`, `rt_updates_rebuilt`, `rt_rebuilt_with_own_scratch` en la línea de 8 GB. De Mandy 909503b (y de9e894, ya presente) |

## VIctory Suspect v1.0.1: ritmo de la generación de fotogramas

Solo de ejecución (no preparan otra vez los pipelines ni tocan la traducción de shaders). Código portado: ver
`NOTICE.md`. Nada de esto está medido en este motor todavía; los defectos dejan todo como en 1.0.0. Al crear la
swap chain, el log dice los valores de esta partida en una línea:
`frame pacing: SUSPECT_FG_SHOW_QUEUE=off SUSPECT_FG_SHOWN_METER=on SUSPECT_SL_REFLEX_MARKERS_OPT=off SUSPECT_SL_REFLEX_SLEEP=Auto; the window's swap chain is on the graphics queue`.
(`SUSPECT_REFLEX_MARKERS` y `SUSPECT_REFLEX_FG_OPTIMIZE` se retiraron en 1.2: los marcadores de Reflex van siempre donde los pone VODKA 0.8.0 y `use_markers_to_optimize` lo manda `SUSPECT_SL_REFLEX_MARKERS_OPT`.)

Para comparar (A/B, misma escena, misma resolución, FSR FG 2x): la línea `frame generation shown: ...` de cada 5 s
termina con `ready on the card (N timestamps before the presents, on the graphics queue | on the presents' own queue): between pictures median ... ms, 95th percentile ..., 99th ..., longest ...; change from one step to the next mean ... ms, 95th percentile ...`.
Son marcas de tiempo de la tarjeta al final de la lista que pone cada imagen de FG en la ventana (cuándo la cola de
la swap chain llegó a ese present): con mejor ritmo, `change from one step to the next mean` y `longest` bajan.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_FG_SHOW_QUEUE | off | `1` = con la generación de fotogramas de FSR propia (no el proxy de FSR, ni Streamline, ni XeFG) encendida al arrancar, la swap chain se crea en una cola propia de prioridad alta y las imágenes generadas y la del juego se ponen en la ventana desde ahí: la cola gráfica dibuja la imagen en una textura intermedia, la cola propia la copia al buffer de la ventana y presenta. Las imágenes se reparten en tandas (de 3 a 5 juegos, como mucho 384 MiB) que un hilo muestra a su hora cuando la tarjeta las termina, sin esperar a la cola gráfica. Coste: al menos dos juegos de imágenes más en la tarjeta (unos 90 MB a 1440p SDR, unos 400 MB a 4K HDR) y 3 buffers en la swap chain. Si la cola o la swap chain no se pueden crear, se queda en la cola gráfica (log `warn`). Con ella, `SUSPECT_FG_PACE_MADE` no hace nada. Apagado por defecto: no se ha probado en una tarjeta en este motor. Con DLSS FG / MFG Unlocker no actúa (Streamline crea su propia swap chain) |
## VIctory Suspect v1.0.1: pasadas del traductor de shaders (apagadas por defecto)

Pasadas exactas traídas de otros traductores de la familia (ver `NOTICE.md`): el mismo resultado para cualquier entrada (con la única salvedad anotada en `SUSPECT_SMEM_VEC`),
con menos instrucciones. Cada una tiene su interruptor y todas están apagadas: sin ninguna, cada shader traducido sale
byte a byte como antes. **Encender cualquiera prepara otra vez los shaders y los pipelines** (la primera partida con ella
tarda más en cargar y puede dar tirones mientras se preparan); sus traducciones se guardan aparte y no borran ni
sustituyen las de la partida sin ella, así que apagarla vuelve a usar las de antes. Al arrancar, el log dice cuáles están
encendidas (`shader translation: v1.0.1 passes on`). Ninguna tiene todavía una medida de FPS propia.
`scripts\SHADER_PASS_COUNTS.ps1` cuenta lo que quita cada una en los shaders sintéticos de las pruebas del repositorio.

| Variable | Defecto | Que hace |
|---|---|---|
| SUSPECT_SHADER_PACK_101 | 0 | `1` = enciende todas las de esta tabla a la vez, para una sola prueba A/B con una sola preparación. Una con su variable a `0` se queda fuera. Prepara otra vez los shaders |
| SUSPECT_SHADER_SINK_LCA | 0 | `1` = un valor sin efectos se calcula en el bloque donde se juntan sus usos y no antes (nunca dentro de un bucle del que estaba fuera): menos trabajo en los caminos que no lo usan. Prepara otra vez los shaders |
| SUSPECT_BOUNDED_LOOPS | 0 | `1` = un bucle que se demuestra que termina antes del límite de iteraciones pierde el contador de ese límite (una suma, una comparación y una unión por vuelta), y el compilador del driver ve su número de vueltas. Prepara otra vez los shaders |
| SUSPECT_SHADER_D2 | 0 | `1` = sobre todo en programas de cálculo y de malla: las operaciones de onda sobre un valor igual en toda la onda se simplifican, y el intercambio entre las dos mitades de una onda de la consola partida en dos se quita cuando el valor es igual en todo el grupo (sin memoria de grupo ni barreras); comparaciones sin signo y mínimos y máximos resueltos por los rangos de los valores; descriptores, tamaños y lecturas de constantes fuera de los bucles; barreras y vallas de memoria innecesarias fuera. Prepara otra vez los shaders |
| SUSPECT_MESH_FOLD | 0 | `1` = en una tarjeta de ondas de 32, un programa de malla de 64 a 128 hilos, sin memoria de grupo, cuyos hilos nunca se comunican, corre como una onda de 32 que da vueltas, solo tantas como pidan sus cuentas, y las lecturas iguales en cada vuelta se hacen una vez antes. Si no se puede demostrar, el shader queda como estaba. Prepara otra vez los shaders |
| SUSPECT_SMEM_VEC | 0 | `1` = una lectura escalar de varias palabras (`s_buffer_load_dwordx2` a `x16`) y una lectura global de dos a cuatro (`global_load_dwordx2` a `x4`) leen hasta cuatro palabras con una sola lectura en vez de una lectura, una suma y una comprobación por palabra. Los mismos bytes, salvo en una lectura que empieza a menos de 12 bytes de 2^32 (desplazamientos negativos), que ninguna vista de la consola contiene. Prepara otra vez los shaders |
| SUSPECT_WHOLE_WAVES_101 | 0 | `1` = 18 programas de cálculo más corren como ondas enteras de la consola (dos hilos de la consola por hilo, o las ramas de su código entre hilos tomadas por la onda entera), y las parejas de hilos aceptan también grupos de varias ondas con memoria de grupo propia (también en los programas que ya iban por parejas); el que no se pueda traducir así se queda como antes. Prepara otra vez los shaders |

## VIctory Suspect v1.0.2: interruptores que llegan con VODKA 0.7.2 (`60e4ffd`)

Valores por defecto: los de VODKA. La lista completa, con lo que cambia frente a Suspect, está en
`docs/v1.0.2/DIFERENCIAS-VODKA.md` del repositorio.

| Variable | Por defecto | Qué hace |
|---|---|---|
| SUSPECT_PROMOTE_BINDINGS | on | vinculaciones promovidas a la firma raíz (de Whiskey v0.1.1, vía VODKA). `0` = apagadas. Cambia la traducción de shaders |
| SUSPECT_PROMOTE_CBVS / _SRVS / _SAMPLERS / _TABLE_SRVS / _TABLE_UAVS | como VODKA | qué clases se promueven |
| SUSPECT_PAIRED_SHADOWS | on | sombras emparejadas en tres shaders de sombras. `0` = como antes |
| SUSPECT_UPLOAD_TAILS | off | colas de subida (`1` = encendidas) |
| SUSPECT_DSTORAGE_PRIORITY | off | prioridad de los trabajadores de DirectStorage (`match`, `above`, `1`, `on`). `SUSPECT_NV_DSTORAGE_PRIORITY` gana si está puesta |
| Resto (ABI_WIDE_LOADS, EXEC_CLEANUP, LIGHTING_GATES, REMATERIALIZE, …) | como VODKA | pases del traductor de shaders y del optimizador de VODKA 0.7.2 |

## VIctory Suspect v1.2: interruptores que llegan con VODKA 0.8.0 (`v0.8.1`)

Valores por defecto: los de VODKA. Los de «ejecución» no cambian la caché de shaders ni los pipelines (están en
`RUNTIME_ONLY` de `pipeline/manifest.rs`); los de «identidad» sí: cambiarlos prepara otra vez los shaders afectados
(`bogdy_shader::emit::key::LATER_SWITCHES`). `SUSPECT_REFLEX_MARKERS`, `SUSPECT_REFLEX_FG_OPTIMIZE` y los
`SUSPECT_EVIDENCE_*` ya no existen.

| Variable | Por defecto | Qué hace |
|---|---|---|
| SUSPECT_FLIP_REBASE | on | ejecución. `0` = los plazos de cada tipo de evento de flip no se recalculan tras una espera bloqueante perdida |
| SUSPECT_FRAME_CATCH_UP | off | ejecución. `1` = una espera corta del límite de fotogramas puede tomar el último tick perdido (el log lo dice una vez) |
| SUSPECT_PRESENT_MAX_INFLIGHT | 0 | ejecución. `1`–`8` = tope de presents en vuelo; `0` = sin tope |
| SUSPECT_SL_REFLEX_LIMIT | off | ejecución. Límite de Streamline Reflex: `base` (intervalo del juego), `output` (intervalo de salida con FG) o microsegundos fijos (1000–200000) |
| SUSPECT_SL_REFLEX_SLEEP | auto | ejecución. `auto` = sin `slReflexSleep` con DLSS FG desbloqueada salvo que haya límite; `1`/`on` = siempre; `0`/`off` = nunca |
| SUSPECT_SL_REFLEX_MARKERS_OPT | off | ejecución. `1`/`on` = `use_markers_to_optimize` en Streamline Reflex (diagnóstico) |
| SUSPECT_REFLEX_CPU_SLEEP | auto | ejecución. Reflex por NVAPI: `auto` (sin sueño mientras la CPU manda), `always`, `never` |
| SUSPECT_D3D12_BG_MODE | sin definir | ejecución. Modo de procesamiento en segundo plano del driver: `allowed`, `no-work` o `no-profiling` (los dos últimos piden Modo desarrollador) |
| SUSPECT_THIN_BOOST_CAP_STREAMING | on | ejecución. `0` = sin el tope de subida de prioridad mientras hay streaming (CPU de ≤12 hilos) |
| SUSPECT_THIN_STEAL_SMALLEST | on | ejecución. `0` = el robo de trabajo entre listas finas no empieza por la más pequeña |
| SUSPECT_THIN_PREFIX_FLUSH | on | ejecución. `0` = sin el envío del prefijo de una lista fina que ya espera |
| SUSPECT_CARD_PRELUDE | off | ejecución. `1` = preludio de listas de ayuda en la tarjeta |
| SUSPECT_TEXTURE_ASYNC_UPLOAD | off | ejecución. `1` = subida de texturas en cola asíncrona (orden conservador por defecto) |
| SUSPECT_HOT_FLAGS_CACHE | on | ejecución. `0` = las listas guardan sus pipelines sin la caché de banderas calientes |
| SUSPECT_INDIRECT_ADAPTIVE_SPLIT | off | ejecución. `1` = partes de ExecuteIndirect según el tamaño del dispatch |
| SUSPECT_COMPACT_TRANSIENT_CACHE | on | ejecución. `0` = caché de tablas transitorias en la forma antigua (no compacta) |
| SUSPECT_SAFECOPY_SSE2_CUTOFF | 256 | ejecución. Bytes desde los que la copia segura de lectura usa AVX2 (mínimo 64; sin AVX2 no se usa) |
| SUSPECT_DSTORAGE_STARVATION_GUARD | on | ejecución. `0` = la reserva de prioridad del grupo automático de lectores de DirectStorage (≤12 hilos, sin núcleos E, sin cuenta fijada) se apaga |
| SUSPECT_PANEL_POSITION | top-left | ejecución. Esquina del F9: `top-left`, `top-right`, `bottom-left`, `bottom-right` |
| SUSPECT_MENU_SCALE | 100% | ejecución. Tamaño del F10 (75–115 %) |
| SUSPECT_OVERLAY_OPACITY | 80% | ejecución. Opacidad de F9, F10 y avisos (40–100 %); el texto queda sólido |
| SUSPECT_OVERLAY_THEME | ember (el de Suspect) | ejecución. `preset;clave=#rrggbb;…` que pasa el launcher: preset (`ember`, `obsidian`, `paper`, `vice`, `ocean`, `leonida`, `zinc`, `chalk`, `ink`) y colores sueltos |
| SUSPECT_BUFFER_SEQ_ISOLATE | on | ejecución. `0` = las cachés de copias de buffer se invalidan con cualquier cambio de dirección |
| SUSPECT_STAGE_QUICK_META | on | ejecución. `0` = sin la lectura rápida de metadatos de las vistas preparadas |
| SUSPECT_COPY_SIMPLE_FAST_WRITE | on | ejecución. `0` = copia simple de descriptores por la vía lenta |
| SUSPECT_FED_DIRECT | auto | ejecución. `1`/`0` fuerza o apaga la subasignación de buffers pequeños en VRAM visible (auto: tarjetas de menos de 10 GiB con GPU_UPLOAD) |
| SUSPECT_GEOMETRY_CHUNK_MB | auto | ejecución. `1`, `2` o `4` = tamaño del trozo de geometría dispersa |
| SUSPECT_GEOMETRY_FULLEST_FIRST | off | ejecución. `1` = geometría en el montón más lleno primero |
| SUSPECT_POOL_PACK | off | ejecución. `1` = empaquetado del grupo de alias colocado en varios órdenes (hasta 256 miembros) |
| SUSPECT_UHD_PACK | on | ejecución. Con `SUSPECT_POOL_PACK=1`, lo extiende hasta 1024 miembros; `0` = solo grupos pequeños |
| SUSPECT_PLACED_UNMAP_EVICT | on | ejecución. `0` = las texturas colocadas no se expulsan al desmapear el paginador |
| SUSPECT_RECORD_POOL | defecto del juego ampliado | ejecución. Registros que caben en el grupo del título; `0` = el del título tal cual |
| SUSPECT_RT_TRANSIENT_POOL | on | ejecución. `0` = sin el grupo de transitorios del trazado de rayos |
| SUSPECT_RT_COMPACT_SEGREGATE | on | ejecución. `0` = zonas de preparación y compactadas del RT juntas |
| SUSPECT_RT_SCOPED_BARRIERS | off | ejecución. `1` = barreras UAV del RT limitadas a los recursos conocidos |
| SUSPECT_RT_PREBUILD_MEMO | off | ejecución. `1` = reutiliza construcciones previas del RT que no cambiaron |
| SUSPECT_RTAS_COPY_BARRIER | auto | ejecución. Barrera tras copiar la estructura de aceleración (por defecto solo en Wine) |
| SUSPECT_VIEW_AGE | auto | ejecución. `1` = vistas preparadas por adelantado con su casilla retenida; `0` = solo contar las jóvenes (por defecto solo en Wine) |
| SUSPECT_SWAP_BUFFERS | 3 | ejecución. 2–4: profundidad de retirada de la swap chain propia (con Streamline manda Streamline) |
| SUSPECT_OPUS_AVX2_SILK | on | ejecución. `0` = decodificador SILK de Opus sin AVX2 |
| SUSPECT_PREPARE_FORCE_PIPELINES | sin definir | ejecución. `1` = la preparación de shaders no se fía de las huellas previas de pipelines |
| SUSPECT_CUBE_ARRAYS | on | identidad. `0` = sin los arrays de cubos en los shaders sustituidos |
| SUSPECT_LOCAL_WAVE_BODY | on | identidad. `0` = sin el cuerpo de onda local en los shaders sustituidos |
| SUSPECT_ROUNDED_POINT_SAMPLES | on | identidad. `0` = muestras de punto sin redondear en los shaders sustituidos |
| SUSPECT_SUBMERGED_VOLUME_COLUMNS | on | identidad. `0` = sin las columnas de volumen sumergido |
