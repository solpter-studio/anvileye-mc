# RustScan

Plugin de administración para **Paper** con arquitectura **Rust-first** (~69 %
Rust / ~31 % Java): casi toda la lógica del plugin (escáner, acumulación de
sesiones, historial, export JSON/CSV, diff, clusters BFS, heatmap 2D, monitor
watch, webhooks HTTP y servidor Prometheus) corre en un núcleo nativo **Rust**
vía JNI, mientras Java actúa únicamente como adaptador fino de Bukkit/Paper.

> Estado: **v0.6.0**, probado en Paper 1.21.11 con Java 21.

## Qué hace

- `/rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z]` — cuenta
  uno o varios bloques, devuelve el más cercano y el top de chunks.
- `/rscan entities [radio] [--type <tipo>] [--at x,z]` — cuenta entidades y tile entities.
- `/rscan lag [radio] [--at x,z]` — ranking de chunks según una heurística configurable.
- `/rscan clusters [id]` — agrupa chunks adyacentes activos en **Rust** (BFS 4-conexo).
- `/rscan heatmap [id] [--world <mundo>]` — mapa de calor 2D en **Rust**
  (grilla clicable con colores Adventure en juego; ASCII en consola).
- `/rscan history [n]` — historial persistido en disco por **Rust**.
- `/rscan diff [idA] [idB]` — compara dos escaneos en **Rust** (deltas por tipo y chunk).
- `/rscan watch <status|on|off|now>` — monitor programado con alertas por umbral
  y pico de lag, más webhook JSON enviado desde **Rust**.
- `/rscan metrics` — servidor HTTP embebido en **Rust** (`/metrics` Prometheus y `/health`).
- `/rscan status` / `/rscan cancel` / `/rscan export [json|csv]` / `/rscan reload`.

## Arquitectura Rust-first (~69 % Rust / ~31 % Java)

```
Paper / Bukkit (capa fina en Java — 6 archivos, ~31 % SLOC)
  RustScanPlugin  -> ciclo de vida onEnable/onDisable
  ScanCommand     -> parseo de comandos y tab-completion
  Config          -> lectura de config.yml -> TSV a Rust
  ScanSession     -> lectura de Bukkit (palette, ChunkSnapshot, entities, tileEntities(false))
  ScanManager     -> scheduler Bukkit, TPS sampler, render Adventure/chat
  NativeBridge    -> extracción del .so/.dll/.dylib y puente JNI
         |
         v  JNI (catch_unwind en cada punto de entrada)
libscancore (motor en Rust — 10 módulos, ~69 % SLOC, 0 deps extra)
  native/src/model.rs     -> modelos y parser de configuración
  native/src/state.rs     -> sesiones activas, acumulación y formateo de resúmenes
  native/src/scanner.rs   -> escaneo de bloques, tiles y scoring de lag
  native/src/analysis.rs  -> diffScans, clusters BFS 4-conexo, heatmap 2D
  native/src/history.rs   -> persistencia TSV en disco, recorte y búsqueda por prefijo
  native/src/exporter.rs  -> exportación directa a JSON y CSV
  native/src/watch.rs     -> evaluación de umbrales, picos por diff y cooldown
  native/src/webhook.rs   -> payload JSON y cliente HTTP/1.1 POST en Rust (std::net)
  native/src/metrics.rs   -> servidor HTTP embebido en Rust (/metrics y /health)
  native/src/lib.rs       -> fachada JNI y tests unitarios
```

## Compilar y probar

Requisitos: Rust, JDK 21 y Maven.

```bash
export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
./scripts/build.sh
./scripts/test-server.sh
```

- `./scripts/build.sh` ejecuta los tests unitarios de Rust, compila
  `libscancore.so` en release y empaqueta `plugin/target/RustScan-0.6.0.jar`.
- `./scripts/test-server.sh` arranca Paper 1.21.11 con Java 21, valida todos
  los comandos, los webhooks HTTP enviados por Rust y el scrape en vivo de
  `/metrics` y `/health` servidos por Rust.

## Resultado verificado

Prueba real en Paper 1.21.11 build 132, Java 21 y Linux x86_64:

| Prueba | Resultado |
|---|---|
| `blocks diamond_block 2 --y -64:-55` | 7 bloques en **89 ms** (palette omitió 24/25 chunks) |
| `blocks chest 0 --at 40,40` | 1 cofre en **1 chunk** (`[2,2]`, 99 ms) |
| `blocks spawner,hopper 2` | 5 bloques en **249 ms** (ruta tile entities sin snapshot) |
| `blocks diamond_block 2 --world world,world_nether` | 8 bloques (7+1) en **99 ms** (palette omitió 48/50 + 13 secciones) |
| `watch now` (rondas 1 y 2) | Alerta `lag_threshold` y `lag_threshold_and_spike` (`+7.0` en `[2,1]`) + 2 Webhooks HTTP 204 desde Rust |
| `clusters` (Rust BFS) | Cluster #1 `[1..2, 1..2]` **40.0** (3 chunks); Cluster #2 `[0,0]` **30.0** (1 chunk) |
| `heatmap` (Rust 2D) | Grilla 5×5 `X -2..2, Z -2..2`, pico `30.00` en `[0,0]` |
| `curl /metrics` y `/health` (servidor Rust) | `rustscan_server_tps 20.00`, `rustscan_watch_runs_total 2`, `"engine":"rust"`, `"version":"0.6.0"` |
| `blocks dirt 8` + `status` / `cancel` | Status 32/289 (11 %), cancelado en 61/289 (449 ms) |

Salida final: `OK: prueba de integración completada.`

## Permisos

- `rustscan.use` — acceso básico, `status`, `history`, `diff`, `clusters`, `heatmap`.
- `rustscan.scan` — ejecutar escaneos.
- `rustscan.export` — exportar JSON/CSV.
- `rustscan.cancel` — cancelar escaneos.
- `rustscan.alerts` — recibir alertas automáticas de lag en chat.
- `rustscan.admin` — `watch`, `metrics` y `reload`.

## CI multiplataforma

`.github/workflows/ci.yml` compila `libscancore` en matriz para
`linux-x86_64`, `linux-aarch64`, `windows-x86_64`, `macos-aarch64` y
`macos-x86_64` (sin dependencias C/OpenSSL externas), y ensambla un JAR
universal.
