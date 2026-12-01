# Changelog

Todos los cambios notables de **AnvilEye** se documentan en este archivo.

## [1.0.0] - 2026-11-29

Primera versión estable lista para producción, con motor **Rust-first (~75 % Rust / ~25 % Java del código fuente)**, **JAR universal compatible con Paper 1.21.11 – 26.3+ y Folia** (Java 21 y Java 25), **167 tests automatizados** (132 Rust + 35 Java, incl. smoke JNI real y 45 tests de ataque web/HTTP) y auditoría QA adversarial sobre servidores Paper reales.

### Añadido
- **Compatibilidad universal Paper 1.21.11 – 26.3+ y Folia (`folia-supported: true`):**
  - Un único JAR en bytecode Java 21 probado en Paper 1.21.11 (Java 21), Paper 26.1.2, 26.2 y 26.3 (Java 25).
  - Soporte para el nuevo formato de `block_states.palette` de MC 26.3 (`TAG_LIST(TAG_STRING)` y listas heterogéneas `""`/`"id"`), `world/dimensions/minecraft/<dim>/` y `world/players/data/*.dat`.
  - Scheduler compatible con Folia (`GlobalRegionScheduler`) y modo offline 100 % en hilos Rust.
- **Escáner offline paralelo de regiones Anvil (`.mca` / `.mcc`) en Rust:**
  - Compresión **Zlib**, **GZip**, **sin comprimir** y **LZ4** (`LZ4Block` nativo de Paper 1.20.5+ y LZ4 Frame estándar, pure-Rust con `lz4_flex`).
  - Modos `/rscan offline blocks`, `entities`, `lag`, `items`, `players`, `health` y `audit`, con progreso en vivo (`/rscan status`) y cancelación inmediata (`/rscan cancel`).
- **Buscador offline de ítems, shulkers, bundles y jugadores (`/rscan items`, `/rscan players`):**
  - Inspecciona cofres, barrels, hoppers, shulkers anidadas (`minecraft:container` y legado), bundles (`minecraft:bundle_contents`), entidades (`chest_minecart`, `item_frame`, etc.) y `playerdata/*.dat` / `players/data/*.dat` (Inventory, EnderChest y equipment) con resolución de nombres vía `usercache.json` y filtro `--min N`.
- **Auditoría anti-ilegales (`/rscan audit`) y salud de chunks (`/rscan health`):**
  - Detecta ítems prohibidos configurables, spawn eggs, encantamientos imposibles o incompatibles (sin falsos positivos en libros encantados), stacks ilegales (incl. `*_spear` y `*_nautilus_armor`) y pociones modificadas.
  - Detecta archivos `.mca` truncados, chunks corruptos con coordenadas exactas, NBT bloat / posibles book-bans por tile entity y granjas dormidas.
- **Panel Web interactivo y Prometheus embebidos en Rust (`/rscan web`, `/rscan metrics`):**
  - **Dashboard rediseñado** (`native/src/dashboard.html`): workspace **map-first** con heatmap a sangre, pines de hallazgos/contenedores, filmstrip de escaneos, bottom sheet contextual, tablas densas, clusters BFS, diff visual y descarga JSON/CSV.
  - API JSON (`/api/overview`, `/api/history`, `/api/scan/<id>`, `/api/scan/<id>.csv`, `/api/clusters/<id>`, `/api/diff`), `/metrics` Prometheus y `/health`.
- **Endurecimiento de seguridad y estabilidad (QA Red-Team Rondas 1–3 + auditoría web ofensiva):**
  - **Auth fail-closed:** `/api/*` y `/metrics` exigen token aunque `auth-token` esté vacío; `/health` solo devuelve estado mínimo; `/` es shell estático.
  - **Solo Bearer:** se rechaza `?token=` (fuga en URL/historial/logs); se rechazan `Authorization` duplicados y credenciales query+header en conflicto.
  - **Anti-DNS-rebinding:** allowlist de `Host` (loopback + bind configurado) con `421`; parser estricto CRLF-only (sin LF-only/request smuggling).
  - **Anti-fuerza bruta:** 20 fallos de auth/min por IP → `429` + `Retry-After`; comparación en tiempo constante.
  - **CSP estricta:** `script-src 'self'` con JS externo (`/dashboard.js`), `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`; Prometheus escapa `\r`/`\t`.
  - Escape HTML `esc()` + cabeceras `CSP`, `X-Content-Type-Options: nosniff` y `X-Frame-Options: DENY` contra DOM XSS.
  - Concurrencia HTTP acotada anti-Slowloris (`MAX_CONCURRENT_HTTP = 16`, `503`), lectura completa de headers hasta `\r\n\r\n` (`16 KiB` máx → `431`, timeout → `408`, EOF incompleto → `400`), soporte `HEAD`, `Allow: GET, HEAD` en `405`.
  - Autenticación `metrics.auth-token` aplicada a `/api/*` y `/metrics` con comparación en tiempo constante (`ct_eq`), esquema `Bearer` case-insensitive. Solo `Authorization: Bearer`; se rechaza `?token=` y se falla cerrado si el token está vacío. El shell estático de `/` se sirve sin datos para permitir recarga (F5), con modal de token y `sessionStorage`.
  - Protección contra bombas de descompresión (`64 MiB` límite), tope `MAX_DEPTH = 96`, tope `MAX_PALETTE_ENTRIES = 4096` y neutralización de CSV Formula Injection.
  - Persistencia completa de `containers` y `findings` en `history/*.tsv` tras reinicios y apagado limpio sin `IllegalPluginAccessException`.
- **CI multiplataforma (`.github/workflows/ci.yml`):**
  - Compila `libscancore` para 5 plataformas (`linux-x86_64`, `linux-aarch64`, `windows-x86_64`, `macos-aarch64`, `macos-x86_64`), ensambla el JAR universal y publica automáticamente la GitHub Release al subir un tag `v*`.
