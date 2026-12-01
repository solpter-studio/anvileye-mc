<p align="center">
  <img src="assets/banner.png" alt="AnvilEye — Solpter Studio" width="100%">
</p>

<p align="center">
  <b>English</b> | <a href="README.es.md">Español</a>
</p>

# AnvilEye

**Offline Anvil (`.mca`), `playerdata`, Anti-Illegals, Chunk Health & Lag Scanner for Paper and Folia — powered by a native Rust engine (~75% Rust / ~25% Java of core source bytes; GitHub's overall language bar is ~68% Rust, ~22% Java, ~10% shell/HTML/JS tooling).**

> **v1.0.0** · **Universal JAR** (built by GitHub Actions) tested on **Paper 1.21.11 (Java 21)**, **Paper 26.1.2**, **Paper 26.2**, and **Paper 26.3 (Java 25)** + **Folia** (`folia-supported: true`). Local development builds are **Linux x86_64 only**; the universal 5-platform JAR is produced by CI.  
> Built by **Agustin & [Solpter Studio](https://modrinth.com/organization/solpter-studio)** · MIT License · **167 automated tests** (132 Rust + 35 Java including real JNI smoke tests and 45 web/HTTP attack tests).

---

## Key Features

- **Parallel Offline Anvil Scanner (`.mca` / `.mcc`):** scans unloaded worlds directly on Rust worker threads at **155k–217k chunks/s** with **zero main-thread lag** (Zlib, GZip, uncompressed & **LZ4** with XXHash32 verification).
- **Item, Shulker & `playerdata` Finder:** locates stashes across chests, barrels, hoppers, shulkers, bundles, item frames, mob inventories, offline `playerdata`, EnderChests & `RootVehicle`.
- **Anti-Illegals & Chunk Health Audits:** detects banned items, 32k/conflicting enchantments, illegal stacks, hacked potions, corrupt chunks, book-ban NBT bloat & dormant lag farms.
- **Live Lag Analysis & Embedded Web UI:** 4-connected BFS hotspot clusters, interactive 2D heatmaps, scan `diff`, periodic lag `watch` with webhooks, and Prometheus `/metrics`.

---

## 60-Second Quick Start

1. Drop `AnvilEye-1.0.0.jar` into your server's `plugins/` folder and restart.
2. Run your first offline audits — **zero main-thread lag**, even on unloaded chunks:

```text
/rscan audit all                     # Detect banned items, 32k enchants, illegal stacks & potions (world + playerdata)
/rscan items netherite_ingot all --players   # Find stashes inside chests, shulkers, bundles, EnderChests & RootVehicle
/rscan health all                    # Detect corrupt .mca chunks, book-ban NBT bloat & dormant lag farms
```

> **Tip:** Add `--save` on Paper to flush in-memory chunks and online players (`world.save()` + `Bukkit.savePlayers()`) right before scanning.

---

## Universal Compatibility

| Platform | Java | Storage / Anvil Formats Supported | Status |
|---|---|---|---|
| **Paper 1.21.11** (build 132) | Java 21+ | `region/`, `DIM-1/`, `DIM1/`, `playerdata/*.dat`, Zlib, GZip & **LZ4** | **Verified** |
| **Paper 26.1.2 / 26.2** | Java 25 | `dimensions/minecraft/<dim>/`, `players/data/*.dat`, Zlib & **LZ4** | **Verified** |
| **Paper 26.3** (build 270) | Java 25 | `TAG_STRING` & heterogeneous (`""`/`"id"`) palettes, DataVersion 5023 | **Verified** |
| **Folia 1.21.11 – 26.3+** | Java 21 / 25 | `GlobalRegionScheduler`, parallel offline `.mca`/`.dat`, Web UI & `/metrics` *(online/watch/`--save` disabled by design)* | **Supported** |

---

## Commands

### Offline Parallel Scans (Pure Rust Threads — Zero Tick Impact)
- `/rscan offline blocks <mat[,mat]> [all|radio] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--save] [--export]`
- `/rscan offline entities [all|radio] [--type <entity>] [--at x,z] [--save] [--export]`
- `/rscan offline lag [all|radio] [--at x,z] [--save] [--export]`
- `/rscan items <item[,item]> [all|radio] [--players] [--min N] [--save] [--export]` — searches inside chests, barrels, hoppers, shulkers, bundles, item frames, mob inventories, and (with `--players`) offline player inventories, EnderChests & `RootVehicle`.
- `/rscan players <item[,item]> [--min N] [--save] [--export]` — scans `playerdata/*.dat` / `players/data/*.dat` with `usercache.json` name resolution.
- `/rscan health [all|radio] [--bloat-kb N] [--save] [--export]` — flags corrupt `.mca`/`.mcc`/LZ4 chunks (XXHash32 verified), NBT bloat / book-ban containers, and dormant lag farms.
- `/rscan audit [all|radio] [--no-players] [--save] [--export]` — detects banned items, over-max or conflicting enchantments (incl. Mace `density`/`breach`), illegal stacks (totems, shulkers, spears, buckets, eggs), and hacked potion amplifiers.

### Online Scans, Analysis & Operations
- `/rscan blocks <mat[,mat]> [radio] [--offline] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]`
- `/rscan entities [radio] [--offline] [--type <entity>] [--export]`
- `/rscan lag [radio] [--offline] [--export]`
- `/rscan clusters [id]` — 4-connected BFS spatial hotspot clustering.
- `/rscan heatmap [id] [--world <w>]` — 2D clickable heatmap in-game (ASCII in console).
- `/rscan history [n]` & `/rscan diff [idA] [idB]` — compare two scans over time.
- `/rscan export [json|csv]` — write reports to `plugins/AnvilEye/exports/` (with CSV formula injection protection).
- `/rscan watch <status|on|off|now>` — periodic lag monitor with threshold/spike alerts & HTTP/HTTPS webhooks.
- `/rscan web` / `/rscan metrics` — embedded **Interactive Web Dashboard** + **Prometheus `/metrics`** + `/health`.
- `/rscan status`, `/rscan cancel`, `/rscan reload`.

---

## Embedded Web Dashboard & Prometheus (`/metrics`)

Enable `metrics.enabled: true` and set a strong `metrics.auth-token` in `plugins/AnvilEye/config.yml`.  
By default the HTTP server binds to **`127.0.0.1:9125`** (loopback only). Access it safely via SSH tunnel:

```bash
ssh -L 9125:127.0.0.1:9125 user@your-minecraft-server
# Then open http://127.0.0.1:9125/ in your browser and enter your auth-token
```

**Security model:** `/api/*` and `/metrics` fail closed if no token is configured; only `Authorization: Bearer` is accepted (`?token=` is rejected). `/` is a static shell, `/health` is a minimal public liveness check, `Host` is restricted to loopback/the configured bind (anti-DNS-rebinding), 20 failed auth attempts/min per IP return `429`, and the dashboard uses `script-src 'self'` with an external JS file.

Or behind a TLS reverse proxy (Caddy example):

```caddyfile
anvileye.example.com {
    reverse_proxy 127.0.0.1:9125
}
```

---

## Security & Transparency (Native Binaries)

Because AnvilEye embeds compiled Rust libraries (`libscancore.so`, `scancore.dll`, `libscancore.dylib`) inside the universal JAR, transparency is a first-class priority:

- **100% Open Source & Pure Rust:** zero `unsafe` blocks in AnvilEye, zero external C/OpenSSL libraries (only `jni`, `flate2` with pure-Rust `rust_backend`, and `lz4_flex`). See `THIRD_PARTY_LICENSES.md`.
- **Security policy:** see [SECURITY.md](SECURITY.md) for the threat model, supported versions and private vulnerability reporting.
- **Reproducible CI & SLSA Provenance:** `.github/workflows/ci.yml` compiles all 5 targets from source with `cargo --locked`, verifies Linux `glibc <= 2.35`, attaches `checksums.txt` (SHA-256 for the JAR and every native binary), and publishes **GitHub Artifact Attestations** (`actions/attest-build-provenance`).
- **Zero Telemetry & Safe Defaults:** `metrics.enabled: false` and `watch.enabled: false` by default; no outbound network connections unless you explicitly configure `watch.webhook-url`.
- **Build Locally in One Command:**
  ```bash
  ./scripts/build.sh
  ```

---

## Permissions

| Permission | Default | Description |
|---|---|---|
| `anvileye.use` | `op` | Base command, status, history, diff, clusters, heatmap, metrics/web |
| `anvileye.scan` | `op` | Run online & offline scans (`blocks`, `entities`, `lag`, `items`, `players`, `health`, `audit`) |
| `anvileye.export` | `op` | Export results to JSON / CSV |
| `anvileye.cancel` | `op` | Cancel active scans |
| `anvileye.alerts` | `op` | Receive clickable lag watch alerts in-game |
| `anvileye.admin` | `op` | Manage `watch` and `/rscan reload` |

---

## Architecture & System Requirements

```text
plugin/src/main/java/com/agustin/anvileye/   (6 thin Paper/Folia adapters ~25%)
native/src/                                  (13 pure-Rust core modules ~75%)
  anvil.rs, nbt.rs, scanner.rs, analysis.rs, state.rs,
  history.rs, exporter.rs, watch.rs, webhook.rs, metrics.rs, web.rs, model.rs, lib.rs
```

- **Platforms bundled in the release JAR:** `linux-x86_64`, `linux-aarch64`, `windows-x86_64`, `macos-aarch64`, `macos-x86_64` (built by GitHub Actions; a local `./scripts/build.sh` only produces `linux-x86_64`).
- **Linux requirement:** `glibc 2.35+` (Ubuntu 22.04+, Debian 12+, etc.; Alpine/musl containers are not supported).
- **Authors:** Agustin & **Solpter Studio** (Modrinth).
- **License:** MIT (`LICENSE`). Third-party crate licenses in `THIRD_PARTY_LICENSES.md`.

---

> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
