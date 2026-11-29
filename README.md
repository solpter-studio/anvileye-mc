# RustScan

Plugin de administración para **Paper** que escanea regiones del mundo, detecta
focos y granjas multi-chunk de lag, genera mapas de calor, compara escaneos y
expone métricas Prometheus, delegando el análisis pesado en un núcleo escrito en
**Rust** mediante JNI.

> Estado: **v0.5.0**, probado en Paper 1.21.11 con Java 21.

## Qué hace

- `/rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z]` — cuenta
  uno o varios bloques, devuelve el más cercano y el top de chunks.
- `/rscan entities [radio] [--type <tipo>] [--at x,z]` — cuenta entidades y tile entities.
- `/rscan lag [radio] [--at x,z]` — ranking de chunks según una heurística configurable.
- `/rscan clusters [id]` — agrupa chunks adyacentes activos en **Rust** (BFS
  4-conexo) para detectar granjas multi-chunk.
- `/rscan heatmap [id] [--world <mundo>]` — genera un **mapa de calor 2D** en
  Rust (grilla clicable con colores en Adventure para jugadores; ASCII en consola).
- `/rscan history [n]` — lista el historial persistido de escaneos.
- `/rscan diff [idA] [idB]` — compara dos escaneos en Rust y muestra deltas por
  entidad, tile entity y chunk.
- `/rscan watch <status|on|off|now>` — monitor programado de lag con alertas a
  admins (`rustscan.alerts`) y webhook HTTP JSON.
- `/rscan metrics` — estado del servidor embebido Prometheus (`/metrics` y `/health`).
- `/rscan status` / `/rscan cancel` / `/rscan export [json|csv]` / `/rscan reload`.

Novedades de v0.5:

- **Detección espacial de clusters en Rust (`findClusters`)**: identifica granjas
  que abarcan varios chunks adyacentes y ordena por score/bloques combinados.
- **Mapa de calor 2D en Rust (`renderHeatmap`)**: normaliza la actividad en 5
  niveles; en juego cada celda es clicable para teletransportarse al chunk.
- **Métricas Prometheus y `/health` (`MetricsServer`)**: servidor HTTP ligero
  sin dependencias externas (`com.sun.net.httpserver.HttpServer`, enlazado a
  `127.0.0.1` por defecto) que expone TPS, MSPT, contadores de escaneos y
  gauges de watch por mundo.
- **Escaneo remoto por coordenadas (`--at x,z`)**: permite escanear cualquier
  región cargada sin teletransportarse.

## Arquitectura

```
Paper (main thread)
  RustScanPlugin
    ScanCommand -> ScanManager -> ScanSession
                     |  |  ^       |  palette prefilter + ChunkSnapshot / tile entities (false)
                     |  |  |       v
                     |  |  |  CompletableFuture
                     |  |  |       |
            MetricsServer  WatchMonitor
            (/metrics)     (WebhookNotifier)
                                   v
                            RustScan-Worker (1 hilo)
                                   |  secciones no vacías + JNI
                                   v
                            NativeBridge (JNI)
                                   |
                            libscancore.so (Rust — 7 funciones JNI)
                              version / scanChunk / scanTiles / analyzeChunks
                              diffScans / findClusters / renderHeatmap
```

## Protocolo interno (7 símbolos JNI)

- `version()` → `"0.5.0"`
- `scanChunk(int[] ids, int[] targets, cx, cz, minY, height, ox, oy, oz)`
- `scanTiles(String tsv)`
- `analyzeChunks(String tsv)`
- `diffScans(String tsv)`
- `findClusters(String tsv)`
- `renderHeatmap(String tsv)`

Todos los puntos de entrada capturan pánicos de Rust con `catch_unwind`.

## Compilar y probar

Requisitos: Rust, JDK 21 y Maven.

```bash
export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
./scripts/build.sh
./scripts/test-server.sh
```

- `./scripts/build.sh` ejecuta los **11 tests unitarios de Rust**, compila
  `libscancore.so` en release y empaqueta `plugin/target/RustScan-0.5.0.jar`.
- `./scripts/test-server.sh` arranca Paper 1.21.11 con Java 21, un receptor
  local de webhooks y el endpoint Prometheus activo, valida todos los comandos,
  los payloads JSON de webhook y el scrape en vivo de `/metrics` y `/health`.

## Resultado verificado

Prueba real en Paper 1.21.11 build 132, Java 21 y Linux x86_64:

| Prueba | Resultado |
|---|---|
| `blocks diamond_block 2 --y -64:-55` | 7 bloques en **86 ms** (palette omitió 24/25 chunks) |
| `blocks chest 0 --at 40,40` | 1 cofre en **1 chunk** (`[2,2]`, 99 ms) |
| `blocks spawner,hopper 2` | 5 bloques en **249 ms** (ruta tile entities sin snapshot) |
| `blocks diamond_block 2 --world world,world_nether` | 8 bloques (7+1) en **99 ms** (palette omitió 48/50 + 13 secciones) |
| `watch now` (umbral + pico por diff en Rust) | Alerta `lag_threshold` (`25.0 >= 20.0`) y `lag_threshold_and_spike` (`+7.0` en `[2,1]`) + 2 Webhooks HTTP 204 validados |
| `clusters` (Rust `findClusters`) | Cluster #1 `[1..2, 1..2]` **40.0** (3 chunks: 7 tiles, 4 hoppers, 2 spawners); Cluster #2 `[0,0]` **30.0** (1 chunk: 30 ent) |
| `heatmap` (Rust `renderHeatmap`) | Grilla 5×5 `X -2..2, Z -2..2`, pico `30.00` en `[0,0]` |
| `curl /metrics` y `/health` | `rustscan_server_tps 20.00`, `rustscan_server_mspt 0.55`, `rustscan_watch_runs_total 2`, `rustscan_watch_max_chunk_score{world="world"} 30.00` |
| `blocks dirt 8` + `status` / `cancel` | Status 32/289 (11 %), cancelado en 64/289 (449 ms) |

Salida final: `OK: prueba de integración completada.`

## Configuración

Ver `plugin/src/main/resources/config.yml` (incluye `scan`, `lag`, `history`,
`watch`, `metrics` y `export`). Por seguridad, tanto `watch` como `metrics`
vienen desactivados por defecto y `metrics.bind` apunta a `127.0.0.1`.

## Permisos

- `rustscan.use` — acceso básico, `status`, `history`, `diff`, `clusters`, `heatmap`.
- `rustscan.scan` — ejecutar escaneos.
- `rustscan.export` — exportar JSON/CSV.
- `rustscan.cancel` — cancelar escaneos.
- `rustscan.alerts` — recibir alertas automáticas de lag en chat.
- `rustscan.admin` — `watch`, `metrics` y `reload`.

## CI multiplataforma

`.github/workflows/ci.yml` compila el núcleo Rust en matriz para
`linux-x86_64`, `linux-aarch64`, `windows-x86_64`, `macos-aarch64` y
`macos-x86_64`, y ensambla un JAR universal.
