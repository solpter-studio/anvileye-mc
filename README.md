# RustScan

Plugin de administración para **Paper** que escanea regiones del mundo, detecta
focos de lag y picos de crecimiento, y delega el análisis pesado en un núcleo
escrito en **Rust** mediante JNI.

> Estado: **v0.4.0**, probado en Paper 1.21.11 con Java 21.

## Qué hace

- `/rscan blocks <material[,material]> [radio] [--y min:max]` — cuenta uno o
  varios bloques, devuelve el más cercano y el top de chunks.
- `/rscan entities [radio] [--type <tipo>]` — cuenta entidades y tile entities.
- `/rscan lag [radio]` — ranking de chunks según una heurística configurable.
- `/rscan history [n]` — lista el historial persistido de escaneos.
- `/rscan diff [idA] [idB]` — compara dos escaneos en Rust (por defecto los dos
  más recientes del mismo tipo) y muestra deltas por entidad, tile entity y chunk.
- `/rscan watch <status|on|off|now>` — monitor programado de lag con alertas a
  admins (`rustscan.alerts`) y webhook HTTP JSON.
- `/rscan status` / `/rscan cancel` — progreso y cancelación.
- `/rscan export [json|csv]` — exporta el último resultado.
- `/rscan reload` — recarga la configuración y reprograma el monitor watch.

Novedades de v0.4:

- **Escaneos programados y alertas automáticas (`WatchMonitor`)**: vigila lag
  en los mundos configurados y alerta cuando un chunk supera `lag-threshold` o
  crece más de `delta-threshold` respecto a la ronda anterior (calculado en
  Rust con `diffScans`).
- **Webhook HTTP asíncrono (`WebhookNotifier`)**: POST JSON no bloqueante
  compatible con Discord, Slack o endpoints propios (Java 21 `HttpClient`, sin
  dependencias externas).
- **Soporte Linux ARM64 (`linux-aarch64`)** en `NativeBridge` y `scripts/build.sh`.
- **CI multiplataforma** en `.github/workflows/ci.yml`: compila `libscancore`
  para Linux x86_64, Linux ARM64, Windows x86_64, macOS ARM64 y macOS x86_64 y
  empaqueta un JAR universal.

## Arquitectura

```
Paper (main thread)
  RustScanPlugin
    ScanCommand -> ScanManager -> ScanSession
                     |  ^          |  palette prefilter + ChunkSnapshot / tile entities (false)
                     |  |          v
                     |  |  CompletableFuture
                     |  |          |
               WatchMonitor        v
                  |        RustScan-Worker (1 hilo)
                  |                |  desempaquetado de secciones no vacías + JNI
            WebhookNotifier        v
            (HTTP async)    NativeBridge (JNI)
                                   |
                            libscancore.so (Rust)
                              scanChunk / scanTiles / analyzeChunks / diffScans
                                   |
                            resultado -> main thread (+ ScanHistory)
```

- Todo el acceso a Bukkit (`Chunk#contains`, `Chunk#getChunkSnapshot`,
  `Chunk#getEntities`, `Chunk#getTileEntities(false)`) ocurre en el main thread.
- El desempaquetado de secciones de `ChunkSnapshot` (inmutable y thread-safe) y
  todo el cómputo JNI corren en `RustScan-Worker`.
- La librería nativa se empaqueta en el JAR, se extrae a
  `plugins/RustScan/native/` y se carga con `System.load()`.

### Estrategias de escaneo de bloques

1. **Ruta rápida de tile entities**: si todos los materiales tienen block entity
   (spawner, hopper, cofre, horno, shulker, signs, camas, etc.), lee solo
   `Chunk#getTileEntities(false)` y envía las coordenadas a Rust `scanTiles`.
2. **Ruta snapshot async (palette + secciones)**: si los materiales no tienen
   propiedades de blockstate (`diamond_block`, `stone`, `obsidian`,
   `ancient_debris`, etc.), `Chunk#contains(BlockData)` descarta chunks vacíos
   sin capturar snapshot; para los restantes, el worker salta secciones vacías
   con `ChunkSnapshot#isSectionEmpty(sy)` y analiza cada sección en Rust.
3. **Ruta snapshot async (secciones)**: para bloques con propiedades
   (`oak_stairs`, `grass_block`, etc.), captura snapshot y salta secciones
   vacías en el worker.

## Protocolo interno

Java y Rust intercambian arrays primitivos y TSV para evitar dependencias y
mantener el puente simple.

- `scanChunk(int[] ids, int[] targets, cx, cz, minY, height, ox, oy, oz)` →
  `OK	count	x	y	z	distance`
- `scanTiles(String tsv)` →
  `OK	total	nearestTarget	nearestX	nearestY	nearestZ	distance` + `CHUNK`
- `analyzeChunks(String tsv)` →
  `OK`, `TOTAL`, `ENTITY`, `TILE`, `CHUNK` (con índice de mundo)
- `diffScans(String tsv)` →
  `OK`, `SUMMARY`, `ENTITY_DELTA`, `TILE_DELTA`, `CHUNK_DELTA`

## Compilar

Requisitos: Rust, JDK 21 y Maven.

```bash
export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
./scripts/build.sh
```

Ejecuta los 8 tests unitarios de Rust, compila `libscancore.so` en release y
genera `plugin/target/RustScan-0.4.0.jar`.

## Probar en un Paper real

```bash
./scripts/build.sh
./scripts/test-server.sh
```

Arranca Paper 1.21.11 con Java 21 y un receptor HTTP local para webhooks,
prepara un fixture determinista en overworld y Nether, ejecuta todos los modos
de escaneo, dispara alertas de `watch` (umbral y pico por diff en Rust), valida
los payloads JSON recibidos en el webhook, prueba `history`, `diff`, `export`,
`reload`, `status` y `cancel`. Termina con `OK: prueba de integración completada.`

## Resultado verificado

Prueba real en Paper 1.21.11 build 132, Java 21 y Linux x86_64:

| Prueba | Resultado |
|---|---|
| `blocks diamond_block 2 --y -64:-55` | 7 bloques en **83 ms** (palette omitió 24/25 chunks) |
| `blocks diamond_block 2 --world world,world_nether` | 8 bloques (7+1) en **99 ms** (palette omitió 48/50 + 13 secciones) |
| `blocks spawner,hopper 2` | 5 bloques en **248 ms** (ruta tile entities sin snapshot) |
| `entities 2` / `--type zombie` / `--all-worlds` | 25 entidades, 20 zombis, 3 mundos (18/27 chunks) |
| `watch now` (ronda 1) | Alerta `lag_threshold` en `world [0,0]` (`25.0 >= 20.0`) + Webhook HTTP 204 |
| Mutación (+5 zombis, +1 hopper) + `watch now` (ronda 2) | Alerta `lag_threshold_and_spike` (`+7.0` en `world [2,1]`, `7.0 -> 14.0`) + Webhook HTTP 204 |
| `diff` (Rust `diffScans`) | `ZOMBIE +5`, `HOPPER +1`, `[2,1] +7.0`, `[0,0] +5.0` |
| `history 5` | Persistido en `plugins/RustScan/history/` |
| `blocks dirt 8` + `status` / `cancel` | Status 32/289 (11 %), cancelado en 64/289 (449 ms) |

## Configuración

`plugin/src/main/resources/config.yml`:

```yaml
max-radius: 16
default-radius: 4
block-max-radius: 8
scan:
  max-worlds: 4
  batch-chunks: 8
  tile-fast-path: true
  palette-prefilter: true
  block-budget-ms: 4
  block-y-min: -64
  block-y-max: 128
  max-results: 20
lag:
  entity-weight: 1.0
  tile-weight: 2.0
  hopper-weight: 5.0
  spawner-weight: 3.0
  top-chunks: 10
history:
  max-entries: 20
  directory: history
watch:
  enabled: false
  interval-seconds: 300
  radius: 6
  worlds: []
  lag-threshold: 50.0
  delta-threshold: 15.0
  cooldown-seconds: 60
  webhook-url: ""
export:
  directory: exports
```

## Permisos

- `rustscan.use` — acceso básico, `status`, `history`, `diff`.
- `rustscan.scan` — ejecutar escaneos.
- `rustscan.export` — exportar.
- `rustscan.cancel` — cancelar.
- `rustscan.alerts` — recibir alertas automáticas de lag en chat.
- `rustscan.admin` — `watch` y `reload`.

## Limitaciones

- Solo escanea chunks ya cargados.
- Un worker y un escaneo activo a la vez (si un escaneo manual está en curso,
  la ronda automática de `watch` se omite sin error).
- El prefiltro por palette aplica a bloques sin propiedades de blockstate; el
  resto salta secciones vacías en el worker.
- La compilación local genera el binario de la arquitectura actual; el JAR
  universal con 5 plataformas se ensambla en `.github/workflows/ci.yml`.
- Un segfault nativo puede tumbar la JVM; los pánicos de Rust se capturan en
  la frontera JNI.
