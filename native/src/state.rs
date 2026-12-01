use crate::analysis;
use crate::anvil::OfflineOutcome;
use crate::exporter;
use crate::history::HistoryStore;
use crate::metrics::MetricsRuntime;
use crate::model::{
    clean_tsv, finite_or_zero, now_millis, AuditSummary, ChunkRecord, EngineConfig, HealthSummary,
    NearestBlock, ScanRecord,
};
use crate::scanner;
use crate::watch::WatchEngine;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static ENGINE: OnceLock<Mutex<EngineState>> = OnceLock::new();

pub fn engine() -> &'static Mutex<EngineState> {
    ENGINE.get_or_init(|| Mutex::new(EngineState::default()))
}

/// Acumulador en vivo de un escaneo activo, completamente en Rust.
pub struct ActiveScan {
    pub scan_id: String,
    pub scan_type: String,
    pub target_label: String,
    pub worlds: Vec<String>,
    pub radius: i32,
    pub total_chunks: i32,
    pub scanned_chunks: i32,
    pub empty_sections_skipped: i64,
    pub total: i64,
    pub nearest: Option<NearestBlock>,
    pub entity_totals: BTreeMap<String, i64>,
    pub tile_totals: BTreeMap<String, i64>,
    pub chunks: BTreeMap<(String, i32, i32), ChunkRecord>,
}

impl ActiveScan {
    fn new(
        scan_id: String,
        scan_type: String,
        target_label: String,
        worlds: Vec<String>,
        radius: i32,
        total_chunks: i32,
    ) -> Self {
        Self {
            scan_id,
            scan_type,
            target_label,
            worlds,
            radius,
            total_chunks,
            scanned_chunks: 0,
            empty_sections_skipped: 0,
            total: 0,
            nearest: None,
            entity_totals: BTreeMap::new(),
            tile_totals: BTreeMap::new(),
            chunks: BTreeMap::new(),
        }
    }

    fn update_nearest(&mut self, cand: NearestBlock) {
        if self
            .nearest
            .as_ref()
            .map_or(true, |cur| cand.distance < cur.distance)
        {
            self.nearest = Some(cand);
        }
    }
}

#[derive(Default)]
pub struct EngineState {
    pub data_dir: PathBuf,
    pub config: EngineConfig,
    pub history: HistoryStore,
    pub metrics: MetricsRuntime,
    pub watch: WatchEngine,
    pub active_scans: BTreeMap<String, ActiveScan>,
    pub last_scan: Option<ScanRecord>,
    seq: u64,
}

impl EngineState {
    pub fn init(&mut self, data_dir: &str, config_tsv: &str) -> String {
        self.data_dir = PathBuf::from(data_dir);
        self.config = EngineConfig::parse_tsv(config_tsv);
        let hist_dir = self.history_dir();
        self.history
            .load(&hist_dir, self.config.history_max_entries);
        self.last_scan = self.history.latest().cloned();
        self.watch.apply_config(&self.config);
        let metrics_msg = self.metrics.configure(&self.config);
        self.metrics.sync_history(self.history.all_entries().to_vec());

        let mut out = String::from("OK\n");
        if let Some(msg) = metrics_msg {
            if msg.starts_with("WARN\t") {
                out.push_str(&msg);
                out.push('\n');
            } else {
                out.push_str(&format!("INFO\t{msg}\n"));
            }
        }
        out
    }

    pub fn reconfigure(&mut self, config_tsv: &str) -> String {
        let old_hist_dir = self.config.history_dir.clone();
        self.config = EngineConfig::parse_tsv(config_tsv);
        self.watch.apply_config(&self.config);
        let hist_dir = self.history_dir();
        if self.config.history_dir != old_hist_dir {
            self.history.load(&hist_dir, self.config.history_max_entries);
            self.last_scan = self.history.latest().cloned();
        } else {
            self.history
                .enforce_limit(&hist_dir, self.config.history_max_entries);
        }
        let metrics_msg = self.metrics.configure(&self.config);
        self.metrics
            .sync_history(self.history.all_entries().to_vec());

        let mut out = String::from("OK\n");
        if let Some(msg) = metrics_msg {
            if msg.starts_with("WARN\t") {
                out.push_str(&msg);
                out.push('\n');
            } else {
                out.push_str(&format!("INFO\t{}\n", clean_tsv(&msg)));
            }
        }
        out.push_str("LINE\t§a[AnvilEye] Configuración recargada.\n");
        out
    }

    pub fn shutdown(&mut self) {
        self.metrics.stop();
        self.active_scans.clear();
    }

    pub fn next_scan_id(&mut self) -> String {
        self.seq = self.seq.wrapping_add(1);
        let mixed = now_millis()
            .wrapping_mul(6364136223846793005)
            .wrapping_add(self.seq.wrapping_mul(1442695040888963407));
        format!("{:08x}", (mixed >> 16) as u32)
    }

    pub fn begin_scan(
        &mut self,
        scan_type: String,
        target_label: String,
        worlds_csv: &str,
        radius: i32,
        total_chunks: i32,
    ) -> String {
        let scan_id = self.next_scan_id();
        let safe_type = if crate::model::is_safe_token(&scan_type) {
            scan_type
        } else {
            "scan".to_string()
        };
        let safe_target = clean_tsv(&target_label);
        let worlds: Vec<String> = worlds_csv
            .split(',')
            .map(|s| clean_tsv(s.trim()))
            .filter(|s| !s.is_empty())
            .collect();
        self.active_scans.insert(
            scan_id.clone(),
            ActiveScan::new(
                scan_id.clone(),
                safe_type,
                safe_target,
                worlds,
                radius,
                total_chunks,
            ),
        );
        scan_id
    }

    pub fn record_empty_chunks(&mut self, scan_id: &str, tsv: &str) -> Result<i32, String> {
        let scan = self
            .active_scans
            .get_mut(scan_id)
            .ok_or_else(|| format!("sesión desconocida: {scan_id}"))?;
        let mut added = 0;
        for (line_no, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let p: Vec<&str> = line.split('\t').collect();
            if p.len() < 3 {
                return Err(format!("línea {}: chunk vacío incompleto", line_no + 1));
            }
            let world = p[0].to_string();
            let x: i32 = p[1]
                .parse()
                .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
            let z: i32 = p[2]
                .parse()
                .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;
            let key = (world.clone(), x, z);
            if let std::collections::btree_map::Entry::Vacant(slot) = scan.chunks.entry(key) {
                slot.insert(ChunkRecord {
                    world,
                    x,
                    z,
                    ..Default::default()
                });
                scan.scanned_chunks += 1;
                added += 1;
            }
        }
        Ok(added)
    }

    #[cfg(test)]
    pub fn feed_block_section(
        &mut self,
        scan_id: &str,
        world: &str,
        cx: i32,
        cz: i32,
        ids: &[i32],
        targets: &[i32],
        min_y: i32,
        height: i32,
        ox: f64,
        oy: f64,
        oz: f64,
        mark_chunk_done: bool,
        empty_sections: i64,
    ) -> Result<(), String> {
        let matched = if ids.is_empty() {
            scanner::BlockMatch {
                count: 0,
                nearest: None,
            }
        } else {
            scanner::scan_block_ids(ids, targets, cx, cz, min_y, height, ox, oy, oz)?
        };
        self.apply_block_section_match(
            scan_id,
            world,
            cx,
            cz,
            matched,
            mark_chunk_done,
            empty_sections,
        )
    }

    pub fn apply_block_section_match(
        &mut self,
        scan_id: &str,
        world: &str,
        cx: i32,
        cz: i32,
        matched: scanner::BlockMatch,
        mark_chunk_done: bool,
        empty_sections: i64,
    ) -> Result<(), String> {
        let scan = self
            .active_scans
            .get_mut(scan_id)
            .ok_or_else(|| format!("sesión desconocida: {scan_id}"))?;

        scan.empty_sections_skipped += empty_sections;
        let entry = scan
            .chunks
            .entry((world.to_string(), cx, cz))
            .or_insert_with(|| ChunkRecord {
                world: world.to_string(),
                x: cx,
                z: cz,
                ..Default::default()
            });

        if matched.count > 0 {
            entry.count += matched.count;
            scan.total += matched.count;
            if let Some((x, y, z, dist)) = matched.nearest {
                scan.update_nearest(NearestBlock {
                    world: world.to_string(),
                    x,
                    y,
                    z,
                    distance: dist,
                });
            }
        }
        if mark_chunk_done {
            scan.scanned_chunks += 1;
        }
        Ok(())
    }

    pub fn feed_tiles(&mut self, scan_id: &str, tsv: &str) -> Result<i32, String> {
        let parsed = scanner::parse_tile_batch(tsv)?;
        let scan = self
            .active_scans
            .get_mut(scan_id)
            .ok_or_else(|| format!("sesión desconocida: {scan_id}"))?;

        scan.total += parsed.total;
        if let Some(n) = parsed.nearest {
            scan.update_nearest(n);
        }
        let batch_chunks = parsed.chunks.len() as i32;
        for (world, x, z, count) in parsed.chunks {
            let entry = scan
                .chunks
                .entry((world.clone(), x, z))
                .or_insert_with(|| ChunkRecord {
                    world,
                    x,
                    z,
                    ..Default::default()
                });
            entry.count += count;
        }
        scan.scanned_chunks += batch_chunks;
        Ok(scan.scanned_chunks)
    }

    pub fn feed_stats(&mut self, scan_id: &str, tsv: &str) -> Result<i32, String> {
        let parsed = scanner::analyze_stats_batch(tsv, &self.config)?;
        let scan = self
            .active_scans
            .get_mut(scan_id)
            .ok_or_else(|| format!("sesión desconocida: {scan_id}"))?;

        for (k, v) in parsed.entity_totals {
            *scan.entity_totals.entry(k).or_insert(0) += v;
        }
        for (k, v) in parsed.tile_totals {
            *scan.tile_totals.entry(k).or_insert(0) += v;
        }
        let batch_chunks = parsed.chunks.len() as i32;
        for c in parsed.chunks {
            scan.chunks.insert((c.world.clone(), c.x, c.z), c);
        }
        scan.scanned_chunks += batch_chunks;
        Ok(scan.scanned_chunks)
    }

    #[cfg(test)]
    pub fn finish_scan(
        &mut self,
        scan_id: &str,
        duration_ms: i64,
        skipped_chunks: i32,
        palette_skipped: i32,
        cancelled: bool,
        auto_export: bool,
        is_watch: bool,
        manual_watch: bool,
    ) -> Result<String, String> {
        let (mut out, pending_http) = self.finish_scan_deferred(
            scan_id,
            duration_ms,
            skipped_chunks,
            palette_skipped,
            cancelled,
            auto_export,
            is_watch,
            manual_watch,
        )?;
        if let Some((url, payload)) = pending_http {
            out.push_str(&crate::webhook::format_http_delivery(&url, &payload));
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish_scan_deferred(
        &mut self,
        scan_id: &str,
        duration_ms: i64,
        skipped_chunks: i32,
        palette_skipped: i32,
        cancelled: bool,
        auto_export: bool,
        is_watch: bool,
        manual_watch: bool,
    ) -> Result<(String, Option<(String, String)>), String> {
        let active = self
            .active_scans
            .remove(scan_id)
            .ok_or_else(|| format!("sesión desconocida: {scan_id}"))?;

        let total_entities: i64 = active
            .entity_totals
            .values()
            .copied()
            .fold(0i64, i64::saturating_add);
        let total_tiles: i64 = active
            .tile_totals
            .values()
            .copied()
            .fold(0i64, i64::saturating_add);
        let result_total = if active.scan_type == "blocks" {
            active.total
        } else {
            total_entities
        };

        let record = ScanRecord {
            scan_id: active.scan_id,
            scan_type: active.scan_type,
            target_label: active.target_label,
            timestamp_ms: now_millis(),
            worlds: active.worlds,
            radius: active.radius,
            chunks_scanned: active.scanned_chunks,
            chunks_skipped: skipped_chunks,
            palette_skipped,
            empty_sections_skipped: active.empty_sections_skipped,
            duration_ms,
            total: result_total,
            nearest: active.nearest,
            entity_totals: active.entity_totals,
            tile_totals: active.tile_totals,
            chunks: active.chunks.into_values().collect(),
            containers: Vec::new(),
            findings: Vec::new(),
        };

        if !cancelled {
            self.last_scan = Some(record.clone());
            let hist_dir = self.history_dir();
            self.history
                .record(record.clone(), &hist_dir, self.config.history_max_entries);
            self.metrics.record_scan(&record);
        }

        if is_watch {
            if cancelled {
                return Ok(("OK\n".to_string(), None));
            }
            return Ok(self.watch.evaluate_deferred(
                &record,
                &self.config,
                &self.metrics,
                manual_watch,
            ));
        }

        let mut out = String::from("OK\n");
        if cancelled {
            out.push_str(&format!(
                "LINE\t§e[AnvilEye] Escaneo cancelado §7({}/{} chunks, {} ms)\n",
                record.chunks_scanned, active.total_chunks, duration_ms
            ));
        } else {
            match record.scan_type.as_str() {
                "blocks" => self.format_blocks_summary(&record, &mut out),
                "entities" => format_entities_summary(&record, total_entities, total_tiles, &mut out),
                _ => self.format_lag_summary(&record, &mut out),
            }
        }

        if skipped_chunks > 0 {
            out.push_str(&format!(
                "LINE\t§7Omitidos {} chunks no cargados.\n",
                skipped_chunks
            ));
        }

        if !cancelled && auto_export {
            let exp_dir = self.export_dir();
            match exporter::export_record(&record, "json", &exp_dir) {
                Ok(path) => {
                    let rel = self.relative_display(&path);
                    out.push_str(&format!("LINE\t§7Exportado: §f{rel}\n"));
                }
                Err(e) => {
                    out.push_str(&format!("LINE\t§cNo se pudo exportar: {}\n", clean_tsv(&e)));
                }
            }
        }

        Ok((out, None))
    }

    pub fn finish_offline(&mut self, outcome: OfflineOutcome) -> String {
        let record = outcome.record;
        let total_entities: i64 = record
            .entity_totals
            .values()
            .copied()
            .fold(0i64, i64::saturating_add);
        let total_tiles: i64 = record
            .tile_totals
            .values()
            .copied()
            .fold(0i64, i64::saturating_add);

        if !outcome.cancelled {
            self.last_scan = Some(record.clone());
            let hist_dir = self.history_dir();
            self.history
                .record(record.clone(), &hist_dir, self.config.history_max_entries);
            self.metrics.record_scan(&record);
        }

        let mut out = String::from("OK\n");
        if outcome.cancelled {
            out.push_str(&format!(
                "LINE\t§e[AnvilEye] Escaneo offline cancelado §7({}/{} regiones, {} chunks, {} ms)\n",
                outcome.regions_done, outcome.regions_total, record.chunks_scanned, record.duration_ms
            ));
            return out;
        }

        match record.scan_type.as_str() {
            "blocks" => self.format_blocks_summary(&record, &mut out),
            "entities" => format_entities_summary(&record, total_entities, total_tiles, &mut out),
            "items" | "players" => self.format_items_summary(&record, outcome.min_count, outcome.players_scanned, &mut out),
            "health" => self.format_health_summary(&record, outcome.health_summary.as_ref(), &mut out),
            "audit" => self.format_audit_summary(&record, outcome.audit_summary.as_ref(), &mut out),
            _ => self.format_lag_summary(&record, &mut out),
        }

        let rate = ((record.chunks_scanned as i64) * 1000) / record.duration_ms.max(1);
        let thread_word = if outcome.threads_used == 1 { "hilo" } else { "hilos" };
        if record.scan_type == "players" {
            out.push_str(&format!(
                "LINE\t§7Offline (playerdata): §f{} jugadores §7· {} {} · {} ms\n",
                outcome.players_scanned, outcome.threads_used, thread_word, record.duration_ms
            ));
        } else {
            let player_note = if outcome.players_scanned > 0 {
                format!(" · {} jugadores", outcome.players_scanned)
            } else {
                String::new()
            };
            out.push_str(&format!(
                "LINE\t§7Offline (.mca): §f{}/{} regiones §7· {} {} · {} chunks/s{}\n",
                outcome.regions_done,
                outcome.regions_total,
                outcome.threads_used,
                thread_word,
                rate,
                player_note
            ));
        }
        if outcome.corrupt_chunks > 0 && record.scan_type != "health" {
            out.push_str(&format!(
                "LINE\t§eAviso: §7{} chunks corruptos o incompatibles omitidos.\n",
                outcome.corrupt_chunks
            ));
        }
        if outcome.corrupt_players > 0 {
            out.push_str(&format!(
                "LINE\t§eAviso: §7{} archivos playerdata/*.dat corruptos omitidos.\n",
                outcome.corrupt_players
            ));
        }

        if outcome.auto_export {
            let exp_dir = self.export_dir();
            match exporter::export_record(&record, "json", &exp_dir) {
                Ok(path) => {
                    let rel = self.relative_display(&path);
                    out.push_str(&format!("LINE\t§7Exportado: §f{rel}\n"));
                }
                Err(e) => {
                    out.push_str(&format!("LINE\t§cNo se pudo exportar: {}\n", clean_tsv(&e)));
                }
            }
        }

        out
    }

    fn format_items_summary(
        &self,
        r: &ScanRecord,
        min_count: i64,
        players_scanned: i32,
        out: &mut String,
    ) {
        if r.containers.is_empty() || r.total == 0 {
            let min_note = if min_count > 1 {
                format!(" (mín {min_count})")
            } else {
                String::new()
            };
            let scope = if r.scan_type == "players" {
                format!("{players_scanned} jugadores")
            } else {
                format!("{} chunks", r.chunks_scanned)
            };
            out.push_str(&format!(
                "LINE\t§b[AnvilEye] §7No se encontraron ítems §f{}{}§7 en {} ({} ms, id {}).\n",
                r.target_label, min_note, scope, r.duration_ms, r.scan_id
            ));
            return;
        }

        let cont_word = if r.containers.len() == 1 {
            "contenedor"
        } else {
            "contenedores"
        };
        let scope = if r.scan_type == "players" {
            format!("{players_scanned} jugadores")
        } else {
            format!("{} chunks", r.chunks_scanned)
        };
        out.push_str(&format!(
            "LINE\t§a[AnvilEye] §f{} × §e{} §fen §f{} {} §7({}, {} ms, id {})\n",
            r.total,
            r.target_label,
            r.containers.len(),
            cont_word,
            scope,
            r.duration_ms,
            r.scan_id
        ));

        let multi = r.worlds.len() > 1;
        for (i, h) in r.containers.iter().take(self.config.top_chunks).enumerate() {
            let prefix = if multi {
                format!("{} ", h.world)
            } else {
                String::new()
            };
            let nested_note = if h.nested_count > 0 {
                format!(" §7({} en shulker/bundle)", h.nested_count)
            } else {
                String::new()
            };
            let unit = if h.count == 1 { "ítem" } else { "ítems" };
            let line = format!(
                "§7{}. §f{}[{},{}] ({}, {}, {}) §b{} §7— §e{} §7{}{}",
                i + 1,
                prefix,
                h.cx,
                h.cz,
                h.x,
                h.y,
                h.z,
                h.kind,
                h.count,
                unit,
                nested_note
            );
            out.push_str(&format!(
                "CLICK_LOC\t{}\t{}\t{}\t{}\t{}\n",
                clean_tsv(&h.world),
                h.x,
                h.y,
                h.z,
                clean_tsv(&line)
            ));
        }
    }

    fn format_audit_summary(
        &self,
        r: &ScanRecord,
        summary_opt: Option<&AuditSummary>,
        out: &mut String,
    ) {
        let fallback = AuditSummary::default();
        let s = summary_opt.unwrap_or(&fallback);
        let badge = if s.critical_count > 0 {
            "§c[AnvilEye]"
        } else if s.warn_count > 0 {
            "§e[AnvilEye]"
        } else {
            "§a[AnvilEye]"
        };
        let hall_word = if r.findings.len() == 1 {
            "hallazgo ilegal"
        } else {
            "hallazgos ilegales"
        };
        out.push_str(&format!(
            "LINE\t{} §fAuditoría anti-ilegales: §e{} {} §7({} críticos, {} avisos) en {} chunks · {} jugadores ({} ms, id {})\n",
            badge,
            r.findings.len(),
            hall_word,
            s.critical_count,
            s.warn_count,
            r.chunks_scanned,
            s.players_scanned,
            r.duration_ms,
            r.scan_id
        ));
        out.push_str(&format!(
            "LINE\t§7Desglose: §fprohibidos {} §7· §fencantamientos {} §7· §fstacks {} §7· §fpociones {}\n",
            s.banned_count, s.enchant_count, s.stack_count, s.potion_count
        ));

        if r.findings.is_empty() {
            out.push_str("LINE\t§aNo se detectaron ítems ilegales.\n");
            return;
        }

        let multi = r.worlds.len() > 1;
        for (i, f) in r.findings.iter().take(self.config.top_chunks).enumerate() {
            let prefix = if multi {
                format!("{} ", f.world)
            } else {
                String::new()
            };
            let sev = if f.severity == "CRITICAL" {
                "§c[CRIT]"
            } else {
                "§e[WARN]"
            };
            let line = format!(
                "§7{}. {} §f{}[{},{}] §7{}",
                i + 1,
                sev,
                prefix,
                f.cx,
                f.cz,
                f.detail
            );
            if let (Some(x), Some(y), Some(z)) = (f.x, f.y, f.z) {
                out.push_str(&format!(
                    "CLICK_LOC\t{}\t{}\t{}\t{}\t{}\n",
                    clean_tsv(&f.world),
                    x,
                    y,
                    z,
                    clean_tsv(&line)
                ));
            } else {
                out.push_str(&format!(
                    "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
                    clean_tsv(&f.world),
                    f.cx,
                    f.cz,
                    clean_tsv(&line)
                ));
            }
        }
    }

    fn format_health_summary(
        &self,
        r: &ScanRecord,
        summary_opt: Option<&HealthSummary>,
        out: &mut String,
    ) {
        let fallback = HealthSummary::default();
        let s = summary_opt.unwrap_or(&fallback);

        let badge = if s.critical_count > 0 {
            "§c[AnvilEye]"
        } else if s.warn_count > 0 {
            "§e[AnvilEye]"
        } else {
            "§a[AnvilEye]"
        };
        let hall_word = if r.findings.len() == 1 {
            "hallazgo"
        } else {
            "hallazgos"
        };
        out.push_str(&format!(
            "LINE\t{} §fAuditoría de salud: §e{} {} §7({} críticos, {} avisos) en {} chunks ({} ms, id {})\n",
            badge,
            r.findings.len(),
            hall_word,
            s.critical_count,
            s.warn_count,
            r.chunks_scanned,
            r.duration_ms,
            r.scan_id
        ));

        let total_mb = (s.total_nbt_bytes as f64) / (1024.0 * 1024.0);
        if s.max_chunk_nbt_bytes > 0 {
            let max_kb = (s.max_chunk_nbt_bytes as f64) / 1024.0;
            out.push_str(&format!(
                "LINE\t§7NBT total: §f{:.2} MiB §7· chunk más pesado: §f{:.1} KiB §7en §f{} [{},{}]\n",
                total_mb,
                max_kb,
                clean_tsv(&s.max_chunk_world),
                s.max_chunk_x,
                s.max_chunk_z
            ));
        }
        out.push_str(&format!(
            "LINE\t§7Desglose: §fcorruptos {} §7· §fbloat/book-ban {} §7· §flag dormido {}\n",
            s.corrupt_count, s.bloat_count, s.dormant_lag_count
        ));

        if r.findings.is_empty() {
            out.push_str("LINE\t§aSin anomalías detectadas.\n");
            return;
        }

        let multi = r.worlds.len() > 1;
        for (i, f) in r.findings.iter().take(self.config.top_chunks).enumerate() {
            let prefix = if multi {
                format!("{} ", f.world)
            } else {
                String::new()
            };
            let sev = if f.severity == "CRITICAL" {
                "§c[CRIT]"
            } else {
                "§e[WARN]"
            };
            let line = format!(
                "§7{}. {} §f{}[{},{}] §7{}",
                i + 1,
                sev,
                prefix,
                f.cx,
                f.cz,
                f.detail
            );
            if let (Some(x), Some(y), Some(z)) = (f.x, f.y, f.z) {
                out.push_str(&format!(
                    "CLICK_LOC\t{}\t{}\t{}\t{}\t{}\n",
                    clean_tsv(&f.world),
                    x,
                    y,
                    z,
                    clean_tsv(&line)
                ));
            } else {
                out.push_str(&format!(
                    "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
                    clean_tsv(&f.world),
                    f.cx,
                    f.cz,
                    clean_tsv(&line)
                ));
            }
        }
    }

    fn format_blocks_summary(&self, r: &ScanRecord, out: &mut String) {
        let safe_target = clean_tsv(&r.target_label);
        if r.total == 0 {
            out.push_str(&format!(
                "LINE\t§b[AnvilEye] §7No se encontraron §f{}§7 en {} chunks ({} ms, id {}).\n",
                safe_target, r.chunks_scanned, r.duration_ms, r.scan_id
            ));
            append_opt_note(r, out);
            return;
        }

        out.push_str(&format!(
            "LINE\t§a[AnvilEye] §f{} × §e{} §fen {} chunks §7({} ms, id {})\n",
            r.total, safe_target, r.chunks_scanned, r.duration_ms, r.scan_id
        ));
        append_opt_note(r, out);

        let multi = r.worlds.len() > 1;
        if let Some(n) = &r.nearest {
            let where_str = if multi {
                format!("{} ", n.world)
            } else {
                String::new()
            };
            let line = format!(
                "§7Más cercano: §f{}{}, {}, {} §7({:.1} bloques)",
                where_str,
                n.x,
                n.y,
                n.z,
                finite_or_zero(n.distance)
            );
            out.push_str(&format!(
                "CLICK_LOC\t{}\t{}\t{}\t{}\t{}\n",
                clean_tsv(&n.world),
                n.x,
                n.y,
                n.z,
                clean_tsv(&line)
            ));
        }

        let mut ranked: Vec<&ChunkRecord> = r.chunks.iter().filter(|c| c.count > 0).collect();
        ranked.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then(a.world.cmp(&b.world))
                .then(a.x.cmp(&b.x))
                .then(a.z.cmp(&b.z))
        });

        for (i, c) in ranked.iter().take(self.config.top_chunks).enumerate() {
            let unit = if c.count == 1 { "bloque" } else { "bloques" };
            let prefix = if multi {
                format!("{} ", c.world)
            } else {
                String::new()
            };
            let line = format!(
                "§7{}. §f{}[{},{}] §e{} §7{}",
                i + 1,
                prefix,
                c.x,
                c.z,
                c.count,
                unit
            );
            out.push_str(&format!(
                "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
                clean_tsv(&c.world),
                c.x,
                c.z,
                clean_tsv(&line)
            ));
        }
    }

    fn format_lag_summary(&self, r: &ScanRecord, out: &mut String) {
        let mut ranked: Vec<&ChunkRecord> = r.chunks.iter().filter(|c| c.score > 0.0).collect();
        ranked.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.world.cmp(&b.world))
                .then(a.x.cmp(&b.x))
                .then(a.z.cmp(&b.z))
        });

        out.push_str(&format!(
            "LINE\t§a[AnvilEye] §fTop chunks por lag §7({} chunks, {} ms, id {})\n",
            r.chunks_scanned, r.duration_ms, r.scan_id
        ));

        if ranked.is_empty() {
            out.push_str("LINE\t§7Sin actividad relevante.\n");
            return;
        }

        let multi = r.worlds.len() > 1;
        for (i, c) in ranked.iter().take(self.config.top_chunks).enumerate() {
            let prefix = if multi {
                format!("{} ", c.world)
            } else {
                String::new()
            };
            let line = format!(
                "§7{}. §f{}[{},{}] §e{:.1} §7(ent {}, tiles {}, hoppers {}, spawners {})",
                i + 1,
                prefix,
                c.x,
                c.z,
                c.score,
                c.entities,
                c.tiles,
                c.hoppers,
                c.spawners
            );
            out.push_str(&format!(
                "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
                clean_tsv(&c.world),
                c.x,
                c.z,
                clean_tsv(&line)
            ));
        }
    }

    pub fn export_scan(&self, id: &str, format: &str) -> Result<String, String> {
        let rec = self.resolve_scan(id).ok_or_else(|| {
            if id.trim().is_empty() {
                "Todavía no hay resultados para exportar.".to_string()
            } else {
                format!("Escaneo no encontrado: {}", id.trim())
            }
        })?;
        let dir = self.export_dir();
        let path = exporter::export_record(rec, format, &dir)?;
        let rel = self.relative_display(&path);
        Ok(format!("OK\nLINE\t§a[AnvilEye] Exportado: §f{rel}\n"))
    }

    pub fn diff_scans(&self, id_a: &str, id_b: &str) -> Result<String, String> {
        let id_a = id_a.trim();
        let id_b = id_b.trim();
        let (a, b) = if id_a.is_empty() && id_b.is_empty() {
            self.history.find_latest_pair().ok_or_else(|| {
                "Necesitas al menos dos escaneos del mismo tipo en el historial.".to_string()
            })?
        } else if !id_a.is_empty() && id_b.is_empty() {
            let a = self
                .history
                .find(id_a)
                .ok_or_else(|| format!("Escaneo no encontrado: {id_a}"))?;
            let b = self
                .last_scan
                .as_ref()
                .ok_or_else(|| "No hay último escaneo disponible.".to_string())?;
            (a, b)
        } else {
            let a = self
                .history
                .find(id_a)
                .ok_or_else(|| format!("Escaneo no encontrado: {id_a}"))?;
            let b = self
                .history
                .find(id_b)
                .ok_or_else(|| format!("Escaneo no encontrado: {id_b}"))?;
            (a, b)
        };

        let report = analysis::diff_records(a, b)?;
        Ok(analysis::format_diff_output(
            a,
            b,
            &report,
            self.config.top_chunks,
        ))
    }

    pub fn get_clusters(&self, id: &str) -> Result<String, String> {
        let id = id.trim();
        let rec = self.resolve_scan(id).ok_or_else(|| {
            if id.is_empty() {
                "Todavía no hay ningún escaneo disponible.".to_string()
            } else {
                format!("Escaneo no encontrado: {id}")
            }
        })?;
        let clusters = analysis::find_clusters(rec, 0.0001);
        Ok(analysis::format_clusters_output(
            rec,
            &clusters,
            self.config.top_chunks,
        ))
    }

    pub fn get_heatmap(&self, id: &str, world: &str) -> Result<String, String> {
        let id = id.trim();
        let world = world.trim();
        let rec = self.resolve_scan(id).ok_or_else(|| {
            if id.is_empty() {
                "Todavía no hay ningún escaneo disponible.".to_string()
            } else {
                format!("Escaneo no encontrado: {id}")
            }
        })?;
        let w = if world.is_empty() { None } else { Some(world) };
        analysis::render_heatmap(rec, w, 15)
    }

    fn resolve_scan(&self, id: &str) -> Option<&ScanRecord> {
        if id.trim().is_empty() {
            self.last_scan.as_ref()
        } else {
            self.history.find(id)
        }
    }

    fn history_dir(&self) -> PathBuf {
        self.data_dir.join(&self.config.history_dir)
    }

    fn export_dir(&self) -> PathBuf {
        self.data_dir.join(&self.config.export_dir)
    }

    fn relative_display(&self, full: &PathBuf) -> String {
        if let Ok(rel) = full.strip_prefix(&self.data_dir) {
            let comps: Vec<String> = self
                .data_dir
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            let prefix = if comps.len() >= 2 && comps[comps.len() - 1] == "AnvilEye" {
                format!("{}/{}", comps[comps.len() - 2], comps[comps.len() - 1])
            } else {
                "plugins/AnvilEye".to_string()
            };
            format!("{}/{}", prefix, clean_tsv(&rel.to_string_lossy()))
        } else {
            clean_tsv(&full.to_string_lossy())
        }
    }
}

fn append_opt_note(r: &ScanRecord, out: &mut String) {
    if r.palette_skipped > 0 || r.empty_sections_skipped > 0 {
        out.push_str(&format!(
            "LINE\t§7Optimización: palette omitió {} chunks · secciones vacías omitidas: {}\n",
            r.palette_skipped, r.empty_sections_skipped
        ));
    }
}

fn format_entities_summary(
    r: &ScanRecord,
    total_entities: i64,
    total_tiles: i64,
    out: &mut String,
) {
    let label = if r.target_label == "all" {
        "entidades".to_string()
    } else {
        r.target_label.to_ascii_lowercase()
    };

    out.push_str(&format!(
        "LINE\t§a[AnvilEye] §f{} {} §7· §f{} tile entities §7· {} chunks §7({} ms, id {})\n",
        total_entities, label, total_tiles, r.chunks_scanned, r.duration_ms, r.scan_id
    ));

    let mut top: Vec<(&String, &i64)> = r.entity_totals.iter().collect();
    top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));

    if !top.is_empty() {
        let items: Vec<String> = top
            .into_iter()
            .take(8)
            .map(|(k, v)| format!("{} {v}", clean_tsv(k)))
            .collect();
        out.push_str(&format!("LINE\t§7Top: §f{}\n", items.join("§7, §f")));
    }
}
