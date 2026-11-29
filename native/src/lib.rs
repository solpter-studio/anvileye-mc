use jni::objects::{JClass, JIntArray, JString};
use jni::sys::{jdouble, jint, jstring};
use jni::JNIEnv;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};

fn to_java_string(env: &mut JNIEnv, s: String) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn error_line(message: impl Into<String>) -> String {
    format!(
        "ERR\t1\t{}",
        message.into().replace('\t', " ").replace('\n', " ")
    )
}

/// Versión del núcleo nativo.
#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_version(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    to_java_string(&mut env, env!("CARGO_PKG_VERSION").to_string())
}

fn scan_ids(
    buf: &[i32],
    targets: &[i32],
    chunk_x: i32,
    chunk_z: i32,
    min_y: i32,
    height: i32,
    ox: f64,
    oy: f64,
    oz: f64,
) -> Result<String, String> {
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

            let y = min_y + (i / 256) as i32;
            let rem = i % 256;
            let z = chunk_z * 16 + (rem / 16) as i32;
            let x = chunk_x * 16 + (rem % 16) as i32;

            let dx = x as f64 - ox;
            let dy = y as f64 - oy;
            let dz = z as f64 - oz;
            let d2 = dx * dx + dy * dy + dz * dz;

            if best.map_or(true, |(_, _, _, bd)| d2 < bd) {
                best = Some((x, y, z, d2));
            }
        }
    } else {
        for (i, &id) in buf.iter().enumerate() {
            if !targets.contains(&id) {
                continue;
            }
            count += 1;

            let y = min_y + (i / 256) as i32;
            let rem = i % 256;
            let z = chunk_z * 16 + (rem / 16) as i32;
            let x = chunk_x * 16 + (rem % 16) as i32;

            let dx = x as f64 - ox;
            let dy = y as f64 - oy;
            let dz = z as f64 - oz;
            let d2 = dx * dx + dy * dy + dz * dz;

            if best.map_or(true, |(_, _, _, bd)| d2 < bd) {
                best = Some((x, y, z, d2));
            }
        }
    }

    match best {
        Some((x, y, z, d2)) => Ok(format!(
            "OK\t{}\t{}\t{}\t{}\t{:.2}",
            count,
            x,
            y,
            z,
            d2.sqrt()
        )),
        None => Ok("OK\t0\t0\t0\t0\t-1".to_string()),
    }
}

/// Recibe un array plano de IDs de bloque de un chunk o sección y cuenta
/// coincidencias contra uno o más materiales objetivo.
/// Layout del array: indice = (y - min_y) * 256 + z * 16 + x.
#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_scanChunk(
    mut env: JNIEnv,
    _class: JClass,
    ids: JIntArray,
    targets: JIntArray,
    chunk_x: jint,
    chunk_z: jint,
    min_y: jint,
    height: jint,
    ox: jdouble,
    oy: jdouble,
    oz: jdouble,
) -> jstring {
    let output = match catch_unwind(AssertUnwindSafe(|| -> Result<String, String> {
        let len = env
            .get_array_length(&ids)
            .map_err(|e| format!("no se pudo leer el tamaño del array: {e}"))? as usize;
        let tlen = env
            .get_array_length(&targets)
            .map_err(|e| format!("no se pudo leer el tamaño de targets: {e}"))? as usize;

        if height <= 0 {
            return Err("height debe ser > 0".to_string());
        }
        if tlen == 0 {
            return Err("targets no puede estar vacío".to_string());
        }
        let expected = 256usize * height as usize;
        if len != expected {
            return Err(format!(
                "array de {} bloques; se esperaban {}",
                len,
                expected
            ));
        }

        let mut buf = vec![0i32; len];
        env.get_int_array_region(&ids, 0, &mut buf)
            .map_err(|e| format!("no se pudo leer el array: {e}"))?;

        let mut target_buf = vec![0i32; tlen];
        env.get_int_array_region(&targets, 0, &mut target_buf)
            .map_err(|e| format!("no se pudo leer targets: {e}"))?;

        scan_ids(
            &buf,
            &target_buf,
            chunk_x,
            chunk_z,
            min_y,
            height,
            ox,
            oy,
            oz,
        )
    })) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en scanChunk"),
    };

    to_java_string(&mut env, output)
}

#[derive(Default)]
struct ChunkAccum {
    target: i32,
    x: i32,
    z: i32,
    total_entities: i64,
    total_tiles: i64,
    hoppers: i64,
    spawners: i64,
}

fn analyze(input: &str) -> Result<String, String> {
    let mut weights = (1.0f64, 2.0f64, 5.0f64, 3.0f64);
    let mut chunks: BTreeMap<(i32, i32, i32), ChunkAccum> = BTreeMap::new();
    let mut entity_types: BTreeMap<String, i64> = BTreeMap::new();
    let mut tile_types: BTreeMap<String, i64> = BTreeMap::new();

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
            "WEIGHTS" => {
                if parts.len() >= 5 {
                    weights.0 = parts[1].parse().unwrap_or(weights.0);
                    weights.1 = parts[2].parse().unwrap_or(weights.1);
                    weights.2 = parts[3].parse().unwrap_or(weights.2);
                    weights.3 = parts[4].parse().unwrap_or(weights.3);
                }
            }
            "CHUNK" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let target = num(1, "target")? as i32;
                let x = num(2, "x")? as i32;
                let z = num(3, "z")? as i32;
                let total_entities = num(4, "entidades")?;
                let total_tiles = num(5, "tiles")?;

                let entry = chunks
                    .entry((target, x, z))
                    .or_insert_with(|| ChunkAccum {
                        target,
                        x,
                        z,
                        ..Default::default()
                    });
                entry.total_entities += total_entities;
                entry.total_tiles += total_tiles;
            }
            "ENTITY" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: ENTITY incompleto", line_no + 1));
                }
                let name = parts[4].to_string();
                let count = num(5, "count")?;
                *entity_types.entry(name).or_insert(0) += count;
            }
            "TILE" => {
                if parts.len() < 6 {
                    return Err(format!("línea {}: TILE incompleto", line_no + 1));
                }
                let target = num(1, "target")? as i32;
                let x = num(2, "x")? as i32;
                let z = num(3, "z")? as i32;
                let name = parts[4].to_string();
                let count = num(5, "count")?;

                let entry = chunks
                    .entry((target, x, z))
                    .or_insert_with(|| ChunkAccum {
                        target,
                        x,
                        z,
                        ..Default::default()
                    });
                if name == "HOPPER" {
                    entry.hoppers += count;
                }
                if name == "SPAWNER" {
                    entry.spawners += count;
                }
                *tile_types.entry(name).or_insert(0) += count;
            }
            _ => {}
        }
    }

    let total_entities: i64 = chunks.values().map(|c| c.total_entities).sum();
    let total_tiles: i64 = chunks.values().map(|c| c.total_tiles).sum();

    let mut scored: Vec<(&ChunkAccum, f64)> = chunks
        .values()
        .map(|c| {
            let score = c.total_entities as f64 * weights.0
                + c.total_tiles as f64 * weights.1
                + c.hoppers as f64 * weights.2
                + c.spawners as f64 * weights.3;
            (c, score)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.target.cmp(&b.0.target))
            .then(a.0.x.cmp(&b.0.x))
            .then(a.0.z.cmp(&b.0.z))
    });

    let mut out = String::new();
    out.push_str("OK\n");
    out.push_str(&format!("TOTAL\t{}\t{}\n", total_entities, total_tiles));
    for (name, count) in &entity_types {
        out.push_str(&format!("ENTITY\t{}\t{}\n", name, count));
    }
    for (name, count) in &tile_types {
        out.push_str(&format!("TILE\t{}\t{}\n", name, count));
    }
    for (c, score) in scored {
        out.push_str(&format!(
            "CHUNK\t{}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\n",
            c.target, c.x, c.z, score, c.total_entities, c.total_tiles, c.hoppers, c.spawners
        ));
    }

    Ok(out)
}

/// Analiza un lote de chunks. Entrada TSV:
/// WEIGHTS<TAB>entity<TAB>tile<TAB>hopper<TAB>spawner
/// CHUNK<TAB>target<TAB>x<TAB>z<TAB>totalEntities<TAB>totalTiles
/// ENTITY<TAB>target<TAB>x<TAB>z<TAB>TYPE<TAB>count
/// TILE<TAB>target<TAB>x<TAB>z<TAB>TYPE<TAB>count
#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_analyzeChunks(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let text: String = match env.get_string(&input) {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(e) => return to_java_string(&mut env, error_line(format!("input: {e}"))),
    };

    let output = match catch_unwind(AssertUnwindSafe(|| analyze(&text))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en analyzeChunks"),
    };

    to_java_string(&mut env, output)
}

/// Procesa un lote de tile entities ya localizadas por Bukkit.
/// Entrada TSV:
/// CHUNK<TAB>target<TAB>chunkX<TAB>chunkZ<TAB>originX<TAB>originY<TAB>originZ
/// TILE<TAB>x<TAB>y<TAB>z
/// Salida:
/// OK<TAB>total<TAB>nearestTarget<TAB>nearestX<TAB>nearestY<TAB>nearestZ<TAB>distance
/// CHUNK<TAB>target<TAB>chunkX<TAB>chunkZ<TAB>count
fn scan_tiles(input: &str) -> Result<String, String> {
    let mut chunks: BTreeMap<(i32, i32, i32), i64> = BTreeMap::new();
    let mut current: Option<(i32, i32, i32)> = None;
    let mut origin = (0.0f64, 0.0f64, 0.0f64);
    let mut total: i64 = 0;
    let mut best: Option<(i32, i32, i32, i32, f64)> = None;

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
                let target: i32 = parts[1]
                    .parse()
                    .map_err(|_| format!("línea {}: target inválido", line_no + 1))?;
                let cx: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: chunkX inválido", line_no + 1))?;
                let cz: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: chunkZ inválido", line_no + 1))?;
                origin.0 = parts[4]
                    .parse()
                    .map_err(|_| format!("línea {}: originX inválido", line_no + 1))?;
                origin.1 = parts[5]
                    .parse()
                    .map_err(|_| format!("línea {}: originY inválido", line_no + 1))?;
                origin.2 = parts[6]
                    .parse()
                    .map_err(|_| format!("línea {}: originZ inválido", line_no + 1))?;

                let key = (target, cx, cz);
                chunks.entry(key).or_insert(0);
                current = Some(key);
            }
            "TILE" => {
                if parts.len() < 4 {
                    return Err(format!("línea {}: TILE incompleto", line_no + 1));
                }
                let key = current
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

                *chunks.get_mut(&key).unwrap() += 1;
                total += 1;

                let dx = x as f64 - origin.0;
                let dy = y as f64 - origin.1;
                let dz = z as f64 - origin.2;
                let d2 = dx * dx + dy * dy + dz * dz;
                if best.map_or(true, |(_, _, _, _, bd)| d2 < bd) {
                    best = Some((key.0, x, y, z, d2));
                }
            }
            _ => {}
        }
    }

    let mut out = String::new();
    match best {
        Some((target, x, y, z, d2)) => out.push_str(&format!(
            "OK\t{}\t{}\t{}\t{}\t{}\t{:.2}\n",
            total,
            target,
            x,
            y,
            z,
            d2.sqrt()
        )),
        None => out.push_str(&format!("OK\t{}\t0\t0\t0\t0\t-1\n", total)),
    }

    for ((target, cx, cz), count) in &chunks {
        out.push_str(&format!("CHUNK\t{}\t{}\t{}\t{}\n", target, cx, cz, count));
    }

    Ok(out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_scanTiles(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let text: String = match env.get_string(&input) {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(e) => return to_java_string(&mut env, error_line(format!("input: {e}"))),
    };

    let output = match catch_unwind(AssertUnwindSafe(|| scan_tiles(&text))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en scanTiles"),
    };

    to_java_string(&mut env, output)
}

#[derive(Default, Clone, Copy)]
struct DiffChunk {
    count: i64,
    score: f64,
    entities: i64,
    tiles: i64,
}

#[derive(Default)]
struct DiffSide {
    scan_type: String,
    total: i64,
    chunks_scanned: i64,
    entities: BTreeMap<String, i64>,
    tiles: BTreeMap<String, i64>,
    chunks: BTreeMap<(String, i32, i32), DiffChunk>,
}

/// Compara dos escaneos (A = base, B = actual) y calcula deltas por tipo y chunk.
/// Entrada TSV:
/// A_META<TAB>type<TAB>total<TAB>chunksScanned
/// B_META<TAB>type<TAB>total<TAB>chunksScanned
/// A_ENTITY<TAB>name<TAB>count / B_ENTITY<TAB>name<TAB>count
/// A_TILE<TAB>name<TAB>count   / B_TILE<TAB>name<TAB>count
/// A_CHUNK<TAB>world<TAB>x<TAB>z<TAB>count<TAB>score<TAB>entities<TAB>tiles
/// B_CHUNK<TAB>world<TAB>x<TAB>z<TAB>count<TAB>score<TAB>entities<TAB>tiles
fn diff_scans(input: &str) -> Result<String, String> {
    let mut a = DiffSide::default();
    let mut b = DiffSide::default();

    for (line_no, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        let parse_i64 = |i: usize, label: &str| -> Result<i64, String> {
            parts
                .get(i)
                .ok_or_else(|| format!("línea {}: falta {}", line_no + 1, label))?
                .parse::<i64>()
                .map_err(|_| format!("línea {}: {} inválido", line_no + 1, label))
        };
        let parse_f64 = |i: usize, label: &str| -> Result<f64, String> {
            parts
                .get(i)
                .ok_or_else(|| format!("línea {}: falta {}", line_no + 1, label))?
                .parse::<f64>()
                .map_err(|_| format!("línea {}: {} inválido", line_no + 1, label))
        };

        match parts[0] {
            "A_META" | "B_META" => {
                if parts.len() < 4 {
                    return Err(format!("línea {}: META incompleto", line_no + 1));
                }
                let side = if parts[0].starts_with('A') { &mut a } else { &mut b };
                side.scan_type = parts[1].to_string();
                side.total = parse_i64(2, "total")?;
                side.chunks_scanned = parse_i64(3, "chunksScanned")?;
            }
            "A_ENTITY" | "B_ENTITY" => {
                if parts.len() < 3 {
                    return Err(format!("línea {}: ENTITY incompleto", line_no + 1));
                }
                let side = if parts[0].starts_with('A') { &mut a } else { &mut b };
                let count = parse_i64(2, "count")?;
                *side.entities.entry(parts[1].to_string()).or_insert(0) += count;
            }
            "A_TILE" | "B_TILE" => {
                if parts.len() < 3 {
                    return Err(format!("línea {}: TILE incompleto", line_no + 1));
                }
                let side = if parts[0].starts_with('A') { &mut a } else { &mut b };
                let count = parse_i64(2, "count")?;
                *side.tiles.entry(parts[1].to_string()).or_insert(0) += count;
            }
            "A_CHUNK" | "B_CHUNK" => {
                if parts.len() < 8 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let side = if parts[0].starts_with('A') { &mut a } else { &mut b };
                let world = parts[1].to_string();
                let x = parse_i64(2, "x")? as i32;
                let z = parse_i64(3, "z")? as i32;
                let entry = DiffChunk {
                    count: parse_i64(4, "count")?,
                    score: parse_f64(5, "score")?,
                    entities: parse_i64(6, "entities")?,
                    tiles: parse_i64(7, "tiles")?,
                };
                side.chunks.insert((world, x, z), entry);
            }
            _ => {}
        }
    }

    if a.scan_type.is_empty() || b.scan_type.is_empty() {
        return Err("faltan metadatos A_META o B_META".to_string());
    }
    if a.scan_type != b.scan_type {
        return Err(format!(
            "tipos incompatibles: {} vs {}",
            a.scan_type, b.scan_type
        ));
    }

    let ent_a: i64 = a.entities.values().sum();
    let ent_b: i64 = b.entities.values().sum();
    let tile_a: i64 = a.tiles.values().sum();
    let tile_b: i64 = b.tiles.values().sum();

    let mut entity_deltas: Vec<(String, i64, i64, i64)> = Vec::new();
    let entity_keys: BTreeSet<&String> = a.entities.keys().chain(b.entities.keys()).collect();
    for k in entity_keys {
        let va = *a.entities.get(k).unwrap_or(&0);
        let vb = *b.entities.get(k).unwrap_or(&0);
        let d = vb - va;
        if d != 0 {
            entity_deltas.push((k.clone(), va, vb, d));
        }
    }
    entity_deltas.sort_by(|x, y| y.3.abs().cmp(&x.3.abs()).then(x.0.cmp(&y.0)));

    let mut tile_deltas: Vec<(String, i64, i64, i64)> = Vec::new();
    let tile_keys: BTreeSet<&String> = a.tiles.keys().chain(b.tiles.keys()).collect();
    for k in tile_keys {
        let va = *a.tiles.get(k).unwrap_or(&0);
        let vb = *b.tiles.get(k).unwrap_or(&0);
        let d = vb - va;
        if d != 0 {
            tile_deltas.push((k.clone(), va, vb, d));
        }
    }
    tile_deltas.sort_by(|x, y| y.3.abs().cmp(&x.3.abs()).then(x.0.cmp(&y.0)));

    let is_blocks = a.scan_type == "blocks";
    let mut chunk_deltas: Vec<(String, i32, i32, f64, f64, f64, i64, i64)> = Vec::new();
    let chunk_keys: BTreeSet<&(String, i32, i32)> =
        a.chunks.keys().chain(b.chunks.keys()).collect();
    for key in chunk_keys {
        let ca = a.chunks.get(key).copied().unwrap_or_default();
        let cb = b.chunks.get(key).copied().unwrap_or_default();
        let (ma, mb) = if is_blocks {
            (ca.count as f64, cb.count as f64)
        } else {
            (ca.score, cb.score)
        };
        let dm = mb - ma;
        let de = cb.entities - ca.entities;
        let dt = cb.tiles - ca.tiles;
        if dm.abs() > 1e-6 || de != 0 || dt != 0 {
            chunk_deltas.push((key.0.clone(), key.1, key.2, ma, mb, dm, de, dt));
        }
    }
    chunk_deltas.sort_by(|x, y| {
        y.5.abs()
            .partial_cmp(&x.5.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(x.0.cmp(&y.0))
            .then(x.1.cmp(&y.1))
            .then(x.2.cmp(&y.2))
    });

    let mut out = String::new();
    out.push_str("OK\n");
    out.push_str(&format!(
        "SUMMARY\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        a.scan_type,
        a.total,
        b.total,
        b.total - a.total,
        a.chunks_scanned,
        b.chunks_scanned,
        ent_b - ent_a,
        tile_b - tile_a
    ));
    for (name, va, vb, d) in &entity_deltas {
        out.push_str(&format!("ENTITY_DELTA\t{}\t{}\t{}\t{}\n", name, va, vb, d));
    }
    for (name, va, vb, d) in &tile_deltas {
        out.push_str(&format!("TILE_DELTA\t{}\t{}\t{}\t{}\n", name, va, vb, d));
    }
    for (world, x, z, ma, mb, dm, de, dt) in &chunk_deltas {
        out.push_str(&format!(
            "CHUNK_DELTA\t{}\t{}\t{}\t{:.2}\t{:.2}\t{:.2}\t{}\t{}\n",
            world, x, z, ma, mb, dm, de, dt
        ));
    }

    Ok(out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_diffScans(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let text: String = match env.get_string(&input) {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(e) => return to_java_string(&mut env, error_line(format!("input: {e}"))),
    };

    let output = match catch_unwind(AssertUnwindSafe(|| diff_scans(&text))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en diffScans"),
    };

    to_java_string(&mut env, output)
}

#[derive(Clone)]
struct SpatialChunk {
    world: String,
    x: i32,
    z: i32,
    value: f64,
    entities: i64,
    tiles: i64,
    hoppers: i64,
    spawners: i64,
}

/// Agrupa chunks activos adyacentes (vecindad 4-conexa N/S/E/O) en clusters
/// espaciales para detectar granjas multi-chunk o acumulaciones de bloques.
///
/// Entrada TSV:
/// MODE<TAB>blocks|lag|entities
/// MIN_VALUE<TAB>f64 (opcional)
/// CHUNK<TAB>world<TAB>x<TAB>z<TAB>count<TAB>score<TAB>entities<TAB>tiles<TAB>hoppers<TAB>spawners
///
/// Salida TSV:
/// OK
/// CLUSTER<TAB>world<TAB>chunkCount<TAB>totalValue<TAB>peakX<TAB>peakZ<TAB>minX<TAB>maxX<TAB>minZ<TAB>maxZ<TAB>entities<TAB>tiles<TAB>hoppers<TAB>spawners
fn find_clusters(input: &str) -> Result<String, String> {
    let mut mode = "lag".to_string();
    let mut min_value = 0.0001f64;
    let mut map: BTreeMap<(String, i32, i32), SpatialChunk> = BTreeMap::new();

    for (line_no, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        match parts[0] {
            "MODE" => {
                if parts.len() >= 2 {
                    mode = parts[1].to_string();
                }
            }
            "MIN_VALUE" => {
                if parts.len() >= 2 {
                    min_value = parts[1]
                        .parse()
                        .map_err(|_| format!("línea {}: MIN_VALUE inválido", line_no + 1))?;
                }
            }
            "CHUNK" => {
                if parts.len() < 10 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let world = parts[1].to_string();
                let x: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
                let z: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;
                let count: i64 = parts[4]
                    .parse()
                    .map_err(|_| format!("línea {}: count inválido", line_no + 1))?;
                let score: f64 = parts[5]
                    .parse()
                    .map_err(|_| format!("línea {}: score inválido", line_no + 1))?;
                let entities: i64 = parts[6]
                    .parse()
                    .map_err(|_| format!("línea {}: entities inválido", line_no + 1))?;
                let tiles: i64 = parts[7]
                    .parse()
                    .map_err(|_| format!("línea {}: tiles inválido", line_no + 1))?;
                let hoppers: i64 = parts[8]
                    .parse()
                    .map_err(|_| format!("línea {}: hoppers inválido", line_no + 1))?;
                let spawners: i64 = parts[9]
                    .parse()
                    .map_err(|_| format!("línea {}: spawners inválido", line_no + 1))?;

                let value = match mode.as_str() {
                    "blocks" => count as f64,
                    "entities" => {
                        if score > 0.0 {
                            score
                        } else {
                            entities as f64
                        }
                    }
                    _ => score,
                };

                if value >= min_value {
                    map.insert(
                        (world.clone(), x, z),
                        SpatialChunk {
                            world,
                            x,
                            z,
                            value,
                            entities,
                            tiles,
                            hoppers,
                            spawners,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    let mut visited: BTreeSet<(String, i32, i32)> = BTreeSet::new();
    let mut clusters: Vec<(
        String,
        usize,
        f64,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i64,
        i64,
        i64,
        i64,
    )> = Vec::new();

    for key in map.keys() {
        if visited.contains(key) {
            continue;
        }
        let mut queue = VecDeque::new();
        queue.push_back(key.clone());
        visited.insert(key.clone());

        let first = &map[key];
        let world = first.world.clone();
        let mut chunk_count = 0usize;
        let mut total_value = 0.0f64;
        let mut peak_val = -1.0f64;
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

        while let Some(cur_key) = queue.pop_front() {
            let c = &map[&cur_key];
            chunk_count += 1;
            total_value += c.value;
            entities += c.entities;
            tiles += c.tiles;
            hoppers += c.hoppers;
            spawners += c.spawners;

            if c.value > peak_val
                || ((c.value - peak_val).abs() < 1e-9 && (c.x, c.z) < (peak_x, peak_z))
            {
                peak_val = c.value;
                peak_x = c.x;
                peak_z = c.z;
            }
            min_x = min_x.min(c.x);
            max_x = max_x.max(c.x);
            min_z = min_z.min(c.z);
            max_z = max_z.max(c.z);

            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let nkey = (world.clone(), c.x + dx, c.z + dz);
                if map.contains_key(&nkey) && visited.insert(nkey.clone()) {
                    queue.push_back(nkey);
                }
            }
        }

        clusters.push((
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
        ));
    }

    clusters.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.1.cmp(&a.1))
            .then(a.0.cmp(&b.0))
            .then(a.3.cmp(&b.3))
            .then(a.4.cmp(&b.4))
    });

    let mut out = String::from("OK\n");
    for c in clusters {
        out.push_str(&format!(
            "CLUSTER\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            c.0, c.1, c.2, c.3, c.4, c.5, c.6, c.7, c.8, c.9, c.10, c.11, c.12
        ));
    }
    Ok(out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_findClusters(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let text: String = match env.get_string(&input) {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(e) => return to_java_string(&mut env, error_line(format!("input: {e}"))),
    };

    let output = match catch_unwind(AssertUnwindSafe(|| find_clusters(&text))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en findClusters"),
    };

    to_java_string(&mut env, output)
}

/// Genera un mapa de calor 2D de los chunks escaneados de un mundo.
///
/// Entrada TSV:
/// MODE<TAB>blocks|lag|entities
/// WORLD<TAB>worldName (opcional; si falta, elige el mundo con mayor actividad)
/// MAX_SIZE<TAB>usize (opcional, por defecto 15)
/// CHUNK<TAB>world<TAB>x<TAB>z<TAB>count<TAB>score<TAB>entities<TAB>tiles
///
/// Salida TSV:
/// OK
/// HEADER<TAB>world<TAB>minX<TAB>maxX<TAB>minZ<TAB>maxZ<TAB>maxVal<TAB>peakX<TAB>peakZ
/// ROW<TAB>z<TAB>asciiRow<TAB>csvLevels
/// CELL<TAB>x<TAB>z<TAB>level<TAB>value<TAB>entities<TAB>tiles
fn render_heatmap(input: &str) -> Result<String, String> {
    let mut mode = "lag".to_string();
    let mut requested_world: Option<String> = None;
    let mut max_size: i32 = 15;
    let mut by_world: BTreeMap<String, BTreeMap<(i32, i32), (f64, i64, i64)>> = BTreeMap::new();

    for (line_no, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        match parts[0] {
            "MODE" => {
                if parts.len() >= 2 {
                    mode = parts[1].to_string();
                }
            }
            "WORLD" => {
                if parts.len() >= 2 && !parts[1].is_empty() {
                    requested_world = Some(parts[1].to_string());
                }
            }
            "MAX_SIZE" => {
                if parts.len() >= 2 {
                    max_size = parts[1].parse::<i32>().unwrap_or(15).clamp(3, 31);
                }
            }
            "CHUNK" => {
                if parts.len() < 8 {
                    return Err(format!("línea {}: CHUNK incompleto", line_no + 1));
                }
                let world = parts[1].to_string();
                let x: i32 = parts[2]
                    .parse()
                    .map_err(|_| format!("línea {}: x inválido", line_no + 1))?;
                let z: i32 = parts[3]
                    .parse()
                    .map_err(|_| format!("línea {}: z inválido", line_no + 1))?;
                let count: i64 = parts[4]
                    .parse()
                    .map_err(|_| format!("línea {}: count inválido", line_no + 1))?;
                let score: f64 = parts[5]
                    .parse()
                    .map_err(|_| format!("línea {}: score inválido", line_no + 1))?;
                let entities: i64 = parts[6]
                    .parse()
                    .map_err(|_| format!("línea {}: entities inválido", line_no + 1))?;
                let tiles: i64 = parts[7]
                    .parse()
                    .map_err(|_| format!("línea {}: tiles inválido", line_no + 1))?;

                let val = match mode.as_str() {
                    "blocks" => count as f64,
                    "entities" => entities as f64,
                    _ => score,
                };

                by_world
                    .entry(world)
                    .or_default()
                    .insert((x, z), (val, entities, tiles));
            }
            _ => {}
        }
    }

    if by_world.is_empty() {
        return Err("sin chunks para generar heatmap".to_string());
    }

    let world = match requested_world {
        Some(w) => {
            if !by_world.contains_key(&w) {
                return Err(format!("el escaneo no contiene chunks del mundo {}", w));
            }
            w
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
        if val > max_val || (max_val == 0.0 && peak == (0, 0)) {
            if val > max_val {
                max_val = val;
                peak = (x, z);
            }
        }
    }

    if max_val == 0.0 {
        peak = ((min_x + max_x) / 2, (min_z + max_z) / 2);
    }

    if max_x - min_x + 1 > max_size {
        let half = max_size / 2;
        min_x = (peak.0 - half).max(min_x);
        max_x = (min_x + max_size - 1).min(max_x);
        min_x = (max_x - max_size + 1).max(min_x);
    }
    if max_z - min_z + 1 > max_size {
        let half = max_size / 2;
        min_z = (peak.1 - half).max(min_z);
        max_z = (min_z + max_size - 1).min(max_z);
        min_z = (max_z - max_size + 1).max(min_z);
    }

    let mut out = String::from("OK\n");
    out.push_str(&format!(
        "HEADER\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\n",
        world, min_x, max_x, min_z, max_z, max_val, peak.0, peak.1
    ));

    let mut cell_lines = String::new();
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
                        cell_lines.push_str(&format!(
                            "CELL\t{}\t{}\t{}\t{:.2}\t{}\t{}\n",
                            x, z, lvl, val, ent, tiles
                        ));
                    }
                }
            }
        }
        out.push_str(&format!("ROW\t{}\t{}\t{}\n", z, ascii, levels.join(",")));
    }

    out.push_str(&cell_lines);
    Ok(out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_renderHeatmap(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let text: String = match env.get_string(&input) {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(e) => return to_java_string(&mut env, error_line(format!("input: {e}"))),
    };

    let output = match catch_unwind(AssertUnwindSafe(|| render_heatmap(&text))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => error_line(e),
        Err(_) => error_line("panic en renderHeatmap"),
    };

    to_java_string(&mut env, output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_count_and_nearest() {
        let mut buf = vec![0i32; 256 * 2];
        // y=0: x=0,z=0 -> index 0; x=5,z=0 -> index 5
        buf[0] = 42;
        buf[5] = 42;
        // y=1: x=4,z=4 -> 256 + 4*16 + 4 = 324
        buf[324] = 42;

        let out = scan_ids(&buf, &[42], 0, 0, 60, 2, 0.0, 60.0, 0.0).unwrap();
        let parts: Vec<&str> = out.split('\t').collect();
        assert_eq!(parts[0], "OK");
        assert_eq!(parts[1], "3");
        assert_eq!(parts[2], "0");
        assert_eq!(parts[3], "60");
        assert_eq!(parts[4], "0");
    }

    #[test]
    fn scan_multi_target_counts_all() {
        let mut buf = vec![0i32; 256];
        buf[1] = 10;
        buf[2] = 20;
        buf[3] = 30;
        let out = scan_ids(&buf, &[10, 20], 0, 0, 0, 1, 0.0, 0.0, 0.0).unwrap();
        let parts: Vec<&str> = out.split('\t').collect();
        assert_eq!(parts[0], "OK");
        assert_eq!(parts[1], "2");
        assert_eq!(parts[2], "1");
    }

    #[test]
    fn scan_rejects_bad_size() {
        assert!(scan_ids(&[1, 2, 3], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
        assert!(scan_ids(&vec![0; 256], &[], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    }

    #[test]
    fn analyze_scores_and_totals() {
        let input = "WEIGHTS\t1\t2\t5\t3\n\
                     CHUNK\t0\t0\t0\t3\t1\n\
                     ENTITY\t0\t0\t0\tZOMBIE\t3\n\
                     TILE\t0\t0\t0\tHOPPER\t1\n\
                     CHUNK\t0\t1\t0\t10\t0\n\
                     ENTITY\t0\t1\t0\tCOW\t10\n";
        let out = analyze(input).unwrap();
        assert!(out.starts_with("OK\n"));
        assert!(out.contains("TOTAL\t13\t1"));
        assert!(out.contains("ENTITY\tZOMBIE\t3"));
        assert!(out.contains("TILE\tHOPPER\t1"));

        let first_chunk = out.lines().find(|l| l.starts_with("CHUNK\t")).unwrap();
        assert_eq!(first_chunk, "CHUNK\t0\t0\t0\t10.00\t3\t1\t1\t0");
    }

    #[test]
    fn scan_tiles_counts_and_nearest() {
        let input = "CHUNK\t0\t0\t0\t0.0\t5.0\t0.0\n\
                     TILE\t1\t64\t1\n\
                     TILE\t2\t64\t2\n\
                     CHUNK\t1\t1\t0\t0.0\t5.0\t0.0\n\
                     TILE\t20\t70\t0\n";
        let out = scan_tiles(input).unwrap();
        assert!(out.starts_with("OK\t3\t0\t1\t64\t1\t59.02"));
        assert!(out.contains("CHUNK\t0\t0\t0\t2"));
        assert!(out.contains("CHUNK\t1\t1\t0\t1"));
    }

    #[test]
    fn scan_tiles_rejects_wrong_chunk() {
        let input = "CHUNK\t0\t0\t0\t0.0\t0.0\t0.0\nTILE\t20\t64\t0\n";
        assert!(scan_tiles(input).is_err());
    }

    #[test]
    fn diff_computes_lag_deltas() {
        let input = "A_META\tlag\t25\t25\n\
                     B_META\tlag\t35\t25\n\
                     A_ENTITY\tZOMBIE\t20\n\
                     A_ENTITY\tCOW\t5\n\
                     B_ENTITY\tZOMBIE\t30\n\
                     B_ENTITY\tCOW\t5\n\
                     A_TILE\tHOPPER\t3\n\
                     B_TILE\tHOPPER\t5\n\
                     A_CHUNK\tworld\t0\t0\t0\t25.00\t25\t0\n\
                     B_CHUNK\tworld\t0\t0\t0\t35.00\t35\t0\n\
                     A_CHUNK\tworld\t1\t1\t0\t24.00\t0\t4\n\
                     B_CHUNK\tworld\t1\t1\t0\t38.00\t0\t6\n";
        let out = diff_scans(input).unwrap();
        assert!(out.starts_with("OK\n"));
        assert!(out.contains("SUMMARY\tlag\t25\t35\t10\t25\t25\t10\t2"));
        assert!(out.contains("ENTITY_DELTA\tZOMBIE\t20\t30\t10"));
        assert!(!out.contains("ENTITY_DELTA\tCOW"));
        assert!(out.contains("TILE_DELTA\tHOPPER\t3\t5\t2"));
        let first_chunk = out.lines().find(|l| l.starts_with("CHUNK_DELTA\t")).unwrap();
        assert_eq!(first_chunk, "CHUNK_DELTA\tworld\t1\t1\t24.00\t38.00\t14.00\t0\t2");
    }

    #[test]
    fn diff_rejects_incompatible_types() {
        let input = "A_META\tblocks\t7\t25\nB_META\tlag\t25\t25\n";
        assert!(diff_scans(input).is_err());
    }

    #[test]
    fn clusters_group_orthogonal_farm_chunks() {
        let input = "MODE\tlag\n\
                     CHUNK\tworld\t0\t0\t0\t25.0\t25\t0\t0\t0\n\
                     CHUNK\tworld\t1\t1\t0\t24.0\t0\t4\t2\t2\n\
                     CHUNK\tworld\t2\t1\t0\t14.0\t0\t2\t2\t0\n\
                     CHUNK\tworld\t2\t2\t0\t2.0\t0\t1\t0\t0\n";
        let out = find_clusters(input).unwrap();
        let clusters: Vec<&str> = out.lines().filter(|l| l.starts_with("CLUSTER\t")).collect();
        assert_eq!(clusters.len(), 2);
        // Cluster 1: {[1,1], [2,1], [2,2]} -> 3 chunks, score 40.0, peak [1,1]
        assert_eq!(
            clusters[0],
            "CLUSTER\tworld\t3\t40.00\t1\t1\t1\t2\t1\t2\t0\t7\t4\t2"
        );
        // Cluster 2: {[0,0]} -> 1 chunk, score 25.0
        assert_eq!(
            clusters[1],
            "CLUSTER\tworld\t1\t25.00\t0\t0\t0\t0\t0\t0\t25\t0\t0\t0"
        );
    }

    #[test]
    fn heatmap_builds_normalized_grid() {
        let input = "MODE\tlag\n\
                     WORLD\tworld\n\
                     CHUNK\tworld\t0\t0\t0\t20.0\t20\t0\n\
                     CHUNK\tworld\t1\t0\t0\t10.0\t10\t0\n\
                     CHUNK\tworld\t0\t1\t0\t0.0\t0\t0\n\
                     CHUNK\tworld\t1\t1\t0\t4.0\t4\t0\n";
        let out = render_heatmap(input).unwrap();
        assert!(out.contains("HEADER\tworld\t0\t1\t0\t1\t20.00\t0\t0"));
        assert!(out.contains("ROW\t0\t█▓\t4,3"));
        assert!(out.contains("ROW\t1\t.░\t0,1"));
        assert!(out.contains("CELL\t0\t0\t4\t20.00\t20\t0"));
    }

    #[test]
    fn heatmap_rejects_missing_world() {
        let input = "MODE\tlag\nWORLD\tnether\nCHUNK\tworld\t0\t0\t0\t10.0\t10\t0\n";
        assert!(render_heatmap(input).is_err());
    }
}
