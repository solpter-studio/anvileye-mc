use crate::model::{
    clean_tsv, finite_or_zero, is_safe_token, ChunkRecord, ContainerHit, HealthFinding,
    NearestBlock, ScanRecord,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Historial acotado de escaneos, gestionado y persistido en TSV por Rust.
#[derive(Default)]
pub struct HistoryStore {
    entries: Vec<ScanRecord>,
}

impl HistoryStore {
    pub fn load(&mut self, dir: &Path, max_entries: usize) {
        self.entries.clear();
        let index = dir.join("index.tsv");
        let Ok(content) = fs::read_to_string(&index) else {
            return;
        };

        let mut seen = std::collections::HashSet::new();
        for line in content.lines() {
            let id = line.trim();
            if !is_safe_token(id) || !seen.insert(id.to_string()) {
                continue;
            }
            let file = dir.join(format!("{id}.tsv"));
            if let Some(rec) = read_entry(&file) {
                if rec.scan_id == id {
                    self.entries.push(rec);
                }
            }
        }
        let before = self.entries.len();
        self.trim(dir, max_entries);
        if self.entries.len() < before {
            let _ = self.write_index(dir);
        }
    }

    pub fn record(&mut self, record: ScanRecord, dir: &Path, max_entries: usize) {
        if !is_safe_token(&record.scan_id) || !is_safe_token(&record.scan_type) {
            return;
        }
        let id = record.scan_id.clone();
        let serialized = serialize_entry(&record);
        self.entries.retain(|e| e.scan_id != id);
        self.entries.push(record);

        let disk_ok = fs::create_dir_all(dir).is_ok();
        if disk_ok {
            let _ = write_atomic(&dir.join(format!("{id}.tsv")), &serialized);
        }
        self.trim_with_disk(dir, max_entries, disk_ok);
        if disk_ok {
            let _ = self.write_index(dir);
        }
    }

    /// Recorta el historial existente cuando `history_max_entries` disminuye en `reconfigure()`.
    pub fn enforce_limit(&mut self, dir: &Path, max_entries: usize) {
        let cap = max_entries.max(1);
        if self.entries.len() <= cap {
            return;
        }
        let disk_ok = dir.is_dir();
        self.trim_with_disk(dir, cap, disk_ok);
        if disk_ok {
            let _ = self.write_index(dir);
        }
    }

    pub fn recent(&self, limit: usize) -> Vec<&ScanRecord> {
        let n = limit.max(1).min(self.entries.len());
        self.entries.iter().rev().take(n).collect()
    }

    pub fn ids(&self) -> Vec<String> {
        self.entries
            .iter()
            .rev()
            .map(|r| r.scan_id.clone())
            .collect()
    }

    pub fn latest(&self) -> Option<&ScanRecord> {
        self.entries.last()
    }

    pub fn all_entries(&self) -> &[ScanRecord] {
        &self.entries
    }

    pub fn find(&self, id_or_prefix: &str) -> Option<&ScanRecord> {
        let needle = id_or_prefix.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        let mut prefix_match: Option<&ScanRecord> = None;
        let mut ambiguous = false;
        for rec in self.entries.iter().rev() {
            let id = rec.scan_id.to_ascii_lowercase();
            if id == needle {
                return Some(rec);
            }
            if id.starts_with(&needle) {
                if prefix_match.is_some() {
                    ambiguous = true;
                } else {
                    prefix_match = Some(rec);
                }
            }
        }
        if ambiguous {
            None
        } else {
            prefix_match
        }
    }

    /// Devuelve los dos escaneos más recientes del mismo tipo: (base, actual).
    pub fn find_latest_pair(&self) -> Option<(&ScanRecord, &ScanRecord)> {
        let newest = self.entries.last()?;
        for candidate in self.entries.iter().rev().skip(1) {
            if candidate.scan_type == newest.scan_type {
                return Some((candidate, newest));
            }
        }
        None
    }

    fn trim_with_disk(&mut self, dir: &Path, max_entries: usize, disk_ok: bool) {
        let cap = max_entries.max(1);
        while self.entries.len() > cap {
            let evicted = self.entries.remove(0);
            if disk_ok
                && is_safe_token(&evicted.scan_id)
                && !self.entries.iter().any(|e| e.scan_id == evicted.scan_id)
            {
                let _ = fs::remove_file(dir.join(format!("{}.tsv", evicted.scan_id)));
            }
        }
    }

    fn trim(&mut self, dir: &Path, max_entries: usize) {
        self.trim_with_disk(dir, max_entries, true);
    }

    fn write_index(&self, dir: &Path) -> std::io::Result<()> {
        let mut out = String::new();
        for r in &self.entries {
            out.push_str(&r.scan_id);
            out.push('\n');
        }
        write_atomic(&dir.join("index.tsv"), &out)
    }

    pub fn format_history_lines(&self, limit: usize) -> String {
        let items = self.recent(limit);
        if items.is_empty() {
            return "OK\nLINE\t§7[AnvilEye] El historial está vacío.\n".to_string();
        }
        let mut out = String::from("OK\n");
        out.push_str(&format!(
            "LINE\t§b[AnvilEye] §fHistorial reciente §7({}):\n",
            items.len()
        ));
        for r in items {
            out.push_str(&format!(
                "LINE\t§e{} §7[{}] §f{} §7· {} · total §f{} §7({} chunks, {} ms)\n",
                clean_tsv(&r.scan_id),
                clean_tsv(&r.scan_type),
                clean_tsv(&r.target_label),
                clean_tsv(&r.worlds.join(", ")),
                r.total,
                r.chunks_scanned,
                r.duration_ms
            ));
        }
        out
    }
}

fn write_atomic(target: &Path, content: &str) -> std::io::Result<()> {
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("tmp");
    let tmp = target.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp, content)?;
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

pub fn serialize_entry(r: &ScanRecord) -> String {
    let mut sb = String::with_capacity(512);
    sb.push_str(&format!(
        "META\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        clean_tsv(&r.scan_id),
        clean_tsv(&r.scan_type),
        clean_tsv(&r.target_label),
        r.timestamp_ms,
        clean_tsv(&r.worlds.join(",")),
        r.radius,
        r.chunks_scanned,
        r.chunks_skipped,
        r.duration_ms,
        r.total
    ));

    if let Some(n) = &r.nearest {
        sb.push_str(&format!(
            "NEAREST\t{}\t{}\t{}\t{}\t{:.2}\n",
            clean_tsv(&n.world),
            n.x,
            n.y,
            n.z,
            n.distance
        ));
    }

    for (k, v) in &r.entity_totals {
        sb.push_str(&format!("ENTITY\t{}\t{}\n", clean_tsv(k), v));
    }
    for (k, v) in &r.tile_totals {
        sb.push_str(&format!("TILE\t{}\t{}\n", clean_tsv(k), v));
    }

    if r.palette_skipped > 0 || r.empty_sections_skipped > 0 {
        sb.push_str(&format!(
            "STATS\t{}\t{}\n",
            r.palette_skipped, r.empty_sections_skipped
        ));
    }

    for c in &r.chunks {
        sb.push_str(&format!(
            "CHUNK\t{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\n",
            clean_tsv(&c.world),
            c.x,
            c.z,
            c.count,
            c.score,
            c.entities,
            c.tiles,
            c.hoppers,
            c.spawners
        ));
    }
    for h in &r.containers {
        sb.push_str(&format!(
            "CONTAINER\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            clean_tsv(&h.world),
            h.cx,
            h.cz,
            h.x,
            h.y,
            h.z,
            clean_tsv(&h.kind),
            h.count,
            h.nested_count
        ));
    }
    for f in &r.findings {
        let sx = f.x.map(|v| v.to_string()).unwrap_or_default();
        let sy = f.y.map(|v| v.to_string()).unwrap_or_default();
        let sz = f.z.map(|v| v.to_string()).unwrap_or_default();
        sb.push_str(&format!(
            "FINDING\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{}\n",
            clean_tsv(&f.severity),
            clean_tsv(&f.category),
            clean_tsv(&f.world),
            f.cx,
            f.cz,
            sx,
            sy,
            sz,
            f.nbt_bytes,
            f.risk_score,
            clean_tsv(&f.detail)
        ));
    }
    sb
}

pub fn read_entry(path: &PathBuf) -> Option<ScanRecord> {
    let content = fs::read_to_string(path).ok()?;
    let mut rec = ScanRecord::default();
    let mut has_meta = false;
    let mut entity_totals = BTreeMap::new();
    let mut tile_totals = BTreeMap::new();

    for line in content.lines() {
        if line.is_empty() {
            continue;
        }
        let p: Vec<&str> = line.split('\t').collect();
        match p[0] {
            "META" if p.len() >= 11 => {
                if !is_safe_token(p[1]) || !is_safe_token(p[2]) {
                    return None;
                }
                rec.scan_id = p[1].to_string();
                rec.scan_type = p[2].to_string();
                rec.target_label = p[3].to_string();
                rec.timestamp_ms = p[4].parse().ok()?;
                rec.worlds = if p[5].is_empty() {
                    Vec::new()
                } else {
                    p[5].split(',').map(|s| s.to_string()).collect()
                };
                rec.radius = p[6].parse().ok()?;
                rec.chunks_scanned = p[7].parse().ok()?;
                rec.chunks_skipped = p[8].parse().ok()?;
                rec.duration_ms = p[9].parse().ok()?;
                rec.total = p[10].parse().ok()?;
                has_meta = true;
            }
            "NEAREST" if p.len() >= 5 => {
                rec.nearest = Some(NearestBlock {
                    world: p[1].to_string(),
                    x: p[2].parse().ok()?,
                    y: p[3].parse().ok()?,
                    z: p[4].parse().ok()?,
                    distance: finite_or_zero(
                        p.get(5).and_then(|s| s.parse().ok()).unwrap_or(0.0),
                    ),
                });
            }
            "ENTITY" if p.len() >= 3 => {
                entity_totals.insert(p[1].to_string(), p[2].parse().ok()?);
            }
            "TILE" if p.len() >= 3 => {
                tile_totals.insert(p[1].to_string(), p[2].parse().ok()?);
            }
            "STATS" if p.len() >= 3 => {
                rec.palette_skipped = p[1].parse().ok()?;
                rec.empty_sections_skipped = p[2].parse().ok()?;
            }
            "CHUNK" if p.len() >= 10 => {
                rec.chunks.push(ChunkRecord {
                    world: p[1].to_string(),
                    x: p[2].parse().ok()?,
                    z: p[3].parse().ok()?,
                    count: p[4].parse().ok()?,
                    score: finite_or_zero(p[5].parse().ok()?),
                    entities: p[6].parse().ok()?,
                    tiles: p[7].parse().ok()?,
                    hoppers: p[8].parse().ok()?,
                    spawners: p[9].parse().ok()?,
                });
            }
            "CONTAINER" if p.len() >= 10 => {
                rec.containers.push(ContainerHit {
                    world: p[1].to_string(),
                    cx: p[2].parse().ok()?,
                    cz: p[3].parse().ok()?,
                    x: p[4].parse().ok()?,
                    y: p[5].parse().ok()?,
                    z: p[6].parse().ok()?,
                    kind: p[7].to_string(),
                    count: p[8].parse().ok()?,
                    nested_count: p[9].parse().ok()?,
                });
            }
            "FINDING" if p.len() >= 12 => {
                rec.findings.push(HealthFinding {
                    severity: p[1].to_string(),
                    category: p[2].to_string(),
                    world: p[3].to_string(),
                    cx: p[4].parse().ok()?,
                    cz: p[5].parse().ok()?,
                    x: if p[6].is_empty() { None } else { p[6].parse().ok() },
                    y: if p[7].is_empty() { None } else { p[7].parse().ok() },
                    z: if p[8].is_empty() { None } else { p[8].parse().ok() },
                    nbt_bytes: p[9].parse().ok()?,
                    risk_score: finite_or_zero(p[10].parse().ok()?),
                    detail: p[11].to_string(),
                });
            }
            _ => {}
        }
    }

    if !has_meta {
        return None;
    }
    rec.entity_totals = entity_totals;
    rec.tile_totals = tile_totals;
    Some(rec)
}
