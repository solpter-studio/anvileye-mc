<p align="center">
  <img src="assets/banner.png" alt="AnvilEye — Solpter Studio" width="100%">
</p>

# AnvilEye

Plugin de administración y auditoría para **Paper y Folia** con arquitectura
**Rust-first** (**~75 % Rust / ~25 % Java** del código fuente; la barra global de GitHub es ~68 % Rust, ~22 % Java y ~10 % shell/HTML/JS): prácticamente todo el motor corre en
una librería nativa **Rust** vía JNI (escáner online y offline paralelo `.mca`
con **Zlib, GZip, raw y LZ4**, buscador de ítems en cofres/shulkers/bundles y
`playerdata/*.dat` + Ender Chests, auditoría anti-ilegales, auditoría de salud
de chunks, historial, diff, clusters BFS, heatmap 2D, watch, webhooks,
Prometheus y **Panel Web interactivo embebido**), mientras Java actúa únicamente
como adaptador fino de Bukkit/Paper/Folia.

> Estado: **v1.0.0**, **JAR universal** (generado por CI público) probado en **Paper 1.21.11 (Java 21)**,
> **Paper 26.1.2**, **Paper 26.2** y **Paper 26.3 (Java 25)** (**167 tests
> automatizados**: 132 Rust + 35 Java, incl. smoke JNI real y 45 tests de ataque web/HTTP + integración real en las 4 versiones). El build local de desarrollo es **solo Linux x86_64**; el JAR universal de 5 plataformas lo produce el CI.

## Compatibilidad verificada (`1.21.11` en adelante)

Un único JAR compilado en bytecode Java 21 (`api-version: '1.21'`, `folia-supported: true`) funciona sin recompilar en toda la familia moderna:

| Versión Paper | Java | Formato Anvil / Jugadores soportado | Estado |
|---|---|---|---|
| **Paper 1.21.11** (build 132) | Java 21+ | `region/` + `DIM-1/` + `DIM1/`, `playerdata/*.dat`, `palette` `Name`, Zlib y LZ4 | **Verificado** |
| **Paper 26.1.2** (build 74) | Java 25 | `dimensions/minecraft/<dim>/`, `players/data/*.dat`, Zlib y LZ4 | **Verificado** |
| **Paper 26.2** (build 135) | Java 25 | `dimensions/minecraft/<dim>/`, `players/data/*.dat`, Zlib y LZ4 | **Verificado** |
| **Paper 26.3** (build 270) | Java 25 | `dimensions/minecraft/<dim>/`, `players/data/*.dat`, `palette` `TAG_STRING` y heterogéneo (`""`/`"id"`), DataVersion 5023 | **Verificado** |
| **Folia 1.21.11 – 26.3+** | Java 21/25 | `GlobalRegionScheduler` + modo `--offline` 100 % en hilos Rust, Panel Web y `/metrics` (online/watch/`--save` deshabilitados por diseño regional) | **Soportado** |

## Qué hace

- `/rscan blocks <material[,material]> [radio] [--offline] [--save] [--y min:max] [--at x,z]` — cuenta
  uno o varios bloques, devuelve el más cercano y el top de chunks.
- `/rscan entities [radio] [--offline] [--save] [--type <tipo>] [--at x,z]` — cuenta entidades y tile entities.
- `/rscan lag [radio] [--offline] [--save] [--at x,z]` — ranking de chunks según heurística configurable.
- `/rscan items <item[,item]> [all|radio] [--players] [--min N] [--save] [--export]` —
  buscador offline de ítems/alijos/dupes en **cofres, barrels, hoppers, shulkers
  anidadas (MC 1.21+ `minecraft:container` y legado), bundles (`minecraft:bundle_contents`),
  vagonetas, burros/mulas, item frames, equipamiento y (con `--players`) inventarios
  y Ender Chests offline**.
- `/rscan players <item[,item]> [--min N] [--export]` — escanea únicamente
  `world/playerdata/*.dat` (Inventory, EnderItems y equipment) resolviendo nombres
  desde `usercache.json`.
- `/rscan audit [all|radio] [--no-players] [--save] [--export]` — auditoría
  anti-ilegales sobre cofres, shulkers, entidades y `playerdata`: detecta **ítems
  prohibidos** (bedrock, command blocks, spawn eggs, etc.), **encantamientos
  imposibles o incompatibles**, **stacks ilegales** (shulkers/totems apilados) y
  **pociones modificadas** (`custom_effects`).
- `/rscan health [all|radio] [--bloat-kb N] [--save] [--export]` — auditoría de
  salud del mundo: **chunks corruptos con coordenadas exactas**, **NBT bloat /
  posibles book-bans por tile entity** y **granjas dormidas** en chunks descargados.
- `/rscan offline <blocks|entities|lag|items|players|health|audit> ...` — atajo
  directo para escaneo paralelo `.mca` (**Zlib, GZip, raw, LZ4Block/Frame y `.mcc`**)
  con **0 % impacto en el main thread** y **100 % seguro en Folia**.
- `/rscan web` / `/rscan metrics` — servidor HTTP embebido en **Rust** con
  **Panel Web interactivo** (Canvas Heatmap 2D con zoom/pan/copy-`/tp`, tabla de
  alijos y jugadores, tabla de hallazgos `health`/`audit`, clusters, diff visual,
  descarga JSON/CSV, gráfica de TPS/MSPT y auth Bearer obligatorio si `metrics.enabled`) + `/metrics`
  Prometheus y `/health`.
- `/rscan clusters [id]` · `/rscan heatmap [id]` · `/rscan history [n]` ·
  `/rscan diff [idA] [idB]` · `/rscan watch <status|on|off|now>` ·
  `/rscan status` · `/rscan cancel` · `/rscan export [json|csv]` · `/rscan reload`.

## Arquitectura Rust-first (75 % Rust / 25 % Java)

```
Paper / Folia (capa fina en Java — 6 archivos, ~25 % del código, folia-supported: true)
  AnvilEyePlugin  -> ciclo de vida onEnable/onDisable
  ScanCommand     -> parseo de comandos (online y offline) y tab-completion
  Config          -> lectura de config.yml -> TSV a Rust
  ScanSession     -> lectura en vivo de Bukkit (palette, ChunkSnapshot, entities, tileEntities(false))
  ScanManager     -> scheduler Paper/Folia (GlobalRegionScheduler), TPS sampler, dispatch offline, render
  NativeBridge    -> extracción del .so/.dll/.dylib y puente JNI
         |
         v  JNI (catch_unwind en cada punto de entrada)
libscancore (motor en Rust — 13 módulos, ~75 % del código, 100 % pure Rust: jni + flate2 + lz4_flex)
  native/src/anvil.rs     -> escáner offline paralelo (.mca/.mcc, Zlib/GZip/raw/LZ4, playerdata, audit, health, items)
  native/src/nbt.rs       -> parser binario NBT streaming sin DOM (palette 1.16+, shulkers/bundles, enchants, audit, bloat)
  native/src/web.rs       -> Panel Web interactivo HTML/Canvas + serializers JSON/CSV de la API
  native/src/metrics.rs   -> servidor HTTP embebido en Rust (/, /api/*, /metrics, /health, Bearer auth)
  native/src/model.rs     -> modelos y parser de configuración
  native/src/state.rs     -> sesiones activas, cierre offline y formateo de resúmenes
  native/src/scanner.rs   -> escaneo en vivo de bloques, tiles y scoring de lag
  native/src/analysis.rs  -> diffScans, clusters BFS 4-conexo, heatmap 2D
  native/src/history.rs   -> persistencia TSV en disco, recorte y búsqueda por prefijo
  native/src/exporter.rs  -> exportación directa a JSON (incl. containers y findings) y CSV
  native/src/watch.rs     -> evaluación de umbrales, picos por diff y cooldown
  native/src/webhook.rs   -> payload JSON y cliente HTTP/1.1 POST en Rust (std::net)
  native/src/lib.rs       -> fachada JNI (y `native/src/tests/` con 132 tests unitarios)
```

## Compilar y probar

Requisitos: Rust, JDK 21+ y Maven.

```bash
./scripts/build.sh
./scripts/test-server.sh
```

- `./scripts/build.sh` ejecuta **132 tests unitarios de Rust**, compila
  la librería nativa en release, ejecuta **35 tests Java (JUnit 5 + Mockito +
  smoke test JNI real)** (**167 tests en total**) y empaqueta `plugin/target/AnvilEye-1.0.0.jar`.
- `./scripts/test-server.sh` arranca Paper 1.21.11 con Java 21 y valida todos los
  comandos online/offline, shulker real 1.21, `playerdata/*.dat` + `usercache.json`,
  auditoría anti-ilegales, salud de chunks, webhooks HTTP, Prometheus `/metrics`,
  `/health` y la API completa del **Panel Web interactivo**.

## Resultado verificado

Prueba real en Paper 1.21.11 build 132, Java 21 y Linux x86_64:

| Prueba | Resultado |
|---|---|
| **`players netherite_ingot`** | **30 ítems en 2 contenedores de `OfflineSteve` (20 en shulker del EnderChest + 10 Inventory) en <1 ms** |
| **`items netherite_ingot all --players`** | **114 ítems en 4 contenedores (cofre+shulker, hopper, EnderChest, Inventory) en 1,089 chunks en 5 ms (~217,800 chunks/s)** |
| **`audit 2 --export`** | **3 hallazgos críticos (bedrock, Sharpness 10, totem ×2 en EnderChest) en 25 chunks + 1 jugador en <1 ms** |
| **`offline health 2 --bloat-kb 20`** | **3 hallazgos (0 corruptos, 1 bloat 34.4 KiB, 2 lag dormido) en 25 chunks en <1 ms** |
| **`offline blocks diamond_block all --world world,world_nether`** | **8 bloques en 2,178 chunks (8 regiones `.mca`) en 14 ms (~155,571 chunks/s)** |
| **Panel Web + API JSON (`/`, `/api/*`)** | HTML dashboard + `/api/overview`, `/api/history` (20 scans), `/api/scan/latest`, `.csv`, `/api/clusters/latest` validados |
| `watch now` + `clusters` + `heatmap` + `diff` | 2 webhooks HTTP 204, 2 clusters (`40.0` y `30.0`), heatmap 5×5, diff `+5 ZOMBIE / +1 HOPPER` |
| `blocks dirt 8` + `status` / `cancel` | Status 32/289 (11 %), cancelado en 64/289 (449 ms) |

Salida final: `OK: prueba de integración completada.`

## Configuración destacada (`config.yml`)

```yaml
metrics:
  enabled: false
  bind: "127.0.0.1"
  port: 9125
  path: "/metrics"
  web-enabled: true        # habilita el Panel Web interactivo en http://bind:port/
  auth-token: ""           # OBLIGATORIO si metrics.enabled=true; usa un token largo. Solo Bearer (?token= se rechaza)
offline:
  threads: 4
  max-radius: 512
  save-before-scan: false
health:
  bloat-kb: 256
  tile-bloat-kb: 64
  entity-threshold: 50
  tile-threshold: 32
  hopper-threshold: 16
  score-threshold: 50.0
audit:
  flag-spawn-eggs: true
  max-potion-amplifier: 4
  banned-items: [minecraft:bedrock, minecraft:command_block, minecraft:barrier, ...]
```

## CI multiplataforma y requisitos de sistema

`.github/workflows/ci.yml` compila `libscancore` en matriz para
`linux-x86_64` (Ubuntu 22.04 / glibc), `linux-aarch64`, `windows-x86_64`,
`macos-aarch64` y `macos-x86_64` (100 % pure Rust, sin dependencias C/OpenSSL
externas), verifica que los 5 binarios estén embebidos y ensambla el JAR
universal con su archivo `.sha256`.

- **Linux:** requiere glibc 2.35+ (Ubuntu 22.04+, Debian 12+, etc.; Alpine/musl no está soportado).
- **Autores:** Agustin & **Solpter Studio** (Modrinth).
- **Licencia:** MIT (`LICENSE`). Ver `THIRD_PARTY_LICENSES.md` para las licencias permisivas de los crates Rust enlazados estáticamente.

---

> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
