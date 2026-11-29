# RustScan

Plugin de administración para **Paper** con arquitectura **Rust-first** (~75 %
Rust / ~25 % Java): casi toda la lógica del plugin —incluyendo un **escáner
offline paralelo de regiones Anvil `.mca`** (bloques, ítems en cofres/shulkers/bundles,
auditoría de salud de chunks, entidades y lag) directamente desde disco sin
cargar chunks en Paper— corre en un núcleo nativo **Rust** vía JNI, mientras
Java actúa únicamente como adaptador fino de Bukkit/Paper.

> Estado: **v0.8.0**, probado en Paper 1.21.11 con Java 21 (**110 tests
> unitarios** + integración real en Paper).

## Qué hace

- `/rscan blocks <material[,material]> [radio] [--offline] [--save] [--y min:max] [--at x,z]` — cuenta
  uno o varios bloques, devuelve el más cercano y el top de chunks.
- `/rscan entities [radio] [--offline] [--save] [--type <tipo>] [--at x,z]` — cuenta entidades y tile entities.
- `/rscan lag [radio] [--offline] [--save] [--at x,z]` — ranking de chunks según una heurística configurable.
- `/rscan items <item[,item]> [all|radio] [--min N] [--save] [--world <w>|--all-worlds] [--export]` —
  buscador offline de ítems/alijos/dupes en **cofres, barrels, hoppers, shulkers
  anidadas (MC 1.21+ `minecraft:container` y legado), bundles (`minecraft:bundle_contents`),
  hornos, macetas, vagonetas con cofre, burros/mulas, item frames y equipamiento**,
  con coordenadas exactas clicables (`/tp`) y filtro `--min N`.
- `/rscan health [all|radio] [--bloat-kb N] [--save] [--world <w>|--all-worlds] [--export]` —
  auditoría offline de salud del mundo: detecta **chunks corruptos con coordenadas exactas**,
  **NBT bloat / posibles book-bans o shulker-bans por tile entity**, y **granjas dormidas**
  en chunks descargados.
- `/rscan offline <blocks|entities|lag|items|health> ... [all|radio] [--save]` —
  atajo para ejecutar cualquier modo directamente sobre archivos `.mca`
  (`region/` y `entities/`, Overworld, `DIM-1` Nether y `DIM1` End) en hilos
  Rust en paralelo, con **0 % impacto en el main thread**.
- `/rscan clusters [id]` — agrupa chunks adyacentes activos en **Rust** (BFS 4-conexo).
- `/rscan heatmap [id] [--world <mundo>]` — mapa de calor 2D en **Rust**
  (grilla clicable con colores Adventure en juego; ASCII en consola).
- `/rscan history [n]` — historial persistido en disco por **Rust**.
- `/rscan diff [idA] [idB]` — compara dos escaneos en **Rust** (deltas por tipo y chunk).
- `/rscan watch <status|on|off|now>` — monitor programado con alertas por umbral
  y pico de lag, más webhook JSON enviado desde **Rust**.
- `/rscan metrics` — servidor HTTP embebido en **Rust** (`/metrics` Prometheus y `/health`).
- `/rscan status` / `/rscan cancel` / `/rscan export [json|csv]` / `/rscan reload`.

## Arquitectura Rust-first (~75 % Rust / ~25 % Java)

```
Paper / Bukkit (capa fina en Java — 6 archivos, ~25 % SLOC)
  RustScanPlugin  -> ciclo de vida onEnable/onDisable
  ScanCommand     -> parseo de comandos (online y offline) y tab-completion
  Config          -> lectura de config.yml -> TSV a Rust
  ScanSession     -> lectura en vivo de Bukkit (palette, ChunkSnapshot, entities, tileEntities(false))
  ScanManager     -> scheduler Bukkit, TPS sampler, dispatch offline, render Adventure/chat
  NativeBridge    -> extracción del .so/.dll/.dylib y puente JNI
         |
         v  JNI (catch_unwind en cada punto de entrada)
libscancore (motor en Rust — 12 módulos, ~75 % SLOC, solo jni + flate2 pure-Rust)
  native/src/anvil.rs     -> escáner offline paralelo (.mca/.mcc, zlib/gzip/raw, items, health, lag, blocks)
  native/src/nbt.rs       -> parser binario NBT streaming sin DOM (palette 1.16+, shulkers/bundles 1.21, bloat, Entities+Passengers)
  native/src/model.rs     -> modelos y parser de configuración
  native/src/state.rs     -> sesiones activas, acumulación, cierre offline y formateo de resúmenes
  native/src/scanner.rs   -> escaneo en vivo de bloques, tiles y scoring de lag
  native/src/analysis.rs  -> diffScans, clusters BFS 4-conexo, heatmap 2D
  native/src/history.rs   -> persistencia TSV en disco, recorte y búsqueda por prefijo
  native/src/exporter.rs  -> exportación directa a JSON (incl. containers y findings) y CSV
  native/src/watch.rs     -> evaluación de umbrales, picos por diff y cooldown
  native/src/webhook.rs   -> payload JSON y cliente HTTP/1.1 POST en Rust (std::net)
  native/src/metrics.rs   -> servidor HTTP embebido en Rust (/metrics y /health)
  native/src/lib.rs       -> fachada JNI y suite de 77 tests unitarios
```

## Compilar y probar

Requisitos: Rust, JDK 21 y Maven.

```bash
export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
./scripts/build.sh
./scripts/test-server.sh
```

- `./scripts/build.sh` ejecuta los **77 tests unitarios de Rust**, compila
  `libscancore.so` en release, ejecuta los **33 tests Java (JUnit 5 + Mockito)**
  y empaqueta `plugin/target/RustScan-0.8.0.jar`.
- `./scripts/test-server.sh` arranca Paper 1.21.11 con Java 21, valida todos
  los comandos online y offline `.mca` (incl. shulker real 1.21 dentro de cofre
  y auditoría de salud), los webhooks HTTP enviados por Rust y el scrape en
  vivo de `/metrics` y `/health` servidos por Rust.

## Resultado verificado

Prueba real en Paper 1.21.11 build 132, Java 21 y Linux x86_64:

| Prueba | Resultado |
|---|---|
| **`offline items netherite_ingot all`** | **84 ítems en 2 contenedores (64 en shulker anidada) en 1,089 chunks en 5 ms (~217,800 chunks/s)** |
| **`items netherite_ingot all --min 10`** | **Filtra hopper de 4 ítems; devuelve solo el cofre (80 ítems, 64 en shulker) en 5 ms** |
| **`offline health 2 --bloat-kb 20`** | **3 hallazgos (0 corruptos, 1 bloat 34.4 KiB, 2 lag dormido) en 25 chunks en <1 ms** |
| **`offline blocks diamond_block all --world world,world_nether`** | **8 bloques en 2,178 chunks (8 regiones `.mca`) en 14 ms (~155,571 chunks/s)** |
| **`offline blocks oak_stairs 2 --y -64:-55`** | **2 bloques (`north`+`south`) en 25 chunks en 1 ms** |
| **`offline entities 2 --type zombie` y `offline lag 2`** | **25 zombis · 7 tile entities y top lag `[0,0] 30.0` en <1 ms** |
| `blocks diamond_block 2 --y -64:-55` (online) | 7 bloques en **84 ms** (palette omitió 24/25 chunks) |
| `watch now` (rondas 1 y 2) | Alerta `lag_threshold` y `lag_threshold_and_spike` (`+7.0` en `[2,1]`) + 2 Webhooks HTTP 204 |
| `clusters` (Rust BFS) & `heatmap` (Rust 2D) | 2 clusters (`40.0` y `30.0`); grilla 5×5 pico `30.00` en `[0,0]` |
| `curl /metrics` y `/health` (servidor Rust) | `rustscan_server_tps 20.00`, `rustscan_watch_runs_total 2`, `"engine":"rust"`, `"version":"0.8.0"` |
| `blocks dirt 8` + `status` / `cancel` | Status 32/289 (11 %), cancelado en 64/289 (449 ms) |

Salida final: `OK: prueba de integración completada.`

## Configuración offline y health (`config.yml`)

```yaml
offline:
  threads: 4               # hilos Rust paralelos (1..32, acotado a los núcleos de la CPU)
  max-radius: 512          # radio máximo numérico en chunks (`all` o sin radio escanea todo el disco)
  save-before-scan: false  # si es true, ejecuta world.save() antes de leer .mca (también con --save)
health:
  bloat-kb: 256            # NBT descomprimido por chunk >= 256 KiB -> aviso (2x -> crítico)
  tile-bloat-kb: 64        # un solo block_entity >= 64 KiB -> crítico (posible book-ban/shulker-ban)
  entity-threshold: 50     # entidades en chunk descargado -> lag dormido
  tile-threshold: 32       # tile entities -> lag dormido
  hopper-threshold: 16     # hoppers -> lag dormido
  score-threshold: 50.0    # score de lag -> lag dormido
```

## Permisos

- `rustscan.use` — acceso básico, `status`, `history`, `diff`, `clusters`, `heatmap`.
- `rustscan.scan` — ejecutar escaneos online y offline (`blocks`, `entities`, `lag`, `items`, `health`).
- `rustscan.export` — exportar JSON/CSV.
- `rustscan.cancel` — cancelar escaneos.
- `rustscan.alerts` — recibir alertas automáticas de lag en chat.
- `rustscan.admin` — `watch`, `metrics` y `reload`.

## CI multiplataforma

`.github/workflows/ci.yml` compila `libscancore` en matriz para
`linux-x86_64`, `linux-aarch64`, `windows-x86_64`, `macos-aarch64` y
`macos-x86_64` (100 % pure Rust, sin dependencias C/OpenSSL externas), y
ensambla un JAR universal.
