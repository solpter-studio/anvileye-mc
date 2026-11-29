use crate::model::{finite_or_zero, ChunkRecord, EngineConfig, NearestBlock};
use std::collections::BTreeMap;

pub struct BlockMatch {
    pub count: i64,
    pub nearest: Option<(i32, i32, i32, f64)>,
}

/// Escanea un array plano de IDs de bloque de un chunk o sección.
/// Layout: indice = (y - min_y) * 256 + z * 16 + x.
pub fn scan_block_ids(
    buf: &[i32],
    targets: &[i32],
    chunk_x: i32,
    chunk_z: i32,
    min_y: i32,
    height: i32,
    ox: f64,
    oy: f64,
    oz: f64,
) -> Result<BlockMatch, String> {
    if height <= 0 {
        return Err("height debe ser > 0".to_string());
    }
    if targets.is_empty() {
        return Err("targets no puede estar vacío".to_string());
    }
    let expected = 256usize * height as usize;
    if buf.len() != expected {
        return Err(format!(
            "array de {} bloques; se esperaban {}",
            buf.len(),
            expected
        ));
    }

    let mut count: i64 = 0;
    let mut best: Option<(i32, i32, i32, f64)> = None;

    if targets.len() == 1 {
        let target = targets[0];
        for (i, &id) in buf.iter().enumerate() {
            if id != target {
                continue;
            }
            count += 1;
            update_best(i, chunk_x, chunk_z, min_y, ox, oy, oz, &mut best);
        }
    } else {
        for (i, &id) in buf.iter().enumerate() {
            if !targets.contains(&id) {
                continue;
            }
            count += 1;
            update_best(i, chunk_x, chunk_z, min_y, ox, oy, oz, &mut best);
        }
    }

    Ok(BlockMatch {
        count,
        nearest: best.map(|(x, y, z, d2)| (x, y, z, d2.sqrt())),
    })
}

#[inline]
fn update_best(
    i: usize,
    chunk_x: i32,
    chunk_z: i32,
    min_y: i32,
    ox: f64,
    oy: f64,
    oz: f64,
    best: &mut Option<(i32, i32, i32, f64)>,
) {
    let y = min_y.saturating_add((i / 256) as i32);
    let rem = i % 256;
    let z = chunk_z.saturating_mul(16).saturating_add((rem / 16) as i32);
    let x = chunk_x.saturating_mul(16).saturating_add((rem % 16) as i32);

    let ox = finite_or_zero(ox);
    let oy = finite_or_zero(oy);
    let oz = finite_or_zero(oz);
    let dx = x as f64 - ox;
    let dy = y as f64 - oy;
    let dz = z as f64 - oz;
    let d2 = dx * dx + dy * dy + dz * dz;

    if d2.is_finite() && best.map_or(true, |(_, _, _, bd)| d2 < bd) {
        *best = Some((x, y, z, d2));
    }
}

#[derive(Debug)]
pub struct TileBatchResult {
    pub total: i64,
    pub nearest: Option<NearestBlock>,
    pub chunks: Vec<(String, i32, i32, i64)>,
}

/// Procesa un lote de tile entities en formato TSV:
/// CHUNK<TAB>world<TAB>cx<TAB>cz<TAB>ox<TAB>oy<TAB>oz
/// TILE<TAB>x<TAB>y<TAB>z
pub fn parse_tile_batch(input: &str) -> Result<TileBatchResult, String> {
    let mut chunks: BTreeMap<(String, i32, i32), i64> = BTreeMap::new();
    let mut current: Option<(String, i32, i32)> = None;
    let mut origin = (0.0f64, 0.0f64, 0.0f64);
    let mut total: i64 = 0;
    let mut best: Option<(String, i32, i32, i32, f64)> = None;

    for (line_no, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        match parts[0] {
            "CHUNK" => {
                if parts.len() < 7 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let world = parts[1].to_string();
                let cx: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: chunkX inválido", line_no + 1))?;
                let cz: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: chunkZ inválido", line_no + 1))?;
                origin.0 = finite_or_zero(
                    parts[4]
                        .parse()
                        .map_err(|_| format!("línea {}: originX inválido", line_no + 1))?,
                );
                origin.1 = finite_or_zero(
                    parts[5]
                        .parse()
                        .map_err(|_| format!("línea {}: originY inválido", line_no + 1))?,
                );
                origin.2 = finite_or_zero(
                    parts[6]
                        .parse()
                        .map_err(|_| format!("línea {}: originZ inválido", line_no + 1))?,
                );

                let key = (world, cx, cz);
                chunks.entry(key.clone()).or_insert(0);
                current = Some(key);
            }
            "TILE" => {
                if parts.len() < 4 {
                    return Err(format!("línea {}: TILE incompleto", line_no + 1));
                }
                let key = current
                    .as_ref()
                    .ok_or_else(|| format!("línea {}: TILE sin CHUNK previo", line_no + 1))?;
                let x: i32 = parts[1]
                    .parse()
                    .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
                let y: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: y inválido", line_no + 1))?;
                let z: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;

                if x.div_euclid(16) != key.1 || z.div_euclid(16) != key.2 {
                    return Err(format!(
                        "línea {}: tile ({},{},{}) fuera del chunk ({},{})",
                        line_no + 1,
                        x,
                        y,
                        z,
                        key.1,
                        key.2
                    ));
                }

                *chunks.get_mut(key).unwrap() += 1;
                total += 1;

                let dx = x as f64 - origin.0;
                let dy = y as f64 - origin.1;
                let dz = z as f64 - origin.2;
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2.is_finite() && best.as_ref().map_or(true, |b| d2 < b.4) {
                    best = Some((key.0.clone(), x, y, z, d2));
                }
            }
            _ => {}
        }
    }

    Ok(TileBatchResult {
        total,
        nearest: best.map(|(world, x, y, z, d2)| NearestBlock {
            world,
            x,
            y,
            z,
            distance: d2.sqrt(),
        }),
        chunks: chunks
            .into_iter()
            .map(|((w, x, z), c)| (w, x, z, c))
            .collect(),
    })
}

pub struct StatsBatchResult {
    pub chunks: Vec<ChunkRecord>,
    pub entity_totals: BTreeMap<String, i64>,
    pub tile_totals: BTreeMap<String, i64>,
}

/// Analiza un lote de estadísticas de chunks (entidades y tile entities) usando
/// los pesos configurados en el motor Rust.
/// Entrada TSV:
/// CHUNK<TAB>world<TAB>x<TAB>z<TAB>totalEntities<TAB>totalTiles
/// ENTITY<TAB>world<TAB>x<TAB>z<TAB>TYPE<TAB>count
/// TILE<TAB>world<TAB>x<TAB>z<TAB>TYPE<TAB>count
pub fn analyze_stats_batch(input: &str, cfg: &EngineConfig) -> Result<StatsBatchResult, String> {
    let mut chunks: BTreeMap<(String, i32, i32), ChunkRecord> = BTreeMap::new();
    let mut entity_totals: BTreeMap<String, i64> = BTreeMap::new();
    let mut tile_totals: BTreeMap<String, i64> = BTreeMap::new();

    for (line_no, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        let num = |i: usize, name: &str| -> Result<i64, String> {
            parts
                .get(i)
                .ok_or_else(|| format!("línea {}: falta {}", line_no + 1, name))?
                .parse::<i64>()
                .map_err(|_| format!("línea {}: {} inválido", line_no + 1, name))
        };

        match parts[0] {
            "CHUNK" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let world = parts[1].to_string();
                let x: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
                let z: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;
                let total_entities = num(4, "entidades")?.max(0);
                let total_tiles = num(5, "tiles")?.max(0);

                let entry = chunks
                    .entry((world.clone(), x, z))
                    .or_insert_with(|| ChunkRecord {
                        world,
                        x,
                        z,
                        ..Default::default()
                    });
                entry.entities = entry.entities.saturating_add(total_entities);
                entry.tiles = entry.tiles.saturating_add(total_tiles);
            }
            "ENTITY" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: ENTITY incompleto", line_no + 1));
                }
                let name = parts[4].to_string();
                let count = num(5, "count")?.max(0);
                let slot = entity_totals.entry(name).or_insert(0);
                *slot = slot.saturating_add(count);
            }
            "TILE" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: TILE incompleto", line_no + 1));
                }
                let world = parts[1].to_string();
                let x: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
                let z: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;
                let name = parts[4].to_string();
                let count = num(5, "count")?.max(0);

                let entry = chunks
                    .entry((world.clone(), x, z))
                    .or_insert_with(|| ChunkRecord {
                        world,
                        x,
                        z,
                        ..Default::default()
                    });
                if name == "HOPPER" {
                    entry.hoppers = entry.hoppers.saturating_add(count);
                } else if name == "SPAWNER" {
                    entry.spawners = entry.spawners.saturating_add(count);
                }
                let slot = tile_totals.entry(name).or_insert(0);
                *slot = slot.saturating_add(count);
            }
            _ => {}
        }
    }

    let mut out_chunks: Vec<ChunkRecord> = chunks
        .into_values()
        .map(|mut c| {
            c.score = finite_or_zero(
                c.entities as f64 * cfg.entity_weight
                    + c.tiles as f64 * cfg.tile_weight
                    + c.hoppers as f64 * cfg.hopper_weight
                    + c.spawners as f64 * cfg.spawner_weight,
            );
            c
        })
        .collect();

    out_chunks.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.world.cmp(&b.world))
            .then(a.x.cmp(&b.x))
            .then(a.z.cmp(&b.z))
    });

    Ok(StatsBatchResult {
        chunks: out_chunks,
        entity_totals,
        tile_totals,
    })
}
