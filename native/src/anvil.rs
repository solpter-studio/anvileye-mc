use crate::model::{
    finite_or_zero, AuditSummary, ChunkRecord, ContainerHit, EngineConfig, HealthFinding,
    HealthSummary, NearestBlock, ScanRecord,
};
use crate::nbt;
use flate2::read::{GzDecoder, ZlibDecoder};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const SECTOR_BYTES: usize = 4096;
const HEADER_BYTES: usize = 8192;
const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_REGION_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REGION_COORD: i32 = 1_000_000;

fn read_region_file_bounded(path: &Path) -> Option<Result<Vec<u8>, String>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_REGION_FILE_BYTES {
        return Some(Err(format!(
            "archivo .mca excede límite ({} MiB)",
            meta.len() / (1024 * 1024)
        )));
    }
    Some(fs::read(path).map_err(|e| format!("no se pudo leer .mca: {e}")))
}

#[derive(Clone, Debug)]
pub struct OfflineRequest {
    pub mode: String,
    pub targets: Vec<String>,
    pub target_label: String,
    pub entity_filter: Option<String>,
    pub radius: i32,
    pub center_cx: i32,
    pub center_cz: i32,
    pub origin_x: f64,
    pub origin_y: f64,
    pub origin_z: f64,
    pub y_min: i32,
    pub y_max: i32,
    pub min_count: i64,
    pub bloat_kb_override: Option<u64>,
    pub include_players: bool,
    pub server_dir: Option<PathBuf>,
    pub auto_export: bool,
    pub worlds: Vec<(String, PathBuf)>,
}

impl OfflineRequest {
    pub fn parse_tsv(tsv: &str) -> Result<Self, String> {
        let mut mode = String::new();
        let mut targets = Vec::new();
        let mut target_label = String::new();
        let mut entity_filter: Option<String> = None;
        let mut radius: i32 = -1;
        let mut center_cx: i32 = 0;
        let mut center_cz: i32 = 0;
        let mut origin_x: f64 = 0.0;
        let mut origin_y: f64 = 64.0;
        let mut origin_z: f64 = 0.0;
        let mut y_min: i32 = -64;
        let mut y_max: i32 = 320;
        let mut min_count: i64 = 1;
        let mut bloat_kb_override: Option<u64> = None;
        let mut include_players = false;
        let mut server_dir: Option<PathBuf> = None;
        let mut auto_export = false;
        let mut worlds = Vec::new();

        for line in tsv.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let p: Vec<&str> = line.split('\t').collect();
            match p[0] {
                "mode" if p.len() >= 2 => mode = p[1].trim().to_ascii_lowercase(),
                "targets" if p.len() >= 2 => {
                    for raw in p[1].split(',') {
                        let t = raw.trim();
                        if !t.is_empty() {
                            let norm = nbt::normalize_block_id(t);
                            if !targets.contains(&norm) {
                                targets.push(norm);
                            }
                        }
                    }
                }
                "target_label" if p.len() >= 2 => target_label = p[1].trim().to_string(),
                "entity_filter" if p.len() >= 2 => {
                    let f = p[1].trim();
                    if !f.is_empty() {
                        entity_filter = Some(nbt::normalize_entity_id(f));
                    }
                }
                "radius" if p.len() >= 2 => {
                    radius = p[1]
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("radio offline inválido: {}", p[1]))?;
                }
                "center" if p.len() >= 3 => {
                    center_cx = p[1]
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("center X inválido: {}", p[1]))?;
                    center_cz = p[2]
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("center Z inválido: {}", p[2]))?;
                }
                "origin" if p.len() >= 4 => {
                    origin_x = finite_or_zero(p[1].trim().parse::<f64>().unwrap_or(0.0));
                    origin_y = finite_or_zero(p[2].trim().parse::<f64>().unwrap_or(64.0));
                    origin_z = finite_or_zero(p[3].trim().parse::<f64>().unwrap_or(0.0));
                }
                "y_range" if p.len() >= 3 => {
                    y_min = p[1]
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("y_min inválido: {}", p[1]))?;
                    y_max = p[2]
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("y_max inválido: {}", p[2]))?;
                }
                "min_count" if p.len() >= 2 => {
                    min_count = p[1]
                        .trim()
                        .parse::<i64>()
                        .map_err(|_| format!("min_count inválido: {}", p[1]))?
                        .max(1);
                }
                "bloat_kb" if p.len() >= 2 => {
                    let kb = p[1]
                        .trim()
                        .parse::<u64>()
                        .map_err(|_| format!("bloat_kb inválido: {}", p[1]))?;
                    bloat_kb_override = Some(kb.max(1));
                }
                "include_players" if p.len() >= 2 => include_players = p[1].trim() == "true",
                "server_dir" if p.len() >= 2 => {
                    let s = p[1].trim();
                    if !s.is_empty() {
                        server_dir = Some(PathBuf::from(s));
                    }
                }
                "auto_export" if p.len() >= 2 => auto_export = p[1].trim() == "true",
                "world" if p.len() >= 3 => {
                    let name = p[1].trim().to_string();
                    let path = PathBuf::from(p[2].trim());
                    if !name.is_empty() && !p[2].trim().is_empty() {
                        worlds.push((name, path));
                    }
                }
                _ => {}
            }
        }

        if !matches!(
            mode.as_str(),
            "blocks" | "entities" | "lag" | "items" | "health" | "players" | "audit"
        ) {
            return Err(format!("modo offline inválido: {mode}"));
        }
        if matches!(mode.as_str(), "blocks" | "items" | "players") && targets.is_empty() {
            return Err(format!(
                "el escaneo offline de {mode} requiere al menos un objetivo"
            ));
        }
        if worlds.is_empty() {
            return Err("el escaneo offline requiere al menos un mundo".to_string());
        }
        if y_min > y_max {
            std::mem::swap(&mut y_min, &mut y_max);
        }
        if target_label.is_empty() {
            target_label = match mode.as_str() {
                "blocks" | "items" | "players" => targets.join(","),
                "entities" => entity_filter
                    .clone()
                    .unwrap_or_else(|| "all".to_string()),
                "health" => "health".to_string(),
                "audit" => "audit".to_string(),
                _ => "lag".to_string(),
            };
        }

        Ok(Self {
            mode,
            targets,
            target_label,
            entity_filter,
            radius,
            center_cx,
            center_cz,
            origin_x,
            origin_y,
            origin_z,
            y_min,
            y_max,
            min_count,
            bloat_kb_override,
            include_players,
            server_dir,
            auto_export,
            worlds,
        })
    }
}

pub struct OfflineOutcome {
    pub record: ScanRecord,
    pub regions_total: usize,
    pub regions_done: usize,
    pub corrupt_chunks: i32,
    pub corrupt_players: i32,
    pub threads_used: usize,
    pub cancelled: bool,
    pub auto_export: bool,
    pub min_count: i64,
    pub players_scanned: i32,
    pub health_summary: Option<HealthSummary>,
    pub audit_summary: Option<AuditSummary>,
}

pub struct OfflineProgress {
    pub mode: String,
    pub regions_total: AtomicUsize,
    pub regions_done: AtomicUsize,
    pub players_total: AtomicUsize,
    pub players_done: AtomicUsize,
    pub chunks_scanned: AtomicI32,
    pub corrupt_chunks: AtomicI32,
    pub cancel: AtomicBool,
    pub start: Instant,
}

static OFFLINE_ACTIVE: OnceLock<Mutex<Option<Arc<OfflineProgress>>>> = OnceLock::new();

fn active_slot() -> &'static Mutex<Option<Arc<OfflineProgress>>> {
    OFFLINE_ACTIVE.get_or_init(|| Mutex::new(None))
}

struct ActiveGuard;

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = active_slot().lock() {
            *guard = None;
        }
    }
}

pub fn progress_text() -> Option<String> {
    let handle = active_slot().lock().ok()?.clone()?;
    let secs = handle.start.elapsed().as_secs_f64();
    if handle.mode == "players" {
        let pdone = handle.players_done.load(Ordering::Relaxed);
        let ptotal = handle.players_total.load(Ordering::Relaxed);
        let pct = if ptotal == 0 { 0 } else { (pdone * 100) / ptotal };
        return Some(format!(
            "Escaneando offline players: {pdone}/{ptotal} jugadores ({pct}%) · {secs:.1}s"
        ));
    }
    let done = handle.regions_done.load(Ordering::Relaxed);
    let total = handle.regions_total.load(Ordering::Relaxed);
    let chunks = handle.chunks_scanned.load(Ordering::Relaxed);
    let pct = if total == 0 {
        0
    } else {
        (done * 100) / total
    };
    Some(format!(
        "Escaneando offline {}: {}/{} regiones ({}%) · {} chunks · {:.1}s",
        handle.mode, done, total, pct, chunks, secs
    ))
}

pub fn cancel_active() -> bool {
    if let Ok(guard) = active_slot().lock() {
        if let Some(handle) = guard.as_ref() {
            handle.cancel.store(true, Ordering::Relaxed);
            return true;
        }
    }
    false
}

/// Resuelve la carpeta de dimensión compatible con MC 1.21.x (`region/`, `DIM-1/`, `DIM1/`)
/// y MC 26.1+ / 26.3+ (`dimensions/minecraft/<dim>/region/`).
pub fn resolve_dim_dir(world_dir: &Path) -> PathBuf {
    if world_dir.join("region").is_dir() {
        return world_dir.to_path_buf();
    }
    for dim in ["overworld", "the_nether", "the_end"] {
        let dim_26 = world_dir.join("dimensions").join("minecraft").join(dim);
        if dim_26.join("region").is_dir() {
            return dim_26;
        }
    }
    let dim_nether = world_dir.join("DIM-1");
    if dim_nether.join("region").is_dir() {
        return dim_nether;
    }
    let dim_end = world_dir.join("DIM1");
    if dim_end.join("region").is_dir() {
        return dim_end;
    }
    world_dir.to_path_buf()
}

pub fn parse_region_filename(name: &str) -> Option<(i32, i32)> {
    let mut parts = name.split('.');
    if parts.next()? != "r" {
        return None;
    }
    let rx: i32 = parts.next()?.parse().ok()?;
    let rz: i32 = parts.next()?.parse().ok()?;
    if parts.next()? != "mca" || parts.next().is_some() {
        return None;
    }
    if rx.unsigned_abs() > MAX_REGION_COORD as u32 || rz.unsigned_abs() > MAX_REGION_COORD as u32 {
        return None;
    }
    Some((rx, rz))
}

pub fn region_intersects_radius(
    rx: i32,
    rz: i32,
    center_cx: i32,
    center_cz: i32,
    radius: i32,
) -> bool {
    if radius < 0 {
        return true;
    }
    let r_min_x = (rx as i64) * 32;
    let r_max_x = r_min_x + 31;
    let r_min_z = (rz as i64) * 32;
    let r_max_z = r_min_z + 31;

    let q_min_x = (center_cx as i64) - (radius as i64);
    let q_max_x = (center_cx as i64) + (radius as i64);
    let q_min_z = (center_cz as i64) - (radius as i64);
    let q_max_z = (center_cz as i64) + (radius as i64);

    r_min_x <= q_max_x && r_max_x >= q_min_x && r_min_z <= q_max_z && r_max_z >= q_min_z
}

fn chunk_in_radius(cx: i32, cz: i32, center_cx: i32, center_cz: i32, radius: i32) -> bool {
    if radius < 0 {
        return true;
    }
    let dx = ((cx as i64) - (center_cx as i64)).abs();
    let dz = ((cz as i64) - (center_cz as i64)).abs();
    dx <= radius as i64 && dz <= radius as i64
}

#[derive(Clone)]
struct RegionJob {
    world: String,
    dim_dir: PathBuf,
    rx: i32,
    rz: i32,
}

#[derive(Default)]
struct WorkerAcc {
    chunks_scanned: i32,
    palette_skipped: i32,
    empty_sections_skipped: i64,
    corrupt_chunks: i32,
    total_blocks: i64,
    nearest: Option<NearestBlock>,
    entity_totals: BTreeMap<String, i64>,
    tile_totals: BTreeMap<String, i64>,
    chunks: BTreeMap<(String, i32, i32), ChunkRecord>,
    containers: Vec<ContainerHit>,
    findings: Vec<HealthFinding>,
    health: HealthSummary,
    audit: AuditSummary,
    players_scanned: i32,
    corrupt_players: i32,
}

impl WorkerAcc {
    fn update_nearest(&mut self, cand: NearestBlock) {
        let better = match &self.nearest {
            None => true,
            Some(cur) => {
                cand.distance < cur.distance
                    || ((cand.distance - cur.distance).abs() < 1e-12
                        && (&cand.world, cand.x, cand.y, cand.z)
                            < (&cur.world, cur.x, cur.y, cur.z))
            }
        };
        if better {
            self.nearest = Some(cand);
        }
    }

    fn update_max_chunk_nbt(&mut self, bytes: u64, world: &str, cx: i32, cz: i32) {
        let better = bytes > self.health.max_chunk_nbt_bytes
            || (bytes == self.health.max_chunk_nbt_bytes
                && bytes > 0
                && (world, cx, cz)
                    < (
                        self.health.max_chunk_world.as_str(),
                        self.health.max_chunk_x,
                        self.health.max_chunk_z,
                    ));
        if better {
            self.health.max_chunk_nbt_bytes = bytes;
            self.health.max_chunk_world = world.to_string();
            self.health.max_chunk_x = cx;
            self.health.max_chunk_z = cz;
        }
    }

    fn merge(&mut self, other: WorkerAcc) {
        self.chunks_scanned += other.chunks_scanned;
        self.palette_skipped += other.palette_skipped;
        self.empty_sections_skipped += other.empty_sections_skipped;
        self.corrupt_chunks += other.corrupt_chunks;
        self.total_blocks = self.total_blocks.saturating_add(other.total_blocks);
        if let Some(n) = other.nearest {
            self.update_nearest(n);
        }
        for (k, v) in other.entity_totals {
            *self.entity_totals.entry(k).or_insert(0) += v;
        }
        for (k, v) in other.tile_totals {
            *self.tile_totals.entry(k).or_insert(0) += v;
        }
        for (k, v) in other.chunks {
            self.chunks
                .entry(k)
                .and_modify(|e| {
                    e.count = e.count.saturating_add(v.count);
                    e.score = finite_or_zero(e.score + v.score);
                    e.entities = e.entities.saturating_add(v.entities);
                    e.tiles = e.tiles.saturating_add(v.tiles);
                    e.hoppers = e.hoppers.saturating_add(v.hoppers);
                    e.spawners = e.spawners.saturating_add(v.spawners);
                })
                .or_insert(v);
        }
        self.containers.extend(other.containers);
        self.findings.extend(other.findings);
        self.health.total_nbt_bytes = self
            .health
            .total_nbt_bytes
            .saturating_add(other.health.total_nbt_bytes);
        if other.health.max_chunk_nbt_bytes > 0 {
            self.update_max_chunk_nbt(
                other.health.max_chunk_nbt_bytes,
                &other.health.max_chunk_world,
                other.health.max_chunk_x,
                other.health.max_chunk_z,
            );
        }
        self.health.corrupt_count += other.health.corrupt_count;
        self.health.bloat_count += other.health.bloat_count;
        self.health.dormant_lag_count += other.health.dormant_lag_count;
        self.health.critical_count += other.health.critical_count;
        self.health.warn_count += other.health.warn_count;
        self.audit.banned_count += other.audit.banned_count;
        self.audit.enchant_count += other.audit.enchant_count;
        self.audit.stack_count += other.audit.stack_count;
        self.audit.potion_count += other.audit.potion_count;
        self.audit.critical_count += other.audit.critical_count;
        self.audit.warn_count += other.audit.warn_count;
        self.audit.players_scanned += other.audit.players_scanned;
        self.players_scanned += other.players_scanned;
        self.corrupt_players += other.corrupt_players;
    }
}

/// Ejecuta un escaneo offline paralelo sobre archivos Anvil `.mca` y `playerdata/*.dat`.
pub fn run_offline_scan(
    req: &OfflineRequest,
    cfg: &EngineConfig,
    scan_id: String,
) -> Result<OfflineOutcome, String> {
    let start = Instant::now();
    let progress = Arc::new(OfflineProgress {
        mode: req.mode.clone(),
        regions_total: AtomicUsize::new(0),
        regions_done: AtomicUsize::new(0),
        players_total: AtomicUsize::new(0),
        players_done: AtomicUsize::new(0),
        chunks_scanned: AtomicI32::new(0),
        corrupt_chunks: AtomicI32::new(0),
        cancel: AtomicBool::new(false),
        start,
    });

    // Adquirir OFFLINE_ACTIVE antes del descubrimiento en disco evita carreras y permite cancelar.
    {
        let mut slot = active_slot()
            .lock()
            .map_err(|_| "lock offline envenenado".to_string())?;
        if slot.is_some() {
            return Err("Ya hay un escaneo offline en curso.".to_string());
        }
        *slot = Some(Arc::clone(&progress));
    }
    let _guard = ActiveGuard;

    let jobs = if req.mode == "players" || progress.cancel.load(Ordering::Relaxed) {
        Vec::new()
    } else {
        discover_region_jobs(req)?
    };
    progress.regions_total.store(jobs.len(), Ordering::Relaxed);

    let scan_players = req.mode == "players"
        || (req.mode == "items" && req.include_players)
        || (req.mode == "audit" && req.include_players);
    let player_files = if scan_players && !progress.cancel.load(Ordering::Relaxed) {
        discover_player_files(req)
    } else {
        Vec::new()
    };
    progress
        .players_total
        .store(player_files.len(), Ordering::Relaxed);
    let usercache = if !player_files.is_empty() && !progress.cancel.load(Ordering::Relaxed) {
        load_usercache(req)
    } else {
        BTreeMap::new()
    };

    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let work_count = jobs.len().max(player_files.len()).max(1);
    let threads_used = cfg.offline_threads.clamp(1, hw.max(1)).min(work_count);

    let next_job = AtomicUsize::new(0);
    let next_player = AtomicUsize::new(0);
    let merged = Mutex::new(WorkerAcc::default());

    std::thread::scope(|scope| {
        for _ in 0..threads_used {
            let jobs_ref = &jobs;
            let players_ref = &player_files;
            let cache_ref = &usercache;
            let next_ref = &next_job;
            let next_p_ref = &next_player;
            let prog_ref = &progress;
            let merged_ref = &merged;
            scope.spawn(move || {
                let mut local = WorkerAcc::default();
                loop {
                    if prog_ref.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= jobs_ref.len() {
                        break;
                    }
                    process_region(&jobs_ref[idx], req, cfg, prog_ref, &mut local);
                    prog_ref.regions_done.fetch_add(1, Ordering::Relaxed);
                }
                loop {
                    if prog_ref.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let pidx = next_p_ref.fetch_add(1, Ordering::Relaxed);
                    if pidx >= players_ref.len() {
                        break;
                    }
                    process_player_file(&players_ref[pidx], cache_ref, req, cfg, &mut local);
                    prog_ref.players_done.fetch_add(1, Ordering::Relaxed);
                }
                if let Ok(mut total) = merged_ref.lock() {
                    total.merge(local);
                }
            });
        }
    });

    let mut acc = merged
        .into_inner()
        .map_err(|_| "error al consolidar resultados offline".to_string())?;
    let duration_ms = start.elapsed().as_millis() as i64;
    let cancelled = progress.cancel.load(Ordering::Relaxed);
    let regions_done = progress.regions_done.load(Ordering::Relaxed);

    acc.containers.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(b.nested_count.cmp(&a.nested_count))
            .then(a.world.cmp(&b.world))
            .then(a.kind.cmp(&b.kind))
            .then(a.x.cmp(&b.x))
            .then(a.y.cmp(&b.y))
            .then(a.z.cmp(&b.z))
    });
    acc.findings.sort_by(|a, b| {
        let sa = if a.severity == "CRITICAL" { 0u8 } else { 1u8 };
        let sb = if b.severity == "CRITICAL" { 0u8 } else { 1u8 };
        sa.cmp(&sb)
            .then(
                b.risk_score
                    .partial_cmp(&a.risk_score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(a.world.cmp(&b.world))
            .then(a.cx.cmp(&b.cx))
            .then(a.cz.cmp(&b.cz))
            .then(a.category.cmp(&b.category))
            .then(a.detail.cmp(&b.detail))
    });

    let total_entities: i64 = acc.entity_totals.values().sum();
    let result_total = match req.mode.as_str() {
        "blocks" | "items" | "players" => acc.total_blocks,
        "health" | "audit" => acc.findings.len() as i64,
        _ => total_entities,
    };

    let health_summary = if req.mode == "health" {
        Some(acc.health)
    } else {
        None
    };
    let audit_summary = if req.mode == "audit" {
        let mut s = acc.audit;
        s.players_scanned = acc.players_scanned;
        Some(s)
    } else {
        None
    };

    let worlds: Vec<String> = req.worlds.iter().map(|(name, _)| name.clone()).collect();
    let record = ScanRecord {
        scan_id,
        scan_type: req.mode.clone(),
        target_label: req.target_label.clone(),
        timestamp_ms: crate::model::now_millis(),
        worlds,
        radius: req.radius.max(0),
        chunks_scanned: acc.chunks_scanned,
        chunks_skipped: acc.corrupt_chunks,
        palette_skipped: acc.palette_skipped,
        empty_sections_skipped: acc.empty_sections_skipped,
        duration_ms,
        total: result_total,
        nearest: acc.nearest,
        entity_totals: acc.entity_totals,
        tile_totals: acc.tile_totals,
        chunks: acc.chunks.into_values().collect(),
        containers: acc.containers,
        findings: acc.findings,
    };

    Ok(OfflineOutcome {
        record,
        regions_total: jobs.len(),
        regions_done,
        corrupt_chunks: acc.corrupt_chunks,
        corrupt_players: acc.corrupt_players,
        threads_used,
        cancelled,
        auto_export: req.auto_export,
        min_count: req.min_count,
        players_scanned: acc.players_scanned,
        health_summary,
        audit_summary,
    })
}

fn discover_region_jobs(req: &OfflineRequest) -> Result<Vec<RegionJob>, String> {
    let mut jobs = Vec::new();
    for (world_name, world_path) in &req.worlds {
        let dim_dir = resolve_dim_dir(world_path);
        let mut coords: BTreeSet<(i32, i32)> = BTreeSet::new();
        collect_mca_coords(&dim_dir.join("region"), req, &mut coords);
        if req.mode != "blocks" {
            collect_mca_coords(&dim_dir.join("entities"), req, &mut coords);
        }
        for (rx, rz) in coords {
            jobs.push(RegionJob {
                world: world_name.clone(),
                dim_dir: dim_dir.clone(),
                rx,
                rz,
            });
        }
    }
    Ok(jobs)
}

fn collect_mca_coords(dir: &Path, req: &OfflineRequest, out: &mut BTreeSet<(i32, i32)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name) = fname.to_str() else {
            continue;
        };
        let Some((rx, rz)) = parse_region_filename(name) else {
            continue;
        };
        if region_intersects_radius(rx, rz, req.center_cx, req.center_cz, req.radius) {
            out.insert((rx, rz));
        }
    }
}

fn process_region(
    job: &RegionJob,
    req: &OfflineRequest,
    cfg: &EngineConfig,
    prog: &OfflineProgress,
    acc: &mut WorkerAcc,
) {
    let region_dir = job.dim_dir.join("region");
    let region_file = region_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));

    match req.mode.as_str() {
        "blocks" => {
            process_region_blocks(job, &region_dir, &region_file, req, prog, acc);
            return;
        }
        "items" => {
            process_region_items(job, &region_dir, &region_file, req, prog, acc);
            return;
        }
        "health" => {
            process_region_health(job, &region_dir, &region_file, req, cfg, prog, acc);
            return;
        }
        "audit" => {
            process_region_audit(job, &region_dir, &region_file, req, cfg, prog, acc);
            return;
        }
        _ => {}
    }

    let mut region_chunks: BTreeMap<(i32, i32), ChunkRecord> = BTreeMap::new();

    if let Some(res) = read_region_file_bounded(&region_file) {
        match res {
            Ok(bytes) => {
                acc.corrupt_chunks += for_each_chunk(&bytes, &region_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                    let tiles = nbt::parse_chunk_block_entities(nbt_bytes)?;
                    for (k, v) in tiles.tile_totals {
                        *acc.tile_totals.entry(k).or_insert(0) += v;
                    }
                    let rec = region_chunks
                        .entry((cx, cz))
                        .or_insert_with(|| ChunkRecord {
                            world: job.world.clone(),
                            x: cx,
                            z: cz,
                            ..Default::default()
                        });
                    rec.tiles += tiles.tiles;
                    rec.hoppers += tiles.hoppers;
                    rec.spawners += tiles.spawners;
                    Ok(())
                });
            }
            Err(_) => acc.corrupt_chunks += 1,
        }
    }

    let entities_dir = job.dim_dir.join("entities");
    let entities_file = entities_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));
    if !prog.cancel.load(Ordering::Relaxed) {
        if let Some(res) = read_region_file_bounded(&entities_file) {
            match res {
                Ok(bytes) => {
                    let filter = req.entity_filter.as_deref();
                    acc.corrupt_chunks += for_each_chunk(&bytes, &entities_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                        let ents = nbt::parse_chunk_entities(nbt_bytes, filter)?;
                        for (k, v) in ents.entity_totals {
                            *acc.entity_totals.entry(k).or_insert(0) += v;
                        }
                        let rec = region_chunks
                            .entry((cx, cz))
                            .or_insert_with(|| ChunkRecord {
                                world: job.world.clone(),
                                x: cx,
                                z: cz,
                                ..Default::default()
                            });
                        rec.entities += ents.entities;
                        Ok(())
                    });
                }
                Err(_) => acc.corrupt_chunks += 1,
            }
        }
    }

    let unique = region_chunks.len() as i32;
    for ((cx, cz), mut rec) in region_chunks {
        rec.score = finite_or_zero(
            (rec.entities as f64) * cfg.entity_weight
                + (rec.tiles as f64) * cfg.tile_weight
                + (rec.hoppers as f64) * cfg.hopper_weight
                + (rec.spawners as f64) * cfg.spawner_weight,
        );
        acc.chunks.insert((job.world.clone(), cx, cz), rec);
    }
    acc.chunks_scanned += unique;
    prog.chunks_scanned.fetch_add(unique, Ordering::Relaxed);
}

fn process_region_blocks(
    job: &RegionJob,
    region_dir: &Path,
    region_file: &Path,
    req: &OfflineRequest,
    prog: &OfflineProgress,
    acc: &mut WorkerAcc,
) {
    let bytes = match read_region_file_bounded(region_file) {
        Some(Ok(b)) => b,
        Some(Err(_)) => {
            acc.corrupt_chunks += 1;
            return;
        }
        None => return,
    };
    acc.corrupt_chunks += for_each_chunk(&bytes, region_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
        let res = nbt::parse_chunk_blocks(
            nbt_bytes,
            &req.targets,
            cx,
            cz,
            req.y_min,
            req.y_max,
            req.origin_x,
            req.origin_y,
            req.origin_z,
        )?;
        acc.chunks_scanned += 1;
        prog.chunks_scanned.fetch_add(1, Ordering::Relaxed);
        acc.empty_sections_skipped += res.empty_sections_skipped;
        if !res.matched_any_palette {
            acc.palette_skipped += 1;
        }
        acc.total_blocks += res.count;
        if let Some((x, y, z, distance)) = res.nearest {
            acc.update_nearest(NearestBlock {
                world: job.world.clone(),
                x,
                y,
                z,
                distance,
            });
        }
        acc.chunks.insert(
            (job.world.clone(), cx, cz),
            ChunkRecord {
                world: job.world.clone(),
                x: cx,
                z: cz,
                count: res.count,
                ..Default::default()
            },
        );
        Ok(())
    });
}

fn process_region_items(
    job: &RegionJob,
    region_dir: &Path,
    region_file: &Path,
    req: &OfflineRequest,
    prog: &OfflineProgress,
    acc: &mut WorkerAcc,
) {
    let mut region_chunks: BTreeMap<(i32, i32), ChunkRecord> = BTreeMap::new();

    if let Some(res) = read_region_file_bounded(region_file) {
        match res {
            Ok(bytes) => {
                acc.corrupt_chunks += for_each_chunk(&bytes, region_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                    let hits = nbt::parse_chunk_block_entity_items(nbt_bytes, &req.targets, req.min_count)?;
                    let rec = region_chunks
                        .entry((cx, cz))
                        .or_insert_with(|| ChunkRecord {
                            world: job.world.clone(),
                            x: cx,
                            z: cz,
                            ..Default::default()
                        });
                    for h in hits {
                        rec.count = rec.count.saturating_add(h.count);
                        rec.tiles = rec.tiles.saturating_add(1);
                        acc.total_blocks = acc.total_blocks.saturating_add(h.count);
                        let dx = (h.x as f64) - req.origin_x;
                        let dy = (h.y as f64) - req.origin_y;
                        let dz = (h.z as f64) - req.origin_z;
                        acc.update_nearest(NearestBlock {
                            world: job.world.clone(),
                            x: h.x,
                            y: h.y,
                            z: h.z,
                            distance: (dx * dx + dy * dy + dz * dz).sqrt(),
                        });
                        acc.containers.push(ContainerHit {
                            world: job.world.clone(),
                            cx,
                            cz,
                            x: h.x,
                            y: h.y,
                            z: h.z,
                            kind: h.kind,
                            count: h.count,
                            nested_count: h.nested_count,
                        });
                    }
                    Ok(())
                });
            }
            Err(_) => acc.corrupt_chunks += 1,
        }
    }

    let entities_dir = job.dim_dir.join("entities");
    let entities_file = entities_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));
    if !prog.cancel.load(Ordering::Relaxed) {
        if let Some(res) = read_region_file_bounded(&entities_file) {
            match res {
                Ok(bytes) => {
                    acc.corrupt_chunks += for_each_chunk(&bytes, &entities_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                        let hits = nbt::parse_chunk_entity_items(nbt_bytes, &req.targets, req.min_count)?;
                        let rec = region_chunks
                            .entry((cx, cz))
                            .or_insert_with(|| ChunkRecord {
                                world: job.world.clone(),
                                x: cx,
                                z: cz,
                                ..Default::default()
                            });
                        for h in hits {
                            rec.count = rec.count.saturating_add(h.count);
                            rec.entities = rec.entities.saturating_add(1);
                            acc.total_blocks = acc.total_blocks.saturating_add(h.count);
                            let dx = (h.x as f64) - req.origin_x;
                            let dy = (h.y as f64) - req.origin_y;
                            let dz = (h.z as f64) - req.origin_z;
                            acc.update_nearest(NearestBlock {
                                world: job.world.clone(),
                                x: h.x,
                                y: h.y,
                                z: h.z,
                                distance: (dx * dx + dy * dy + dz * dz).sqrt(),
                            });
                            acc.containers.push(ContainerHit {
                                world: job.world.clone(),
                                cx,
                                cz,
                                x: h.x,
                                y: h.y,
                                z: h.z,
                                kind: h.kind,
                                count: h.count,
                                nested_count: h.nested_count,
                            });
                        }
                        Ok(())
                    });
                }
                Err(_) => acc.corrupt_chunks += 1,
            }
        }
    }

    let unique = region_chunks.len() as i32;
    for ((cx, cz), rec) in region_chunks {
        acc.chunks.insert((job.world.clone(), cx, cz), rec);
    }
    acc.chunks_scanned += unique;
    prog.chunks_scanned.fetch_add(unique, Ordering::Relaxed);
}

#[derive(Default)]
struct HealthChunkInfo {
    rec: ChunkRecord,
    nbt_bytes: u64,
    max_tile_bytes: u64,
    max_tile_info: Option<(String, i32, i32, i32)>,
}

fn process_region_health(
    job: &RegionJob,
    region_dir: &Path,
    region_file: &Path,
    req: &OfflineRequest,
    cfg: &EngineConfig,
    prog: &OfflineProgress,
    acc: &mut WorkerAcc,
) {
    let bloat_kb = req.bloat_kb_override.unwrap_or(cfg.health_bloat_kb).clamp(1, 65_536);
    let bloat_bytes = bloat_kb.saturating_mul(1024);
    let tile_bloat_bytes = cfg.health_tile_bloat_kb.clamp(1, 65_536).saturating_mul(1024);

    let mut per_chunk: BTreeMap<(i32, i32), HealthChunkInfo> = BTreeMap::new();
    let region_label = format!("region/r.{}.{}.mca", job.rx, job.rz);

    if let Some(res) = read_region_file_bounded(region_file) {
        match res {
            Ok(bytes) => {
                let errs = for_each_chunk_detailed(
                    &bytes,
                    region_dir,
                    job.rx,
                    job.rz,
                    req,
                    prog,
                    |cx, cz, nbt_bytes| {
                        let tiles = nbt::parse_chunk_block_entities(nbt_bytes)?;
                        for (k, v) in tiles.tile_totals {
                            *acc.tile_totals.entry(k).or_insert(0) += v;
                        }
                        let entry = per_chunk.entry((cx, cz)).or_insert_with(|| HealthChunkInfo {
                            rec: ChunkRecord {
                                world: job.world.clone(),
                                x: cx,
                                z: cz,
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                        entry.nbt_bytes = entry.nbt_bytes.saturating_add(nbt_bytes.len() as u64);
                        entry.rec.tiles += tiles.tiles;
                        entry.rec.hoppers += tiles.hoppers;
                        entry.rec.spawners += tiles.spawners;
                        if tiles.max_tile_bytes > entry.max_tile_bytes {
                            entry.max_tile_bytes = tiles.max_tile_bytes;
                            entry.max_tile_info = tiles.max_tile_info;
                        }
                        Ok(())
                    },
                );
                acc.corrupt_chunks += errs.len() as i32;
                for (cx, cz, reason) in errs {
                    let entry = per_chunk.entry((cx, cz)).or_insert_with(|| HealthChunkInfo {
                        rec: ChunkRecord {
                            world: job.world.clone(),
                            x: cx,
                            z: cz,
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    entry.rec.score += 1000.0;
                    acc.health.corrupt_count += 1;
                    acc.health.critical_count += 1;
                    acc.findings.push(HealthFinding {
                        severity: "CRITICAL".to_string(),
                        category: "corrupt".to_string(),
                        world: job.world.clone(),
                        cx,
                        cz,
                        x: None,
                        y: None,
                        z: None,
                        nbt_bytes: 0,
                        risk_score: 1000.0,
                        detail: format!("chunk corrupto ({region_label}: {reason})"),
                    });
                }
            }
            Err(reason) => {
                acc.corrupt_chunks += 1;
                acc.health.corrupt_count += 1;
                acc.health.critical_count += 1;
                acc.findings.push(HealthFinding {
                    severity: "CRITICAL".to_string(),
                    category: "corrupt".to_string(),
                    world: job.world.clone(),
                    cx: job.rx * 32,
                    cz: job.rz * 32,
                    x: None,
                    y: None,
                    z: None,
                    nbt_bytes: 0,
                    risk_score: 1000.0,
                    detail: format!("región ilegible ({region_label}: {reason})"),
                });
            }
        }
    }

    let entities_dir = job.dim_dir.join("entities");
    let entities_file = entities_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));
    let entities_label = format!("entities/r.{}.{}.mca", job.rx, job.rz);

    if !prog.cancel.load(Ordering::Relaxed) {
        if let Some(res) = read_region_file_bounded(&entities_file) {
            match res {
                Ok(bytes) => {
                    let errs = for_each_chunk_detailed(
                        &bytes,
                        &entities_dir,
                        job.rx,
                        job.rz,
                        req,
                        prog,
                        |cx, cz, nbt_bytes| {
                            let ents = nbt::parse_chunk_entities(nbt_bytes, None)?;
                            for (k, v) in ents.entity_totals {
                                *acc.entity_totals.entry(k).or_insert(0) += v;
                            }
                            let entry = per_chunk.entry((cx, cz)).or_insert_with(|| HealthChunkInfo {
                                rec: ChunkRecord {
                                    world: job.world.clone(),
                                    x: cx,
                                    z: cz,
                                    ..Default::default()
                                },
                                ..Default::default()
                            });
                            entry.nbt_bytes = entry.nbt_bytes.saturating_add(nbt_bytes.len() as u64);
                            entry.rec.entities += ents.entities;
                            Ok(())
                        },
                    );
                    acc.corrupt_chunks += errs.len() as i32;
                    for (cx, cz, reason) in errs {
                        let entry = per_chunk.entry((cx, cz)).or_insert_with(|| HealthChunkInfo {
                            rec: ChunkRecord {
                                world: job.world.clone(),
                                x: cx,
                                z: cz,
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                        entry.rec.score += 1000.0;
                        acc.health.corrupt_count += 1;
                        acc.health.critical_count += 1;
                        acc.findings.push(HealthFinding {
                            severity: "CRITICAL".to_string(),
                            category: "corrupt".to_string(),
                            world: job.world.clone(),
                            cx,
                            cz,
                            x: None,
                            y: None,
                            z: None,
                            nbt_bytes: 0,
                            risk_score: 1000.0,
                            detail: format!("entidades corruptas ({entities_label}: {reason})"),
                        });
                    }
                }
                Err(reason) => {
                    acc.corrupt_chunks += 1;
                    acc.health.corrupt_count += 1;
                    acc.health.critical_count += 1;
                    acc.findings.push(HealthFinding {
                        severity: "CRITICAL".to_string(),
                        category: "corrupt".to_string(),
                        world: job.world.clone(),
                        cx: job.rx * 32,
                        cz: job.rz * 32,
                        x: None,
                        y: None,
                        z: None,
                        nbt_bytes: 0,
                        risk_score: 1000.0,
                        detail: format!("región de entidades ilegible ({entities_label}: {reason})"),
                    });
                }
            }
        }
    }

    let unique = per_chunk.len() as i32;
    for ((cx, cz), mut info) in per_chunk {
        acc.health.total_nbt_bytes = acc.health.total_nbt_bytes.saturating_add(info.nbt_bytes);
        if info.nbt_bytes > 0 {
            acc.update_max_chunk_nbt(info.nbt_bytes, &job.world, cx, cz);
        }

        // 1) Bloat de un solo tile entity (book-ban / shulker-ban) o chunk NBT enorme
        if info.max_tile_bytes >= tile_bloat_bytes {
            let risk = 500.0 + (info.max_tile_bytes as f64) / 1024.0;
            info.rec.score += risk;
            acc.health.bloat_count += 1;
            acc.health.critical_count += 1;
            let (tx, ty, tz, detail) = match &info.max_tile_info {
                Some((kind, x, y, z)) => (
                    Some(*x),
                    Some(*y),
                    Some(*z),
                    format!(
                        "NBT tile {:.1} KiB en {} ({},{},{}) [posible book-ban]",
                        (info.max_tile_bytes as f64) / 1024.0,
                        kind,
                        x,
                        y,
                        z
                    ),
                ),
                None => (
                    None,
                    None,
                    None,
                    format!(
                        "NBT tile {:.1} KiB [posible book-ban]",
                        (info.max_tile_bytes as f64) / 1024.0
                    ),
                ),
            };
            acc.findings.push(HealthFinding {
                severity: "CRITICAL".to_string(),
                category: "bloat".to_string(),
                world: job.world.clone(),
                cx,
                cz,
                x: tx,
                y: ty,
                z: tz,
                nbt_bytes: info.max_tile_bytes,
                risk_score: risk,
                detail,
            });
        } else if info.nbt_bytes >= bloat_bytes {
            let critical = info.nbt_bytes >= bloat_bytes.saturating_mul(2);
            let risk = (if critical { 400.0 } else { 150.0 }) + (info.nbt_bytes as f64) / 1024.0;
            info.rec.score += risk;
            acc.health.bloat_count += 1;
            if critical {
                acc.health.critical_count += 1;
            } else {
                acc.health.warn_count += 1;
            }
            acc.findings.push(HealthFinding {
                severity: if critical { "CRITICAL" } else { "WARN" }.to_string(),
                category: "bloat".to_string(),
                world: job.world.clone(),
                cx,
                cz,
                x: None,
                y: None,
                z: None,
                nbt_bytes: info.nbt_bytes,
                risk_score: risk,
                detail: format!(
                    "NBT chunk {:.1} KiB (límite {} KiB)",
                    (info.nbt_bytes as f64) / 1024.0,
                    bloat_kb
                ),
            });
        }

        // 2) Granjas dormidas / acumulaciones de entidades o hoppers en chunks descargados
        let lag_score = finite_or_zero(
            (info.rec.entities as f64) * cfg.entity_weight
                + (info.rec.tiles as f64) * cfg.tile_weight
                + (info.rec.hoppers as f64) * cfg.hopper_weight
                + (info.rec.spawners as f64) * cfg.spawner_weight,
        );
        let is_lag_bomb = info.rec.entities >= cfg.health_entity_threshold
            || info.rec.tiles >= cfg.health_tile_threshold
            || info.rec.hoppers >= cfg.health_hopper_threshold
            || lag_score >= cfg.health_score_threshold;
        if is_lag_bomb {
            let critical = info.rec.entities >= cfg.health_entity_threshold.saturating_mul(2)
                || info.rec.tiles >= cfg.health_tile_threshold.saturating_mul(2)
                || info.rec.hoppers >= cfg.health_hopper_threshold.saturating_mul(2)
                || lag_score >= cfg.health_score_threshold * 2.0;
            let risk = lag_score.max(1.0);
            info.rec.score += risk;
            acc.health.dormant_lag_count += 1;
            if critical {
                acc.health.critical_count += 1;
            } else {
                acc.health.warn_count += 1;
            }
            acc.findings.push(HealthFinding {
                severity: if critical { "CRITICAL" } else { "WARN" }.to_string(),
                category: "dormant_lag".to_string(),
                world: job.world.clone(),
                cx,
                cz,
                x: None,
                y: None,
                z: None,
                nbt_bytes: info.nbt_bytes,
                risk_score: risk,
                detail: format!(
                    "lag dormido {:.1} (ent {}, tiles {}, hoppers {}, spawners {})",
                    lag_score,
                    info.rec.entities,
                    info.rec.tiles,
                    info.rec.hoppers,
                    info.rec.spawners
                ),
            });
        }

        acc.chunks.insert((job.world.clone(), cx, cz), info.rec);
    }
    acc.chunks_scanned += unique;
    prog.chunks_scanned.fetch_add(unique, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn for_each_chunk_detailed<F>(
    bytes: &[u8],
    dir: &Path,
    rx: i32,
    rz: i32,
    req: &OfflineRequest,
    prog: &OfflineProgress,
    mut handle: F,
) -> Vec<(i32, i32, String)>
where
    F: FnMut(i32, i32, &[u8]) -> Result<(), String>,
{
    let mut errors = Vec::new();
    if bytes.len() < HEADER_BYTES {
        prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
        errors.push((
            rx * 32,
            rz * 32,
            format!("archivo .mca truncado ({} bytes < {HEADER_BYTES})", bytes.len()),
        ));
        return errors;
    }
    let mut scratch = Vec::with_capacity(32 * 1024);

    for slot in 0..1024usize {
        if prog.cancel.load(Ordering::Relaxed) {
            return errors;
        }
        let off = slot * 4;
        let entry = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        let sector_offset = (entry >> 8) as usize;
        let sector_count = (entry & 0xff) as usize;
        if sector_offset == 0 || sector_count == 0 {
            continue;
        }

        let local_cx = (slot & 31) as i32;
        let local_cz = (slot >> 5) as i32;
        let cx = rx * 32 + local_cx;
        let cz = rz * 32 + local_cz;
        if !chunk_in_radius(cx, cz, req.center_cx, req.center_cz, req.radius) {
            continue;
        }

        scratch.clear();
        match decompress_chunk(bytes, dir, sector_offset, cx, cz, &mut scratch) {
            Ok(()) => {
                if let Err(reason) = handle(cx, cz, &scratch) {
                    prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
                    errors.push((cx, cz, reason));
                }
            }
            Err(reason) => {
                prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
                errors.push((cx, cz, reason));
            }
        }
    }
    errors
}

#[allow(clippy::too_many_arguments)]
fn for_each_chunk<F>(
    bytes: &[u8],
    dir: &Path,
    rx: i32,
    rz: i32,
    req: &OfflineRequest,
    prog: &OfflineProgress,
    mut handle: F,
) -> i32
where
    F: FnMut(i32, i32, &[u8]) -> Result<(), String>,
{
    if bytes.len() < HEADER_BYTES {
        prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
        return 1;
    }
    let mut scratch = Vec::with_capacity(32 * 1024);
    let mut corrupt = 0;

    for slot in 0..1024usize {
        if prog.cancel.load(Ordering::Relaxed) {
            return corrupt;
        }
        let off = slot * 4;
        let entry = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        let sector_offset = (entry >> 8) as usize;
        let sector_count = (entry & 0xff) as usize;
        if sector_offset == 0 || sector_count == 0 {
            continue;
        }

        let local_cx = (slot & 31) as i32;
        let local_cz = (slot >> 5) as i32;
        let cx = rx * 32 + local_cx;
        let cz = rz * 32 + local_cz;
        if !chunk_in_radius(cx, cz, req.center_cx, req.center_cz, req.radius) {
            continue;
        }

        scratch.clear();
        match decompress_chunk(bytes, dir, sector_offset, cx, cz, &mut scratch) {
            Ok(()) => {
                if handle(cx, cz, &scratch).is_err() {
                    corrupt += 1;
                    prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
                }
            }
            Err(_) => {
                corrupt += 1;
                prog.corrupt_chunks.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    corrupt
}

fn decompress_chunk(
    region_bytes: &[u8],
    dir: &Path,
    sector_offset: usize,
    cx: i32,
    cz: i32,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let byte_offset = sector_offset
        .checked_mul(SECTOR_BYTES)
        .ok_or_else(|| "overflow de sector".to_string())?;
    if byte_offset < HEADER_BYTES || byte_offset + 5 > region_bytes.len() {
        return Err("offset de chunk fuera de rango".to_string());
    }
    let declared_len = u32::from_be_bytes([
        region_bytes[byte_offset],
        region_bytes[byte_offset + 1],
        region_bytes[byte_offset + 2],
        region_bytes[byte_offset + 3],
    ]) as usize;
    let ctype = region_bytes[byte_offset + 4];

    // Bit 7 activo indica archivo externo c.<cx>.<cz>.mcc (chunks > 1 MiB).
    if (ctype & 0x80) != 0 {
        let ext_path = dir.join(format!("c.{cx}.{cz}.mcc"));
        let meta = fs::metadata(&ext_path).map_err(|e| format!("archivo .mcc faltante: {e}"))?;
        if meta.len() > MAX_DECOMPRESSED_BYTES as u64 {
            return Err("archivo .mcc excede el límite de seguridad".to_string());
        }
        let ext_bytes = fs::read(&ext_path).map_err(|e| format!("archivo .mcc ilegible: {e}"))?;
        return decompress_payload(ctype & 0x7f, &ext_bytes, out);
    }

    if declared_len < 1 {
        return Err("longitud de chunk inválida".to_string());
    }
    let payload_end = byte_offset
        .checked_add(4)
        .and_then(|v| v.checked_add(declared_len))
        .ok_or_else(|| "overflow longitud de chunk".to_string())?;
    if payload_end > region_bytes.len() {
        return Err("payload de chunk truncado".to_string());
    }
    let payload = &region_bytes[byte_offset + 5..payload_end];
    decompress_payload(ctype, payload, out)
}

fn decompress_payload(ctype: u8, payload: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    match ctype {
        1 => {
            let mut dec = GzDecoder::new(payload).take((MAX_DECOMPRESSED_BYTES as u64) + 1);
            dec.read_to_end(out)
                .map_err(|e| format!("gzip inválido: {e}"))?;
        }
        2 => {
            let mut dec = ZlibDecoder::new(payload).take((MAX_DECOMPRESSED_BYTES as u64) + 1);
            dec.read_to_end(out)
                .map_err(|e| format!("zlib inválido: {e}"))?;
        }
        3 => {
            if payload.len() > MAX_DECOMPRESSED_BYTES {
                return Err("chunk sin comprimir excede el límite".to_string());
            }
            out.extend_from_slice(payload);
        }
        4 => {
            decompress_lz4(payload, out)?;
        }
        other => return Err(format!("compresión no soportada: {other}")),
    }
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err("chunk descomprimido excede el límite de seguridad".to_string());
    }
    Ok(())
}

/// Descomprime payloads LZ4 de Minecraft 1.20.5+ (`ctype = 4`):
/// soporta tanto el formato nativo `LZ4Block` (lz4-java `LZ4BlockInputStream`)
/// XXHash32 estándar (semilla `0x9747b28c` usada por `net.jpountz.lz4.LZ4BlockOutputStream`).
pub fn xxhash32(data: &[u8], seed: u32) -> u32 {
    const P1: u32 = 0x9E37_79B1;
    const P2: u32 = 0x85EB_CA77;
    const P3: u32 = 0xC2B2_AE3D;
    const P4: u32 = 0x27D4_EB2F;
    const P5: u32 = 0x1656_67B1;

    let mut i = 0usize;
    let len = data.len();
    let mut h32: u32 = if len >= 16 {
        let mut v1 = seed.wrapping_add(P1).wrapping_add(P2);
        let mut v2 = seed.wrapping_add(P2);
        let mut v3 = seed;
        let mut v4 = seed.wrapping_sub(P1);
        while i + 16 <= len {
            let lane = |off: usize| -> u32 {
                u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
            };
            v1 = v1.wrapping_add(lane(i).wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
            v2 = v2.wrapping_add(lane(i + 4).wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
            v3 = v3.wrapping_add(lane(i + 8).wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
            v4 = v4.wrapping_add(lane(i + 12).wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
            i += 16;
        }
        v1.rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18))
    } else {
        seed.wrapping_add(P5)
    };

    h32 = h32.wrapping_add(len as u32);
    while i + 4 <= len {
        let k = u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        h32 = h32.wrapping_add(k.wrapping_mul(P3)).rotate_left(17).wrapping_mul(P4);
        i += 4;
    }
    while i < len {
        h32 = h32
            .wrapping_add((data[i] as u32).wrapping_mul(P5))
            .rotate_left(11)
            .wrapping_mul(P1);
        i += 1;
    }
    h32 ^= h32 >> 15;
    h32 = h32.wrapping_mul(P2);
    h32 ^= h32 >> 13;
    h32 = h32.wrapping_mul(P3);
    h32 ^ (h32 >> 16)
}

/// como LZ4 Frame estándar (`0x184D2204`).
pub fn decompress_lz4(payload: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    const LZ4_XXHASH_SEED: u32 = 0x9747_B28C;

    if payload.starts_with(b"LZ4Block") {
        let mut pos = 0usize;
        while pos < payload.len() {
            if pos + 21 > payload.len() {
                return Err("cabecera LZ4Block truncada".to_string());
            }
            if &payload[pos..pos + 8] != b"LZ4Block" {
                return Err("magic LZ4Block inválido".to_string());
            }
            let token = payload[pos + 8];
            let method = token & 0xF0;
            let comp_level = (token & 0x0F) as u32;
            let max_block_size = 1usize
                .checked_shl(comp_level.min(16) + 10)
                .unwrap_or(MAX_DECOMPRESSED_BYTES);
            let comp_len = u32::from_le_bytes([
                payload[pos + 9],
                payload[pos + 10],
                payload[pos + 11],
                payload[pos + 12],
            ]) as usize;
            let decomp_len = u32::from_le_bytes([
                payload[pos + 13],
                payload[pos + 14],
                payload[pos + 15],
                payload[pos + 16],
            ]) as usize;
            let stored_check = u32::from_le_bytes([
                payload[pos + 17],
                payload[pos + 18],
                payload[pos + 19],
                payload[pos + 20],
            ]);
            pos += 21;

            if decomp_len == 0 && comp_len == 0 {
                break;
            }
            if decomp_len > max_block_size || out.len().saturating_add(decomp_len) > MAX_DECOMPRESSED_BYTES {
                return Err("chunk LZ4 excede el límite de seguridad".to_string());
            }
            let end = pos
                .checked_add(comp_len)
                .ok_or_else(|| "overflow longitud LZ4Block".to_string())?;
            if end > payload.len() {
                return Err("bloque LZ4Block truncado".to_string());
            }
            let block = &payload[pos..end];
            pos = end;

            let start_off = out.len();
            match method {
                0x10 => {
                    if block.len() != decomp_len {
                        return Err("bloque LZ4Block raw con longitud inconsistente".to_string());
                    }
                    out.extend_from_slice(block);
                }
                0x20 => {
                    out.resize(start_off + decomp_len, 0);
                    let written = lz4_flex::block::decompress_into(block, &mut out[start_off..])
                        .map_err(|e| format!("bloque LZ4Block inválido: {e}"))?;
                    if written != decomp_len {
                        return Err("tamaño descomprimido LZ4Block inesperado".to_string());
                    }
                }
                other => return Err(format!("método LZ4Block desconocido: 0x{other:02x}")),
            }
            let expected_check = xxhash32(&out[start_off..], LZ4_XXHASH_SEED) & 0x0FFF_FFFF;
            if stored_check != expected_check {
                return Err(format!(
                    "checksum XXHash32 LZ4Block inválido (esperado 0x{expected_check:07x}, leído 0x{stored_check:07x})"
                ));
            }
        }
        return Ok(());
    }

    if payload.len() >= 4 && payload[0..4] == [0x04, 0x22, 0x4D, 0x18] {
        let mut dec = lz4_flex::frame::FrameDecoder::new(payload)
            .take((MAX_DECOMPRESSED_BYTES as u64) + 1);
        dec.read_to_end(out)
            .map_err(|e| format!("LZ4 frame inválido: {e}"))?;
        if out.len() > MAX_DECOMPRESSED_BYTES {
            return Err("chunk LZ4 excede el límite de seguridad".to_string());
        }
        return Ok(());
    }

    Err("formato LZ4 no reconocido".to_string())
}

// ============================================================================
// Escaneo offline de playerdata/*.dat (Inventory + EnderChest) y usercache.json
// ============================================================================

struct PlayerFileJob {
    uuid: String,
    path: PathBuf,
    default_world: String,
}

/// Descubre archivos de jugadores en MC 1.21.x (`<world>/playerdata/*.dat`)
/// y MC 26.1+ / 26.3+ (`<world_root>/players/data/*.dat`, subiendo desde `dimensions/<ns>/<dim>`).
fn discover_player_files(req: &OfflineRequest) -> Vec<PlayerFileJob> {
    let mut seen_dirs = BTreeSet::new();
    let mut seen_uuids = BTreeSet::new();
    let mut out = Vec::new();

    let server_canon = req
        .server_dir
        .as_ref()
        .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));

    let within_server = |dir: &Path| -> bool {
        match &server_canon {
            Some(root) => {
                let dc = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
                dc.starts_with(root)
            }
            None => true,
        }
    };

    for (world_name, world_path) in &req.worlds {
        let base_world = normalize_base_world(world_name);
        let mut candidate_dirs: Vec<PathBuf> = Vec::new();
        candidate_dirs.push(world_path.join("playerdata"));
        candidate_dirs.push(world_path.join("players").join("data"));
        // En Paper 26.1+, world.getWorldFolder() apunta a <world_root>/dimensions/<ns>/<dim>;
        // subimos hasta 4 niveles sin salir jamás de server_dir.
        let mut anc = world_path.parent();
        for _ in 0..4 {
            let Some(dir) = anc else { break };
            if !within_server(dir) {
                break;
            }
            candidate_dirs.push(dir.join("players").join("data"));
            candidate_dirs.push(dir.join("playerdata"));
            anc = dir.parent();
        }
        // En Paper 1.21.x, si se escanea solo world_nether/world_the_end, playerdata vive en <server_dir>/<base_world>/playerdata
        if let Some(sd) = &req.server_dir {
            candidate_dirs.push(sd.join(&base_world).join("playerdata"));
            candidate_dirs.push(sd.join(&base_world).join("players").join("data"));
        }

        for pdir in candidate_dirs {
            if !pdir.is_dir() {
                continue;
            }
            let canon = fs::canonicalize(&pdir).unwrap_or_else(|_| pdir.clone());
            if !seen_dirs.insert(canon) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&pdir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !name.ends_with(".dat") || name.ends_with("_old.dat") {
                    continue;
                }
                let uuid = name.trim_end_matches(".dat").to_ascii_lowercase();
                if uuid.is_empty() || !seen_uuids.insert(uuid.clone()) {
                    continue;
                }
                out.push(PlayerFileJob {
                    uuid,
                    path,
                    default_world: base_world.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.uuid.cmp(&b.uuid));
    out
}

fn normalize_base_world(name: &str) -> String {
    if let Some(base) = name.strip_suffix("_nether") {
        if !base.is_empty() {
            return base.to_string();
        }
    }
    if let Some(base) = name.strip_suffix("_the_end") {
        if !base.is_empty() {
            return base.to_string();
        }
    }
    name.to_string()
}

fn load_usercache(req: &OfflineRequest) -> BTreeMap<String, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let server_canon = req
        .server_dir
        .as_ref()
        .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
    if let Some(sd) = &req.server_dir {
        candidates.push(sd.join("usercache.json"));
    }
    for (_, wp) in &req.worlds {
        let mut anc = wp.parent();
        for _ in 0..5 {
            let Some(dir) = anc else { break };
            if let Some(root) = &server_canon {
                let dc = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
                if !dc.starts_with(root) {
                    break;
                }
            }
            candidates.push(dir.join("usercache.json"));
            anc = dir.parent();
        }
    }
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            let map = parse_usercache_json(&text);
            if !map.is_empty() {
                return map;
            }
        }
    }
    BTreeMap::new()
}

/// Parser JSON mínimo sin dependencias para `usercache.json` de Paper/Spigot.
/// Respeta comillas/escapes (incluyendo `{`, `}` dentro de strings y `\uXXXX`).
pub fn parse_usercache_json(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let start = i + 1;
            let mut depth = 1usize;
            let mut in_str = false;
            let mut esc = false;
            i += 1;
            while i < bytes.len() && depth > 0 {
                let b = bytes[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else if b == b'"' {
                    in_str = true;
                } else if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth -= 1;
                }
                i += 1;
            }
            let end = if depth == 0 { i - 1 } else { i };
            if let Ok(body) = std::str::from_utf8(&bytes[start..end]) {
                let name = extract_json_str(body, "name");
                let uuid = extract_json_str(body, "uuid");
                if let (Some(n), Some(u)) = (name, uuid) {
                    if !n.is_empty() && !u.is_empty() {
                        map.insert(u.to_ascii_lowercase(), n);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    map
}

fn extract_json_str(body: &str, key: &str) -> Option<String> {
    let mut chars = body.char_indices().peekable();
    let mut depth = 0usize;
    while let Some((_, ch)) = chars.next() {
        match ch {
            '{' | '[' => {
                depth += 1;
                continue;
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                continue;
            }
            '"' => {}
            _ => continue,
        }
        let k = parse_json_string_content(&mut chars)?;
        if depth > 0 {
            continue;
        }
        // Saltar espacios y comprobar ':'
        while let Some(&(_, ws)) = chars.peek() {
            if ws.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        if !matches!(chars.peek(), Some(&(_, ':'))) {
            continue;
        }
        chars.next(); // ':'
        while let Some(&(_, ws)) = chars.peek() {
            if ws.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        if matches!(chars.peek(), Some(&(_, '"'))) {
            chars.next(); // opening '"'
            let val = parse_json_string_content(&mut chars)?;
            if k == key {
                return Some(val);
            }
        }
    }
    None
}

fn parse_json_string_content(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Option<String> {
    let mut out = String::new();
    while let Some((_, ch)) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            hex.push(chars.next()?.1);
                        }
                        if let Ok(code) = u32::from_str_radix(&hex, 16) {
                            if let Some(c) = char::from_u32(code) {
                                out.push(c);
                            }
                        }
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn decompress_dat(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut out = Vec::new();
        let mut dec = GzDecoder::new(raw).take((MAX_DECOMPRESSED_BYTES as u64) + 1);
        dec.read_to_end(&mut out)
            .map_err(|e| format!("playerdata gzip inválido: {e}"))?;
        if out.len() > MAX_DECOMPRESSED_BYTES {
            return Err("playerdata excede límite".to_string());
        }
        Ok(out)
    } else {
        if raw.len() > MAX_DECOMPRESSED_BYTES {
            return Err("playerdata sin comprimir excede límite".to_string());
        }
        Ok(raw.to_vec())
    }
}

fn map_dimension_to_world(dim: &str, default_world: &str) -> String {
    match dim {
        "" | "minecraft:overworld" => default_world.to_string(),
        "minecraft:the_nether" => format!("{default_world}_nether"),
        "minecraft:the_end" => format!("{default_world}_the_end"),
        custom => custom.to_string(),
    }
}

fn process_player_file(
    job: &PlayerFileJob,
    usercache: &BTreeMap<String, String>,
    req: &OfflineRequest,
    cfg: &EngineConfig,
    acc: &mut WorkerAcc,
) {
    let Ok(meta) = fs::metadata(&job.path) else {
        return;
    };
    if meta.len() > MAX_DECOMPRESSED_BYTES as u64 {
        acc.corrupt_players += 1;
        return;
    }
    let Ok(raw) = fs::read(&job.path) else {
        return;
    };
    let Ok(nbt_bytes) = decompress_dat(&raw) else {
        acc.corrupt_players += 1;
        return;
    };
    let player_label = usercache
        .get(&job.uuid)
        .cloned()
        .unwrap_or_else(|| job.uuid.clone());

    if req.mode == "audit" {
        let rules = nbt::AuditRules {
            banned_items: &cfg.audit_banned_items,
            flag_spawn_eggs: cfg.audit_flag_spawn_eggs,
            max_potion_amplifier: cfg.audit_max_potion_amplifier,
        };
        let Ok(res) = nbt::parse_player_audit(&nbt_bytes, &player_label, &rules) else {
            acc.corrupt_players += 1;
            return;
        };
        acc.players_scanned += 1;
        let world = map_dimension_to_world(&res.dimension, &job.default_world);
        let cx = res.x.div_euclid(16);
        let cz = res.z.div_euclid(16);
        for issue in res.issues {
            record_audit_issue(&world, cx, cz, issue, acc);
        }
        return;
    }

    let Ok(res) = nbt::parse_player_items(&nbt_bytes, &req.targets) else {
        acc.corrupt_players += 1;
        return;
    };
    acc.players_scanned += 1;
    let world = map_dimension_to_world(&res.dimension, &job.default_world);
    let cx = res.x.div_euclid(16);
    let cz = res.z.div_euclid(16);

    for (slot_name, count, nested) in [
        ("Inventory", res.inv_count, res.inv_nested),
        ("EnderChest", res.ender_count, res.ender_nested),
    ] {
        if count >= req.min_count {
            acc.total_blocks = acc.total_blocks.saturating_add(count);
            let rec = acc
                .chunks
                .entry((world.clone(), cx, cz))
                .or_insert_with(|| ChunkRecord {
                    world: world.clone(),
                    x: cx,
                    z: cz,
                    ..Default::default()
                });
            rec.count = rec.count.saturating_add(count);
            let dx = (res.x as f64) - req.origin_x;
            let dy = (res.y as f64) - req.origin_y;
            let dz = (res.z as f64) - req.origin_z;
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() {
                acc.update_nearest(NearestBlock {
                    world: world.clone(),
                    x: res.x,
                    y: res.y,
                    z: res.z,
                    distance: d2.sqrt(),
                });
            }
            acc.containers.push(ContainerHit {
                world: world.clone(),
                cx,
                cz,
                x: res.x,
                y: res.y,
                z: res.z,
                kind: format!("PLAYER:{player_label}:{slot_name}"),
                count,
                nested_count: nested,
            });
        }
    }
}

fn process_region_audit(
    job: &RegionJob,
    region_dir: &Path,
    region_file: &Path,
    req: &OfflineRequest,
    cfg: &EngineConfig,
    prog: &OfflineProgress,
    acc: &mut WorkerAcc,
) {
    let rules = nbt::AuditRules {
        banned_items: &cfg.audit_banned_items,
        flag_spawn_eggs: cfg.audit_flag_spawn_eggs,
        max_potion_amplifier: cfg.audit_max_potion_amplifier,
    };
    let mut seen_chunks: BTreeSet<(i32, i32)> = BTreeSet::new();

    if let Some(res) = read_region_file_bounded(region_file) {
        match res {
            Ok(bytes) => {
                acc.corrupt_chunks += for_each_chunk(&bytes, region_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                    let issues = nbt::parse_chunk_block_entity_audit(nbt_bytes, &rules)?;
                    seen_chunks.insert((cx, cz));
                    for issue in issues {
                        record_audit_issue(&job.world, cx, cz, issue, acc);
                    }
                    Ok(())
                });
            }
            Err(_) => acc.corrupt_chunks += 1,
        }
    }

    let entities_dir = job.dim_dir.join("entities");
    let entities_file = entities_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));
    if !prog.cancel.load(Ordering::Relaxed) {
        if let Some(res) = read_region_file_bounded(&entities_file) {
            match res {
                Ok(bytes) => {
                    acc.corrupt_chunks += for_each_chunk(&bytes, &entities_dir, job.rx, job.rz, req, prog, |cx, cz, nbt_bytes| {
                        let issues = nbt::parse_chunk_entity_audit(nbt_bytes, &rules)?;
                        seen_chunks.insert((cx, cz));
                        for issue in issues {
                            record_audit_issue(&job.world, cx, cz, issue, acc);
                        }
                        Ok(())
                    });
                }
                Err(_) => acc.corrupt_chunks += 1,
            }
        }
    }

    for &(cx, cz) in &seen_chunks {
        acc.chunks
            .entry((job.world.clone(), cx, cz))
            .or_insert_with(|| ChunkRecord {
                world: job.world.clone(),
                x: cx,
                z: cz,
                ..Default::default()
            });
    }
    let unique = seen_chunks.len() as i32;
    acc.chunks_scanned += unique;
    prog.chunks_scanned.fetch_add(unique, Ordering::Relaxed);
}

fn record_audit_issue(
    world: &str,
    cx: i32,
    cz: i32,
    issue: nbt::RawAuditIssue,
    acc: &mut WorkerAcc,
) {
    let risk = match issue.category {
        "banned_item" => {
            acc.audit.banned_count += 1;
            200.0
        }
        "illegal_enchant" => {
            acc.audit.enchant_count += 1;
            if issue.severity == "CRITICAL" {
                180.0
            } else {
                80.0
            }
        }
        "illegal_stack" => {
            acc.audit.stack_count += 1;
            160.0
        }
        "illegal_potion" => {
            acc.audit.potion_count += 1;
            190.0
        }
        _ => 100.0,
    };
    if issue.severity == "CRITICAL" {
        acc.audit.critical_count += 1;
    } else {
        acc.audit.warn_count += 1;
    }

    let rec = acc
        .chunks
        .entry((world.to_string(), cx, cz))
        .or_insert_with(|| ChunkRecord {
            world: world.to_string(),
            x: cx,
            z: cz,
            ..Default::default()
        });
    rec.score += risk;
    rec.count += 1;

    acc.findings.push(HealthFinding {
        severity: issue.severity.to_string(),
        category: issue.category.to_string(),
        world: world.to_string(),
        cx,
        cz,
        x: Some(issue.x),
        y: Some(issue.y),
        z: Some(issue.z),
        nbt_bytes: 0,
        risk_score: risk,
        detail: issue.detail,
    });
}
