use crate::model::{clean_tsv, finite_or_zero, ChunkRecord, ScanRecord};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug)]
pub struct ChunkDelta {
    pub world: String,
    pub x: i32,
    pub z: i32,
    pub before: f64,
    pub after: f64,
    pub delta: f64,
    pub ent_delta: i64,
    pub tile_delta: i64,
}

#[derive(Clone, Debug)]
pub struct DiffReport {
    pub total_a: i64,
    pub total_b: i64,
    pub delta_total: i64,
    pub ent_delta: i64,
    pub tile_delta: i64,
    pub entity_deltas: Vec<(String, i64, i64, i64)>,
    pub tile_deltas: Vec<(String, i64, i64, i64)>,
    pub chunk_deltas: Vec<ChunkDelta>,
}

/// Compara dos escaneos completos en memoria (A = base, B = actual).
pub fn diff_records(a: &ScanRecord, b: &ScanRecord) -> Result<DiffReport, String> {
    if a.scan_type != b.scan_type {
        return Err(format!(
            "No se pueden comparar tipos distintos: {} vs {}",
            a.scan_type, b.scan_type
        ));
    }

    let ent_a: i64 = a.entity_totals.values().copied().fold(0i64, i64::saturating_add);
    let ent_b: i64 = b.entity_totals.values().copied().fold(0i64, i64::saturating_add);
    let tile_a: i64 = a.tile_totals.values().copied().fold(0i64, i64::saturating_add);
    let tile_b: i64 = b.tile_totals.values().copied().fold(0i64, i64::saturating_add);

    let mut entity_deltas = Vec::new();
    let entity_keys: BTreeSet<&String> = a
        .entity_totals
        .keys()
        .chain(b.entity_totals.keys())
        .collect();
    for k in entity_keys {
        let va = *a.entity_totals.get(k).unwrap_or(&0);
        let vb = *b.entity_totals.get(k).unwrap_or(&0);
        let d = vb.saturating_sub(va);
        if d != 0 {
            entity_deltas.push((k.clone(), va, vb, d));
        }
    }
    entity_deltas.sort_by(|x, y| y.3.unsigned_abs().cmp(&x.3.unsigned_abs()).then(x.0.cmp(&y.0)));

    let mut tile_deltas = Vec::new();
    let tile_keys: BTreeSet<&String> = a.tile_totals.keys().chain(b.tile_totals.keys()).collect();
    for k in tile_keys {
        let va = *a.tile_totals.get(k).unwrap_or(&0);
        let vb = *b.tile_totals.get(k).unwrap_or(&0);
        let d = vb.saturating_sub(va);
        if d != 0 {
            tile_deltas.push((k.clone(), va, vb, d));
        }
    }
    tile_deltas.sort_by(|x, y| y.3.unsigned_abs().cmp(&x.3.unsigned_abs()).then(x.0.cmp(&y.0)));

    let map_a: BTreeMap<(String, i32, i32), &ChunkRecord> = a
        .chunks
        .iter()
        .map(|c| ((c.world.clone(), c.x, c.z), c))
        .collect();
    let map_b: BTreeMap<(String, i32, i32), &ChunkRecord> = b
        .chunks
        .iter()
        .map(|c| ((c.world.clone(), c.x, c.z), c))
        .collect();

    let is_blocks = matches!(a.scan_type.as_str(), "blocks" | "items" | "players");
    let mut chunk_deltas = Vec::new();
    let all_keys: BTreeSet<(String, i32, i32)> =
        map_a.keys().chain(map_b.keys()).cloned().collect();

    for key in all_keys {
        let ca = map_a.get(&key).copied();
        let cb = map_b.get(&key).copied();
        let (ma, mb) = if is_blocks {
            (
                ca.map_or(0.0, |c| c.count as f64),
                cb.map_or(0.0, |c| c.count as f64),
            )
        } else if a.scan_type == "entities" {
            (
                ca.map_or(0.0, |c| c.entities as f64),
                cb.map_or(0.0, |c| c.entities as f64),
            )
        } else {
            (
                ca.map_or(0.0, |c| finite_or_zero(c.score)),
                cb.map_or(0.0, |c| finite_or_zero(c.score)),
            )
        };
        let dm = finite_or_zero(mb - ma);
        let de = cb.map_or(0, |c| c.entities).saturating_sub(ca.map_or(0, |c| c.entities));
        let dt = cb.map_or(0, |c| c.tiles).saturating_sub(ca.map_or(0, |c| c.tiles));
        if dm.abs() > 1e-6 || de != 0 || dt != 0 {
            chunk_deltas.push(ChunkDelta {
                world: key.0,
                x: key.1,
                z: key.2,
                before: ma,
                after: mb,
                delta: dm,
                ent_delta: de,
                tile_delta: dt,
            });
        }
    }

    chunk_deltas.sort_by(|x, y| {
        y.delta
            .abs()
            .partial_cmp(&x.delta.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(y.ent_delta.unsigned_abs().cmp(&x.ent_delta.unsigned_abs()))
            .then(x.world.cmp(&y.world))
            .then(x.x.cmp(&y.x))
            .then(x.z.cmp(&y.z))
    });

    Ok(DiffReport {
        total_a: a.total,
        total_b: b.total,
        delta_total: b.total.saturating_sub(a.total),
        ent_delta: ent_b.saturating_sub(ent_a),
        tile_delta: tile_b.saturating_sub(tile_a),
        entity_deltas,
        tile_deltas,
        chunk_deltas,
    })
}

pub fn format_diff_output(a: &ScanRecord, b: &ScanRecord, r: &DiffReport, top_chunks: usize) -> String {
    let mut out = String::from("OK\n");
    out.push_str(&format!(
        "LINE\t§b[RustScan] §fDiff §e{} §7-> §e{} §7[{}] total: §f{} -> {} ({})\n",
        clean_tsv(&a.scan_id),
        clean_tsv(&b.scan_id),
        clean_tsv(&a.scan_type),
        r.total_a,
        r.total_b,
        signed_i64(r.delta_total)
    ));

    if !r.entity_deltas.is_empty() {
        let items: Vec<String> = r
            .entity_deltas
            .iter()
            .take(6)
            .map(|(k, va, vb, d)| format!("{} {} ({}->{})", clean_tsv(k), signed_i64(*d), va, vb))
            .collect();
        out.push_str(&format!(
            "LINE\t§7Entidades ({}): §f{}\n",
            signed_i64(r.ent_delta),
            items.join("§7, §f")
        ));
    }

    if !r.tile_deltas.is_empty() {
        let items: Vec<String> = r
            .tile_deltas
            .iter()
            .take(6)
            .map(|(k, va, vb, d)| format!("{} {} ({}->{})", clean_tsv(k), signed_i64(*d), va, vb))
            .collect();
        out.push_str(&format!(
            "LINE\t§7Tile entities ({}): §f{}\n",
            signed_i64(r.tile_delta),
            items.join("§7, §f")
        ));
    }

    if r.chunk_deltas.is_empty() {
        out.push_str("LINE\t§7Sin cambios relevantes en chunks.\n");
        return out;
    }

    let is_blocks = matches!(a.scan_type.as_str(), "blocks" | "items" | "players");
    for (i, c) in r.chunk_deltas.iter().take(top_chunks).enumerate() {
        let line = if is_blocks {
            format!(
                "§7{}. §f{} [{},{}] §e{} §7({} -> {})",
                i + 1,
                c.world,
                c.x,
                c.z,
                signed_i64(c.delta.round() as i64),
                c.before.round() as i64,
                c.after.round() as i64
            )
        } else {
            format!(
                "§7{}. §f{} [{},{}] §e{} §7({:.1} -> {:.1}, ent {}, tiles {})",
                i + 1,
                c.world,
                c.x,
                c.z,
                signed_f64(c.delta),
                c.before,
                c.after,
                signed_i64(c.ent_delta),
                signed_i64(c.tile_delta)
            )
        };
        out.push_str(&format!(
            "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
            clean_tsv(&c.world),
            c.x,
            c.z,
            clean_tsv(&line)
        ));
    }
    out
}

#[derive(Clone, Debug)]
pub struct ClusterInfo {
    pub world: String,
    pub chunk_count: usize,
    pub total_value: f64,
    pub peak_x: i32,
    pub peak_z: i32,
    pub min_x: i32,
    pub max_x: i32,
    pub min_z: i32,
    pub max_z: i32,
    pub entities: i64,
    pub tiles: i64,
    pub hoppers: i64,
    pub spawners: i64,
}

/// BFS 4-conexo sobre chunks activos del mismo mundo.
pub fn find_clusters(scan: &ScanRecord, min_value: f64) -> Vec<ClusterInfo> {
    let mut map: BTreeMap<(String, i32, i32), (&ChunkRecord, f64)> = BTreeMap::new();
    for c in &scan.chunks {
        let value = match scan.scan_type.as_str() {
            "blocks" | "items" | "players" => c.count as f64,
            "entities" => c.entities as f64,
            _ => finite_or_zero(c.score),
        };
        if value >= min_value {
            map.insert((c.world.clone(), c.x, c.z), (c, value));
        }
    }

    let mut visited: BTreeSet<(String, i32, i32)> = BTreeSet::new();
    let mut clusters = Vec::new();

    for key in map.keys() {
        if visited.contains(key) {
            continue;
        }
        let mut queue = VecDeque::new();
        queue.push_back(key.clone());
        visited.insert(key.clone());

        let (first, _) = map[key];
        let world = first.world.clone();
        let mut chunk_count = 0usize;
        let mut total_value = 0.0f64;
        let mut peak_val = f64::NEG_INFINITY;
        let mut peak_x = first.x;
        let mut peak_z = first.z;
        let mut min_x = first.x;
        let mut max_x = first.x;
        let mut min_z = first.z;
        let mut max_z = first.z;
        let mut entities = 0i64;
        let mut tiles = 0i64;
        let mut hoppers = 0i64;
        let mut spawners = 0i64;

        while let Some(cur) = queue.pop_front() {
            let (c, val) = map[&cur];
            chunk_count += 1;
            total_value = finite_or_zero(total_value + val);
            entities = entities.saturating_add(c.entities);
            tiles = tiles.saturating_add(c.tiles);
            hoppers = hoppers.saturating_add(c.hoppers);
            spawners = spawners.saturating_add(c.spawners);

            if val > peak_val
                || ((val - peak_val).abs() < 1e-9 && (c.x, c.z) < (peak_x, peak_z))
            {
                peak_val = val;
                peak_x = c.x;
                peak_z = c.z;
            }
            min_x = min_x.min(c.x);
            max_x = max_x.max(c.x);
            min_z = min_z.min(c.z);
            max_z = max_z.max(c.z);

            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if let (Some(nx), Some(nz)) = (c.x.checked_add(dx), c.z.checked_add(dz)) {
                    let nkey = (world.clone(), nx, nz);
                    if map.contains_key(&nkey) && visited.insert(nkey.clone()) {
                        queue.push_back(nkey);
                    }
                }
            }
        }

        clusters.push(ClusterInfo {
            world,
            chunk_count,
            total_value,
            peak_x,
            peak_z,
            min_x,
            max_x,
            min_z,
            max_z,
            entities,
            tiles,
            hoppers,
            spawners,
        });
    }

    clusters.sort_by(|a, b| {
        b.total_value
            .partial_cmp(&a.total_value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.chunk_count.cmp(&a.chunk_count))
            .then(a.world.cmp(&b.world))
            .then(a.peak_x.cmp(&b.peak_x))
            .then(a.peak_z.cmp(&b.peak_z))
    });

    clusters
}

pub fn format_clusters_output(scan: &ScanRecord, clusters: &[ClusterInfo], top_chunks: usize) -> String {
    let mut out = String::from("OK\n");
    out.push_str(&format!(
        "LINE\t§b[RustScan] §fClusters detectados §7(id {}, {}, {} cluster(s)):\n",
        clean_tsv(&scan.scan_id),
        clean_tsv(&scan.scan_type),
        clusters.len()
    ));

    if clusters.is_empty() {
        out.push_str("LINE\t§7No se detectaron clusters activos.\n");
        return out;
    }

    let is_count = matches!(scan.scan_type.as_str(), "blocks" | "items" | "players");
    let count_unit = if matches!(scan.scan_type.as_str(), "items" | "players") { "ítems" } else { "bloques" };
    for (i, c) in clusters.iter().take(top_chunks).enumerate() {
        let span = if c.chunk_count == 1 {
            format!("[{},{}]", c.peak_x, c.peak_z)
        } else {
            format!(
                "[{}..{}, {}..{}] pico [{},{}]",
                c.min_x, c.max_x, c.min_z, c.max_z, c.peak_x, c.peak_z
            )
        };
        let unit = if c.chunk_count == 1 { "chunk" } else { "chunks" };
        let line = if is_count {
            format!(
                "§7{}. §f{} {} §e{} {} §7({} {})",
                i + 1,
                c.world,
                span,
                c.total_value.round() as i64,
                count_unit,
                c.chunk_count,
                unit
            )
        } else {
            format!(
                "§7{}. §f{} {} §e{:.1} §7({} {} · ent {}, tiles {}, hoppers {}, spawners {})",
                i + 1,
                c.world,
                span,
                c.total_value,
                c.chunk_count,
                unit,
                c.entities,
                c.tiles,
                c.hoppers,
                c.spawners
            )
        };
        out.push_str(&format!(
            "CLICK_CHUNK\t{}\t{}\t{}\t{}\n",
            clean_tsv(&c.world),
            c.peak_x,
            c.peak_z,
            clean_tsv(&line)
        ));
    }
    out
}

/// Genera un mapa de calor 2D para un escaneo (con filtro opcional de mundo).
pub fn render_heatmap(
    scan: &ScanRecord,
    requested_world: Option<&str>,
    max_size: i32,
) -> Result<String, String> {
    let mut by_world: BTreeMap<String, BTreeMap<(i32, i32), (f64, i64, i64)>> = BTreeMap::new();
    for c in &scan.chunks {
        let val = match scan.scan_type.as_str() {
            "blocks" | "items" | "players" => c.count as f64,
            "entities" => c.entities as f64,
            _ => finite_or_zero(c.score),
        };
        by_world
            .entry(c.world.clone())
            .or_default()
            .insert((c.x, c.z), (val, c.entities, c.tiles));
    }

    if by_world.is_empty() {
        return Err("sin chunks para generar heatmap".to_string());
    }

    let world = match requested_world.filter(|w| !w.is_empty()) {
        Some(w) => {
            if !by_world.contains_key(w) {
                return Err(format!("el escaneo no contiene chunks del mundo {w}"));
            }
            w.to_string()
        }
        None => by_world
            .iter()
            .max_by(|a, b| {
                let sa: f64 = a.1.values().map(|v| v.0).sum();
                let sb: f64 = b.1.values().map(|v| v.0).sum();
                sa.partial_cmp(&sb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(b.0.cmp(a.0))
            })
            .map(|(w, _)| w.clone())
            .unwrap(),
    };

    let grid = &by_world[&world];
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    let mut max_val = 0.0f64;
    let mut peak = (0i32, 0i32);

    for (&(x, z), &(val, _, _)) in grid {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
        if val > max_val {
            max_val = val;
            peak = (x, z);
        }
    }

    if max_val == 0.0 {
        peak = (min_x.midpoint(max_x), min_z.midpoint(max_z));
    }

    let limit = max_size.clamp(3, 31) as i64;
    if (max_x as i64) - (min_x as i64) + 1 > limit {
        let orig_min_x = min_x as i64;
        let orig_max_x = max_x as i64;
        let half = limit / 2;
        let mut lx = (peak.0 as i64 - half).max(orig_min_x);
        let rx = (lx + limit - 1).min(orig_max_x);
        lx = (rx - limit + 1).max(orig_min_x);
        min_x = lx as i32;
        max_x = rx as i32;
    }
    if (max_z as i64) - (min_z as i64) + 1 > limit {
        let orig_min_z = min_z as i64;
        let orig_max_z = max_z as i64;
        let half = limit / 2;
        let mut lz = (peak.1 as i64 - half).max(orig_min_z);
        let rz = (lz + limit - 1).min(orig_max_z);
        lz = (rz - limit + 1).max(orig_min_z);
        min_z = lz as i32;
        max_z = rz as i32;
    }

    let mut out = String::from("OK\n");
    out.push_str(&format!(
        "HEADER\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\n",
        clean_tsv(&world),
        min_x,
        max_x,
        min_z,
        max_z,
        finite_or_zero(max_val),
        peak.0,
        peak.1,
        clean_tsv(&scan.scan_id),
        clean_tsv(&scan.scan_type)
    ));

    let mut cells = String::new();
    for z in min_z..=max_z {
        let mut ascii = String::new();
        let mut levels = Vec::new();
        for x in min_x..=max_x {
            match grid.get(&(x, z)) {
                None => {
                    ascii.push(' ');
                    levels.push("-1");
                }
                Some(&(val, ent, tiles)) => {
                    let (ch, lvl) = if val <= 0.0 || max_val <= 0.0 {
                        ('.', 0)
                    } else {
                        let r = val / max_val;
                        if r >= 0.80 {
                            ('█', 4)
                        } else if r >= 0.50 {
                            ('▓', 3)
                        } else if r >= 0.25 {
                            ('▒', 2)
                        } else {
                            ('░', 1)
                        }
                    };
                    ascii.push(ch);
                    levels.push(match lvl {
                        0 => "0",
                        1 => "1",
                        2 => "2",
                        3 => "3",
                        _ => "4",
                    });
                    if lvl > 0 {
                        cells.push_str(&format!(
                            "CELL\t{}\t{}\t{}\t{:.2}\t{}\t{}\n",
                            x, z, lvl, val, ent, tiles
                        ));
                    }
                }
            }
        }
        out.push_str(&format!("ROW\t{}\t{}\t{}\n", z, ascii, levels.join(",")));
    }

    out.push_str(&cells);
    Ok(out)
}

pub fn signed_i64(v: i64) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        v.to_string()
    }
}

pub fn signed_f64(v: f64) -> String {
    if v > 0.0 {
        format!("+{v:.1}")
    } else {
        format!("{v:.1}")
    }
}
