use crate::model::{ChunkRecord, EngineConfig, NearestBlock, ScanRecord};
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
                    origin_x = p[1].trim().parse::<f64>().unwrap_or(0.0);
                    origin_y = p[2].trim().parse::<f64>().unwrap_or(64.0);
                    origin_z = p[3].trim().parse::<f64>().unwrap_or(0.0);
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

        if !matches!(mode.as_str(), "blocks" | "entities" | "lag") {
            return Err(format!("modo offline inválido: {mode}"));
        }
        if mode == "blocks" && targets.is_empty() {
            return Err("el escaneo offline de bloques requiere al menos un material".to_string());
        }
        if worlds.is_empty() {
            return Err("el escaneo offline requiere al menos un mundo".to_string());
        }
        if y_min > y_max {
            std::mem::swap(&mut y_min, &mut y_max);
        }
        if target_label.is_empty() {
            target_label = match mode.as_str() {
                "blocks" => targets.join(","),
                "entities" => entity_filter
                    .clone()
                    .unwrap_or_else(|| "all".to_string()),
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
    pub threads_used: usize,
    pub cancelled: bool,
    pub auto_export: bool,
}

pub struct OfflineProgress {
    pub mode: String,
    pub regions_total: usize,
    pub regions_done: AtomicUsize,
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
    let done = handle.regions_done.load(Ordering::Relaxed);
    let total = handle.regions_total;
    let chunks = handle.chunks_scanned.load(Ordering::Relaxed);
    let pct = if total == 0 {
        0
    } else {
        (done * 100) / total
    };
    let secs = handle.start.elapsed().as_secs_f64();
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

/// Resuelve la carpeta de dimensión (`region/` puede vivir en la raíz, `DIM-1/` o `DIM1/`).
pub fn resolve_dim_dir(world_dir: &Path) -> PathBuf {
    if world_dir.join("region").is_dir() {
        return world_dir.to_path_buf();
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

    fn merge(&mut self, other: WorkerAcc) {
        self.chunks_scanned += other.chunks_scanned;
        self.palette_skipped += other.palette_skipped;
        self.empty_sections_skipped += other.empty_sections_skipped;
        self.corrupt_chunks += other.corrupt_chunks;
        self.total_blocks += other.total_blocks;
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
            self.chunks.insert(k, v);
        }
    }
}

/// Ejecuta un escaneo offline paralelo sobre archivos Anvil `.mca` sin tocar Bukkit.
pub fn run_offline_scan(
    req: &OfflineRequest,
    cfg: &EngineConfig,
    scan_id: String,
) -> Result<OfflineOutcome, String> {
    let start = Instant::now();
    let jobs = discover_region_jobs(req)?;

    let progress = Arc::new(OfflineProgress {
        mode: req.mode.clone(),
        regions_total: jobs.len(),
        regions_done: AtomicUsize::new(0),
        chunks_scanned: AtomicI32::new(0),
        corrupt_chunks: AtomicI32::new(0),
        cancel: AtomicBool::new(false),
        start,
    });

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

    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let threads_used = cfg
        .offline_threads
        .clamp(1, hw.max(1))
        .min(jobs.len().max(1));

    let next_job = AtomicUsize::new(0);
    let merged = Mutex::new(WorkerAcc::default());

    std::thread::scope(|scope| {
        for _ in 0..threads_used {
            let jobs_ref = &jobs;
            let next_ref = &next_job;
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
                if let Ok(mut total) = merged_ref.lock() {
                    total.merge(local);
                }
            });
        }
    });

    let acc = merged
        .into_inner()
        .map_err(|_| "error al consolidar resultados offline".to_string())?;
    let duration_ms = start.elapsed().as_millis() as i64;
    let cancelled = progress.cancel.load(Ordering::Relaxed);
    let regions_done = progress.regions_done.load(Ordering::Relaxed);

    let total_entities: i64 = acc.entity_totals.values().sum();
    let result_total = if req.mode == "blocks" {
        acc.total_blocks
    } else {
        total_entities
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
    };

    Ok(OfflineOutcome {
        record,
        regions_total: jobs.len(),
        regions_done,
        corrupt_chunks: acc.corrupt_chunks,
        threads_used,
        cancelled,
        auto_export: req.auto_export,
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

    if req.mode == "blocks" {
        process_region_blocks(job, &region_dir, &region_file, req, prog, acc);
        return;
    }

    let mut region_chunks: BTreeMap<(i32, i32), ChunkRecord> = BTreeMap::new();

    if region_file.is_file() {
        if let Ok(bytes) = fs::read(&region_file) {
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
    }

    let entities_dir = job.dim_dir.join("entities");
    let entities_file = entities_dir.join(format!("r.{}.{}.mca", job.rx, job.rz));
    if entities_file.is_file() && !prog.cancel.load(Ordering::Relaxed) {
        if let Ok(bytes) = fs::read(&entities_file) {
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
    }

    let unique = region_chunks.len() as i32;
    for ((cx, cz), mut rec) in region_chunks {
        rec.score = (rec.entities as f64) * cfg.entity_weight
            + (rec.tiles as f64) * cfg.tile_weight
            + (rec.hoppers as f64) * cfg.hopper_weight
            + (rec.spawners as f64) * cfg.spawner_weight;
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
    let Ok(bytes) = fs::read(region_file) else {
        return;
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
        return 0;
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
        let ext_bytes = fs::read(&ext_path).map_err(|e| format!("archivo .mcc faltante: {e}"))?;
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
        other => return Err(format!("compresión no soportada: {other}")),
    }
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err("chunk descomprimido excede el límite de seguridad".to_string());
    }
    Ok(())
}
