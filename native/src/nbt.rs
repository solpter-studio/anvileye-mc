use std::collections::BTreeMap;

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_LONG: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_DOUBLE: u8 = 6;
const TAG_BYTE_ARRAY: u8 = 7;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;
const TAG_INT_ARRAY: u8 = 11;
const TAG_LONG_ARRAY: u8 = 12;

const MAX_DEPTH: usize = 96;
const MAX_PALETTE_ENTRIES: usize = 4096;

#[derive(Debug, Default)]
pub struct ChunkBlocksResult {
    pub count: i64,
    pub nearest: Option<(i32, i32, i32, f64)>,
    pub empty_sections_skipped: i64,
    pub matched_any_palette: bool,
}

#[derive(Debug, Default)]
pub struct ChunkTilesResult {
    pub tiles: i64,
    pub hoppers: i64,
    pub spawners: i64,
    pub tile_totals: BTreeMap<String, i64>,
    pub max_tile_bytes: u64,
    pub max_tile_info: Option<(String, i32, i32, i32)>,
}

#[derive(Debug, Clone)]
pub struct RawContainerHit {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub kind: String,
    pub count: i64,
    pub nested_count: i64,
}

#[derive(Debug, Default)]
pub struct ChunkEntitiesResult {
    pub entities: i64,
    pub entity_totals: BTreeMap<String, i64>,
}

pub struct NbtReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "overflow de posición NBT".to_string())?;
        if end > self.data.len() {
            return Err("NBT truncado".to_string());
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8, String> {
        Ok(self.read_u8()? as i8)
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16, String> {
        let b = self.take(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f64(&mut self) -> Result<f64, String> {
        let b = self.take(8)?;
        Ok(f64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_str(&mut self) -> Result<&'a str, String> {
        let len = self.read_u16()? as usize;
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).map_err(|_| "UTF-8 inválido en NBT".to_string())
    }

    fn skip_str(&mut self) -> Result<(), String> {
        let len = self.read_u16()? as usize;
        self.take(len)?;
        Ok(())
    }

    fn read_root_header(&mut self) -> Result<(), String> {
        let root_type = self.read_u8()?;
        if root_type != TAG_COMPOUND {
            return Err(format!("raíz NBT inválida: tag {root_type}"));
        }
        self.skip_str()
    }

    fn skip_tag(&mut self, tag: u8, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("profundidad NBT excedida".to_string());
        }
        match tag {
            TAG_END => Ok(()),
            TAG_BYTE => {
                self.take(1)?;
                Ok(())
            }
            TAG_SHORT => {
                self.take(2)?;
                Ok(())
            }
            TAG_INT | TAG_FLOAT => {
                self.take(4)?;
                Ok(())
            }
            TAG_LONG | TAG_DOUBLE => {
                self.take(8)?;
                Ok(())
            }
            TAG_BYTE_ARRAY => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err("TAG_BYTE_ARRAY negativo".to_string());
                }
                self.take(len as usize)?;
                Ok(())
            }
            TAG_STRING => self.skip_str(),
            TAG_LIST => {
                let elem_type = self.read_u8()?;
                let len = self.read_i32()?;
                self.skip_list_payload(elem_type, len, depth)
            }
            TAG_COMPOUND => {
                loop {
                    let nt = self.read_u8()?;
                    if nt == TAG_END {
                        return Ok(());
                    }
                    self.skip_str()?;
                    self.skip_tag(nt, depth + 1)?;
                }
            }
            TAG_INT_ARRAY => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err("TAG_INT_ARRAY negativo".to_string());
                }
                let bytes = (len as usize)
                    .checked_mul(4)
                    .ok_or_else(|| "overflow TAG_INT_ARRAY".to_string())?;
                self.take(bytes)?;
                Ok(())
            }
            TAG_LONG_ARRAY => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err("TAG_LONG_ARRAY negativo".to_string());
                }
                let bytes = (len as usize)
                    .checked_mul(8)
                    .ok_or_else(|| "overflow TAG_LONG_ARRAY".to_string())?;
                self.take(bytes)?;
                Ok(())
            }
            other => Err(format!("tag NBT desconocido: {other}")),
        }
    }

    fn skip_list_payload(&mut self, elem_type: u8, len: i32, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("profundidad NBT excedida".to_string());
        }
        if len <= 0 {
            return Ok(());
        }
        let count = len as usize;
        match elem_type {
            TAG_END => Ok(()),
            TAG_BYTE => {
                self.take(count)?;
                Ok(())
            }
            TAG_SHORT => {
                let bytes = count
                    .checked_mul(2)
                    .ok_or_else(|| "overflow lista NBT".to_string())?;
                self.take(bytes)?;
                Ok(())
            }
            TAG_INT | TAG_FLOAT => {
                let bytes = count
                    .checked_mul(4)
                    .ok_or_else(|| "overflow lista NBT".to_string())?;
                self.take(bytes)?;
                Ok(())
            }
            TAG_LONG | TAG_DOUBLE => {
                let bytes = count
                    .checked_mul(8)
                    .ok_or_else(|| "overflow lista NBT".to_string())?;
                self.take(bytes)?;
                Ok(())
            }
            _ => {
                for _ in 0..count {
                    self.skip_tag(elem_type, depth + 1)?;
                }
                Ok(())
            }
        }
    }
}

pub fn normalize_block_id(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.contains(':') {
        trimmed
    } else {
        format!("minecraft:{trimmed}")
    }
}

pub fn normalize_entity_id(raw: &str) -> String {
    let s = raw.trim();
    let stripped = s
        .strip_prefix("minecraft:")
        .or_else(|| s.strip_prefix("MINECRAFT:"))
        .unwrap_or(s);
    stripped.to_ascii_uppercase()
}

pub fn normalize_tile_id(raw: &str) -> String {
    let norm = normalize_entity_id(raw);
    if norm == "MOB_SPAWNER" {
        "SPAWNER".to_string()
    } else {
        norm
    }
}

/// Escanea bloques objetivo dentro de un chunk Anvil 1.18+ directamente desde sus bytes NBT.
#[allow(clippy::too_many_arguments)]
pub fn parse_chunk_blocks(
    data: &[u8],
    targets: &[String],
    cx: i32,
    cz: i32,
    y_min: i32,
    y_max: i32,
    ox: f64,
    oy: f64,
    oz: f64,
) -> Result<ChunkBlocksResult, String> {
    if y_min > y_max {
        return Ok(ChunkBlocksResult::default());
    }
    let ox = if ox.is_finite() { ox } else { 0.0 };
    let oy = if oy.is_finite() { oy } else { 64.0 };
    let oz = if oz.is_finite() { oz } else { 0.0 };
    let mut r = NbtReader::new(data);
    r.read_root_header()?;

    let mut out = ChunkBlocksResult::default();
    let mut best_dist_sq = f64::INFINITY;
    let mut best_coord: Option<(i32, i32, i32)> = None;

    scan_chunk_compound(
        &mut r,
        targets,
        cx,
        cz,
        y_min,
        y_max,
        ox,
        oy,
        oz,
        &mut out,
        &mut best_dist_sq,
        &mut best_coord,
        0,
    )?;

    if let Some((x, y, z)) = best_coord {
        out.nearest = Some((x, y, z, best_dist_sq.sqrt()));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn scan_chunk_compound(
    r: &mut NbtReader<'_>,
    targets: &[String],
    cx: i32,
    cz: i32,
    y_min: i32,
    y_max: i32,
    ox: f64,
    oy: f64,
    oz: f64,
    out: &mut ChunkBlocksResult,
    best_dist_sq: &mut f64,
    best_coord: &mut Option<(i32, i32, i32)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("sections", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    parse_section(
                        r,
                        targets,
                        cx,
                        cz,
                        y_min,
                        y_max,
                        ox,
                        oy,
                        oz,
                        out,
                        best_dist_sq,
                        best_coord,
                        depth + 1,
                    )?;
                }
            }
            ("Level", TAG_COMPOUND) => {
                scan_chunk_compound(
                    r,
                    targets,
                    cx,
                    cz,
                    y_min,
                    y_max,
                    ox,
                    oy,
                    oz,
                    out,
                    best_dist_sq,
                    best_coord,
                    depth + 1,
                )?;
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_section<'a>(
    r: &mut NbtReader<'a>,
    targets: &[String],
    cx: i32,
    cz: i32,
    y_min: i32,
    y_max: i32,
    ox: f64,
    oy: f64,
    oz: f64,
    out: &mut ChunkBlocksResult,
    best_dist_sq: &mut f64,
    best_coord: &mut Option<(i32, i32, i32)>,
    depth: usize,
) -> Result<(), String> {
    let mut section_y: Option<i8> = None;
    let mut block_states_slice: Option<&'a [u8]> = None;

    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("Y", TAG_BYTE) => {
                section_y = Some(r.read_i8()?);
            }
            ("block_states", TAG_COMPOUND) => {
                let start = r.pos;
                r.skip_tag(TAG_COMPOUND, depth + 1)?;
                block_states_slice = Some(&r.data[start..r.pos]);
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }

    let (Some(sy), Some(bs_bytes)) = (section_y, block_states_slice) else {
        return Ok(());
    };
    let sec_y_min = (sy as i32) * 16;
    let sec_y_max = sec_y_min + 15;
    if sec_y_max < y_min || sec_y_min > y_max {
        return Ok(());
    }

    let lo_y = (y_min.max(sec_y_min) - sec_y_min) as usize;
    let hi_y = (y_max.min(sec_y_max) - sec_y_min) as usize;

    let mut bs = NbtReader::new(bs_bytes);
    let mut palette_matches: Vec<bool> = Vec::new();
    let mut data_longs: Option<(&[u8], usize)> = None;

    loop {
        let nt = bs.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = bs.read_str()?;
        match (name, nt) {
            ("palette", TAG_LIST) => {
                let elem_type = bs.read_u8()?;
                let len = bs.read_i32()?;
                if len <= 0 {
                    continue;
                }
                let count = len as usize;
                if count > MAX_PALETTE_ENTRIES {
                    return Err(format!("palette demasiado grande: {count}"));
                }
                palette_matches.clear();
                // MC 26.3+ (DataVersion 5023+) usa TAG_LIST(TAG_STRING) cuando todos los estados son por defecto,
                // o TAG_LIST(TAG_COMPOUND) heterogéneo con clave "" (default) / "id" (con propiedades),
                // mientras MC 1.18-26.2 usa TAG_LIST(TAG_COMPOUND) con clave "Name".
                if elem_type == TAG_STRING {
                    palette_matches.reserve(count);
                    for _ in 0..count {
                        let block_name = bs.read_str()?;
                        palette_matches.push(matches_item_target(block_name, targets));
                    }
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    bs.skip_list_payload(elem_type, len, depth + 2)?;
                    continue;
                }
                palette_matches.reserve(count);
                for _ in 0..count {
                    let mut matched = false;
                    loop {
                        let pt = bs.read_u8()?;
                        if pt == TAG_END {
                            break;
                        }
                        let pname = bs.read_str()?;
                        if matches!(pname, "Name" | "id" | "") && pt == TAG_STRING {
                            let block_name = bs.read_str()?;
                            matched = matches_item_target(block_name, targets);
                        } else {
                            bs.skip_tag(pt, depth + 3)?;
                        }
                    }
                    palette_matches.push(matched);
                }
            }
            ("data", TAG_LONG_ARRAY) => {
                let len = bs.read_i32()?;
                if len < 0 {
                    return Err("block_states.data negativo".to_string());
                }
                let n = len as usize;
                let byte_len = n
                    .checked_mul(8)
                    .ok_or_else(|| "overflow block_states.data".to_string())?;
                let bytes = bs.take(byte_len)?;
                data_longs = Some((bytes, n));
            }
            _ => bs.skip_tag(nt, depth + 2)?,
        }
    }

    if palette_matches.is_empty() || !palette_matches.iter().any(|&m| m) {
        out.empty_sections_skipped += 1;
        return Ok(());
    }
    out.matched_any_palette = true;

    let base_x = cx.saturating_mul(16);
    let base_z = cz.saturating_mul(16);

    // Sección homogénea (palette de 1 solo bloque): conteo y más cercano en O(1).
    if palette_matches.len() == 1 {
        let layers = (hi_y - lo_y + 1) as i64;
        out.count += 256 * layers;
        let nx = ox.round().clamp(base_x as f64, (base_x + 15) as f64) as i32;
        let ny = oy
            .round()
            .clamp((sec_y_min + lo_y as i32) as f64, (sec_y_min + hi_y as i32) as f64)
            as i32;
        let nz = oz.round().clamp(base_z as f64, (base_z + 15) as f64) as i32;
        update_nearest(nx, ny, nz, ox, oy, oz, best_dist_sq, best_coord);
        return Ok(());
    }

    let Some((raw_bytes, long_count)) = data_longs else {
        return Err("sección multi-palette sin array data".to_string());
    };

    let bits = bits_per_entry(palette_matches.len());
    let per_long = 64 / bits;
    let mask = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };

    let mut cached_idx = usize::MAX;
    let mut cached_word = 0u64;

    for ly in lo_y..=hi_y {
        let wy = sec_y_min + ly as i32;
        let y_off = ly << 8;
        for lz in 0..16usize {
            let wz = base_z + lz as i32;
            let yz_off = y_off | (lz << 4);
            for lx in 0..16usize {
                let idx = yz_off | lx;
                let long_idx = idx / per_long;
                if long_idx >= long_count {
                    return Err("block_states.data truncado".to_string());
                }
                if long_idx != cached_idx {
                    let b = &raw_bytes[long_idx * 8..long_idx * 8 + 8];
                    cached_word = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
                    cached_idx = long_idx;
                }
                let bit_off = (idx % per_long) * bits;
                let p_idx = ((cached_word >> bit_off) & mask) as usize;
                if p_idx < palette_matches.len() && palette_matches[p_idx] {
                    out.count += 1;
                    let wx = base_x + lx as i32;
                    update_nearest(wx, wy, wz, ox, oy, oz, best_dist_sq, best_coord);
                }
            }
        }
    }

    Ok(())
}

fn bits_per_entry(palette_len: usize) -> usize {
    if palette_len <= 16 {
        return 4;
    }
    let needed = (usize::BITS - (palette_len - 1).leading_zeros()) as usize;
    needed.max(4)
}

#[allow(clippy::too_many_arguments)]
fn update_nearest(
    x: i32,
    y: i32,
    z: i32,
    ox: f64,
    oy: f64,
    oz: f64,
    best_dist_sq: &mut f64,
    best_coord: &mut Option<(i32, i32, i32)>,
) {
    let dx = (x as f64) - ox;
    let dy = (y as f64) - oy;
    let dz = (z as f64) - oz;
    let d2 = dx * dx + dy * dy + dz * dz;
    let better = d2 < *best_dist_sq
        || ((d2 - *best_dist_sq).abs() < 1e-12
            && best_coord.map_or(true, |cur| (x, y, z) < cur));
    if better {
        *best_dist_sq = d2;
        *best_coord = Some((x, y, z));
    }
}

/// Extrae `block_entities` de un chunk Anvil saltando `sections` y resto de campos.
pub fn parse_chunk_block_entities(data: &[u8]) -> Result<ChunkTilesResult, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = ChunkTilesResult::default();
    scan_tiles_compound(&mut r, &mut out, 0)?;
    Ok(out)
}

fn scan_tiles_compound(
    r: &mut NbtReader<'_>,
    out: &mut ChunkTilesResult,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("block_entities" | "TileEntities", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    let tile_start = r.pos;
                    let mut id_found: Option<String> = None;
                    let mut tx = 0i32;
                    let mut ty = 0i32;
                    let mut tz = 0i32;
                    loop {
                        let bt = r.read_u8()?;
                        if bt == TAG_END {
                            break;
                        }
                        let bname = r.read_str()?;
                        match (bname, bt) {
                            ("id", TAG_STRING) => {
                                id_found = Some(normalize_tile_id(r.read_str()?));
                            }
                            ("x", TAG_INT) => tx = r.read_i32()?,
                            ("y", TAG_INT) => ty = r.read_i32()?,
                            ("z", TAG_INT) => tz = r.read_i32()?,
                            _ => r.skip_tag(bt, depth + 2)?,
                        }
                    }
                    let tile_bytes = (r.pos - tile_start) as u64;
                    if let Some(tid) = id_found {
                        if tile_bytes > out.max_tile_bytes {
                            out.max_tile_bytes = tile_bytes;
                            out.max_tile_info = Some((tid.clone(), tx, ty, tz));
                        }
                        out.tiles += 1;
                        if tid == "HOPPER" {
                            out.hoppers += 1;
                        } else if tid == "SPAWNER" {
                            out.spawners += 1;
                        }
                        *out.tile_totals.entry(tid).or_insert(0) += 1;
                    }
                }
            }
            ("Level", TAG_COMPOUND) => {
                scan_tiles_compound(r, out, depth + 1)?;
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

/// Extrae `Entities` (incluidos `Passengers` anidados) de un chunk de `entities/r.x.z.mca`.
pub fn parse_chunk_entities(
    data: &[u8],
    filter_upper: Option<&str>,
) -> Result<ChunkEntitiesResult, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = ChunkEntitiesResult::default();
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        if name == "Entities" && nt == TAG_LIST {
            read_entity_list(&mut r, filter_upper, &mut out, 1)?;
        } else {
            r.skip_tag(nt, 1)?;
        }
    }
    Ok(out)
}

fn read_entity_list(
    r: &mut NbtReader<'_>,
    filter_upper: Option<&str>,
    out: &mut ChunkEntitiesResult,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en Entities".to_string());
    }
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        let mut id_found: Option<String> = None;
        loop {
            let et = r.read_u8()?;
            if et == TAG_END {
                break;
            }
            let ename = r.read_str()?;
            match (ename, et) {
                ("id", TAG_STRING) => {
                    id_found = Some(normalize_entity_id(r.read_str()?));
                }
                ("Passengers", TAG_LIST) => {
                    read_entity_list(r, filter_upper, out, depth + 1)?;
                }
                _ => r.skip_tag(et, depth + 1)?,
            }
        }
        if let Some(eid) = id_found {
            if filter_upper.map_or(true, |f| f == eid) {
                out.entities += 1;
                *out.entity_totals.entry(eid).or_insert(0) += 1;
            }
        }
    }
    Ok(())
}

fn matches_item_target(raw_id: &str, targets: &[String]) -> bool {
    targets.iter().any(|t| {
        t.eq_ignore_ascii_case(raw_id)
            || (!raw_id.contains(':')
                && t.eq_ignore_ascii_case(&format!("minecraft:{raw_id}")))
    })
}

/// Busca ítems objetivo dentro de todos los `block_entities` de un chunk
/// (cofres, barrels, hoppers, shulkers, bundles, hornos, macetas, atriles, etc.).
pub fn parse_chunk_block_entity_items(
    data: &[u8],
    targets: &[String],
    min_count: i64,
) -> Result<Vec<RawContainerHit>, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut hits = Vec::new();
    scan_block_entity_items_compound(&mut r, targets, min_count.max(1), &mut hits, 0)?;
    Ok(hits)
}

fn scan_block_entity_items_compound(
    r: &mut NbtReader<'_>,
    targets: &[String],
    min_count: i64,
    hits: &mut Vec<RawContainerHit>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("block_entities" | "TileEntities", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    let mut kind = String::new();
                    let mut x = 0i32;
                    let mut y = 0i32;
                    let mut z = 0i32;
                    let mut direct = 0i64;
                    let mut nested = 0i64;
                    loop {
                        let bt = r.read_u8()?;
                        if bt == TAG_END {
                            break;
                        }
                        let bname = r.read_str()?;
                        match (bname, bt) {
                            ("id", TAG_STRING) => kind = normalize_tile_id(r.read_str()?),
                            ("x", TAG_INT) => x = r.read_i32()?,
                            ("y", TAG_INT) => y = r.read_i32()?,
                            ("z", TAG_INT) => z = r.read_i32()?,
                            ("Items", TAG_LIST) => {
                                let (d, n) =
                                    scan_item_list(r, targets, false, depth + 2)?;
                                direct = direct.saturating_add(d);
                                nested = nested.saturating_add(n);
                            }
                            ("item" | "RecordItem" | "Book", TAG_COMPOUND) => {
                                let (d, n) =
                                    scan_item_stack(r, targets, false, depth + 2)?;
                                direct = direct.saturating_add(d);
                                nested = nested.saturating_add(n);
                            }
                            _ => r.skip_tag(bt, depth + 2)?,
                        }
                    }
                    let total = direct.saturating_add(nested);
                    if total >= min_count {
                        hits.push(RawContainerHit {
                            x,
                            y,
                            z,
                            kind: if kind.is_empty() {
                                "CONTAINER".to_string()
                            } else {
                                kind
                            },
                            count: total,
                            nested_count: nested,
                        });
                    }
                }
            }
            ("Level", TAG_COMPOUND) => {
                scan_block_entity_items_compound(r, targets, min_count, hits, depth + 1)?;
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

/// Busca ítems objetivo en entidades de `entities/r.x.z.mca`
/// (chest_minecart, hopper_minecart, chest_boat, donkey/mule, item_frame, items tirados, equipamiento).
pub fn parse_chunk_entity_items(
    data: &[u8],
    targets: &[String],
    min_count: i64,
) -> Result<Vec<RawContainerHit>, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut hits = Vec::new();
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        if name == "Entities" && nt == TAG_LIST {
            scan_entity_items_list(&mut r, targets, min_count.max(1), &mut hits, 1)?;
        } else {
            r.skip_tag(nt, 1)?;
        }
    }
    Ok(hits)
}

fn scan_entity_items_list(
    r: &mut NbtReader<'_>,
    targets: &[String],
    min_count: i64,
    hits: &mut Vec<RawContainerHit>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en Entities".to_string());
    }
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        scan_single_entity_items(r, targets, min_count, hits, depth + 1)?;
    }
    Ok(())
}

fn scan_single_entity_items(
    r: &mut NbtReader<'_>,
    targets: &[String],
    min_count: i64,
    hits: &mut Vec<RawContainerHit>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en entidad".to_string());
    }
    let mut kind = String::new();
    let mut pos = (0i32, 0i32, 0i32);
    let mut direct = 0i64;
    let mut nested = 0i64;
    loop {
        let et = r.read_u8()?;
        if et == TAG_END {
            break;
        }
        let ename = r.read_str()?;
        match (ename, et) {
            ("id", TAG_STRING) => kind = normalize_entity_id(r.read_str()?),
            ("Pos", TAG_LIST) => {
                let pt = r.read_u8()?;
                let plen = r.read_i32()?;
                if pt == TAG_DOUBLE && plen == 3 {
                    let px = r.read_f64()?;
                    let py = r.read_f64()?;
                    let pz = r.read_f64()?;
                    if px.is_finite() && py.is_finite() && pz.is_finite() {
                        pos = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
                    }
                } else if plen > 0 {
                    r.skip_list_payload(pt, plen, depth + 1)?;
                }
            }
            ("Items" | "HandItems" | "ArmorItems" | "Inventory", TAG_LIST) => {
                let (d, n) = scan_item_list(r, targets, false, depth + 1)?;
                direct = direct.saturating_add(d);
                nested = nested.saturating_add(n);
            }
            ("Item" | "item" | "body_armor_item" | "SaddleItem", TAG_COMPOUND) => {
                let (d, n) = scan_item_stack(r, targets, false, depth + 1)?;
                direct = direct.saturating_add(d);
                nested = nested.saturating_add(n);
            }
            ("equipment", TAG_COMPOUND) => {
                loop {
                    let st = r.read_u8()?;
                    if st == TAG_END {
                        break;
                    }
                    let _slot_name = r.read_str()?;
                    if st == TAG_COMPOUND {
                        let (d, n) = scan_item_stack(r, targets, false, depth + 2)?;
                        direct = direct.saturating_add(d);
                        nested = nested.saturating_add(n);
                    } else {
                        r.skip_tag(st, depth + 2)?;
                    }
                }
            }
            ("Passengers", TAG_LIST) => {
                scan_entity_items_list(r, targets, min_count, hits, depth + 1)?;
            }
            _ => r.skip_tag(et, depth + 1)?,
        }
    }
    let total = direct.saturating_add(nested);
    if total >= min_count {
        hits.push(RawContainerHit {
            x: pos.0,
            y: pos.1,
            z: pos.2,
            kind: format!(
                "ENTITY:{}",
                if kind.is_empty() { "UNKNOWN" } else { &kind }
            ),
            count: total,
            nested_count: nested,
        });
    }
    Ok(())
}

fn scan_item_list(
    r: &mut NbtReader<'_>,
    targets: &[String],
    nested: bool,
    depth: usize,
) -> Result<(i64, i64), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en lista de ítems".to_string());
    }
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok((0, 0));
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok((0, 0));
    }
    let mut direct = 0i64;
    let mut nested_sum = 0i64;
    for _ in 0..(len as usize) {
        let (d, n) = scan_item_stack(r, targets, nested, depth + 1)?;
        direct = direct.saturating_add(d);
        nested_sum = nested_sum.saturating_add(n);
    }
    Ok((direct, nested_sum))
}

/// Decodifica un ItemStack NBT (MC 1.20.5+ Data Components y legado pre-1.20.5),
/// entrando recursivamente en shulker boxes (`minecraft:container`) y bundles (`minecraft:bundle_contents`).
fn scan_item_stack(
    r: &mut NbtReader<'_>,
    targets: &[String],
    nested: bool,
    depth: usize,
) -> Result<(i64, i64), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en ItemStack".to_string());
    }
    let mut item_id: Option<&str> = None;
    let mut stack_count: i64 = 1;
    let mut inner_total: i64 = 0;

    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("id", TAG_STRING) => item_id = Some(r.read_str()?),
            ("count", TAG_INT) => stack_count = (r.read_i32()? as i64).max(0),
            ("Count", TAG_BYTE) => stack_count = (r.read_i8()? as i64).max(0),
            ("components", TAG_COMPOUND) => {
                inner_total = inner_total.saturating_add(scan_item_components(r, targets, depth + 1)?);
            }
            ("tag", TAG_COMPOUND) => {
                inner_total = inner_total.saturating_add(scan_legacy_item_tag(r, targets, depth + 1)?);
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }

    let mut direct = 0i64;
    let mut nested_sum = 0i64;

    if let Some(id) = item_id {
        if stack_count > 0 && matches_item_target(id, targets) {
            if nested {
                nested_sum = nested_sum.saturating_add(stack_count);
            } else {
                direct = direct.saturating_add(stack_count);
            }
        }
    }
    // Si un contenedor (shulker/bundle) está apilado >1 (ilegal/dupe), multiplica su contenido.
    if inner_total > 0 && stack_count > 0 {
        nested_sum = nested_sum.saturating_add(inner_total.saturating_mul(stack_count));
    }

    Ok((direct, nested_sum))
}

fn scan_item_components(
    r: &mut NbtReader<'_>,
    targets: &[String],
    depth: usize,
) -> Result<i64, String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en components".to_string());
    }
    let mut inner = 0i64;
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(inner);
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("minecraft:container" | "container", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth + 1)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    loop {
                        let st = r.read_u8()?;
                        if st == TAG_END {
                            break;
                        }
                        let sname = r.read_str()?;
                        if sname == "item" && st == TAG_COMPOUND {
                            let (d, n) = scan_item_stack(r, targets, true, depth + 3)?;
                            inner = inner.saturating_add(d).saturating_add(n);
                        } else {
                            r.skip_tag(st, depth + 3)?;
                        }
                    }
                }
            }
            (
                "minecraft:bundle_contents"
                | "bundle_contents"
                | "minecraft:charged_projectiles"
                | "charged_projectiles",
                TAG_LIST,
            ) => {
                let (d, n) = scan_item_list(r, targets, true, depth + 1)?;
                inner = inner.saturating_add(d).saturating_add(n);
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

fn scan_legacy_item_tag(
    r: &mut NbtReader<'_>,
    targets: &[String],
    depth: usize,
) -> Result<i64, String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en tag legado".to_string());
    }
    let mut inner = 0i64;
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(inner);
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("BlockEntityTag", TAG_COMPOUND) => {
                inner = inner.saturating_add(scan_legacy_item_tag(r, targets, depth + 1)?);
            }
            ("Items", TAG_LIST) => {
                let (d, n) = scan_item_list(r, targets, true, depth + 1)?;
                inner = inner.saturating_add(d).saturating_add(n);
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

// ============================================================================
// Escaneo de playerdata/<uuid>.dat (Inventory, EnderItems, equipment)
// ============================================================================

#[derive(Debug, Default)]
pub struct PlayerItemsResult {
    pub dimension: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub inv_count: i64,
    pub inv_nested: i64,
    pub ender_count: i64,
    pub ender_nested: i64,
}

pub fn parse_player_items(
    data: &[u8],
    targets: &[String],
) -> Result<PlayerItemsResult, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = PlayerItemsResult::default();
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("Dimension", TAG_STRING) => out.dimension = r.read_str()?.to_string(),
            ("Pos", TAG_LIST) => {
                let pt = r.read_u8()?;
                let plen = r.read_i32()?;
                if pt == TAG_DOUBLE && plen == 3 {
                    let px = r.read_f64()?;
                    let py = r.read_f64()?;
                    let pz = r.read_f64()?;
                    if px.is_finite() && py.is_finite() && pz.is_finite() {
                        out.x = px.floor() as i32;
                        out.y = py.floor() as i32;
                        out.z = pz.floor() as i32;
                    }
                } else if plen > 0 {
                    r.skip_list_payload(pt, plen, 1)?;
                }
            }
            ("Inventory", TAG_LIST) => {
                let (d, n) = scan_item_list(&mut r, targets, false, 2)?;
                out.inv_count = out.inv_count.saturating_add(d).saturating_add(n);
                out.inv_nested = out.inv_nested.saturating_add(n);
            }
            ("EnderItems", TAG_LIST) => {
                let (d, n) = scan_item_list(&mut r, targets, false, 2)?;
                out.ender_count = out.ender_count.saturating_add(d).saturating_add(n);
                out.ender_nested = out.ender_nested.saturating_add(n);
            }
            ("equipment", TAG_COMPOUND) => {
                loop {
                    let st = r.read_u8()?;
                    if st == TAG_END {
                        break;
                    }
                    let _slot = r.read_str()?;
                    if st == TAG_COMPOUND {
                        let (d, n) = scan_item_stack(&mut r, targets, false, 3)?;
                        out.inv_count = out.inv_count.saturating_add(d).saturating_add(n);
                        out.inv_nested = out.inv_nested.saturating_add(n);
                    } else {
                        r.skip_tag(st, 3)?;
                    }
                }
            }
            ("RootVehicle", TAG_COMPOUND) => {
                // Jugadores desconectados montados en burro/mula/llama/chest_boat
                loop {
                    let vt = r.read_u8()?;
                    if vt == TAG_END {
                        break;
                    }
                    let vname = r.read_str()?;
                    if vname == "Entity" && vt == TAG_COMPOUND {
                        let mut v_hits = Vec::new();
                        scan_single_entity_items(&mut r, targets, 1, &mut v_hits, 3)?;
                        for vh in v_hits {
                            out.inv_count = out.inv_count.saturating_add(vh.count);
                            out.inv_nested = out.inv_nested.saturating_add(vh.count);
                        }
                    } else {
                        r.skip_tag(vt, 3)?;
                    }
                }
            }
            _ => r.skip_tag(nt, 1)?,
        }
    }
    Ok(out)
}

// ============================================================================
// Auditoría de ítems ilegales, stacks imposibles y encantamientos fuera de rango
// ============================================================================

#[derive(Debug, Clone)]
pub struct AuditRules<'a> {
    pub banned_items: &'a [String],
    pub flag_spawn_eggs: bool,
    pub max_potion_amplifier: i32,
}

#[derive(Debug, Clone)]
pub struct RawAuditIssue {
    pub severity: &'static str,
    pub category: &'static str,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub detail: String,
}

#[derive(Debug, Default)]
pub struct PlayerAuditResult {
    pub dimension: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub issues: Vec<RawAuditIssue>,
}

pub fn parse_chunk_block_entity_audit(
    data: &[u8],
    rules: &AuditRules<'_>,
) -> Result<Vec<RawAuditIssue>, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = Vec::new();
    scan_be_audit_compound(&mut r, rules, &mut out, 0)?;
    Ok(out)
}

fn scan_be_audit_compound(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    out: &mut Vec<RawAuditIssue>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("block_entities" | "TileEntities", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    let mut kind = String::new();
                    let mut x = 0i32;
                    let mut y = 0i32;
                    let mut z = 0i32;
                    let mut local: Vec<(&'static str, &'static str, String)> = Vec::new();
                    loop {
                        let bt = r.read_u8()?;
                        if bt == TAG_END {
                            break;
                        }
                        let bname = r.read_str()?;
                        match (bname, bt) {
                            ("id", TAG_STRING) => kind = normalize_tile_id(r.read_str()?),
                            ("x", TAG_INT) => x = r.read_i32()?,
                            ("y", TAG_INT) => y = r.read_i32()?,
                            ("z", TAG_INT) => z = r.read_i32()?,
                            ("Items", TAG_LIST) => {
                                audit_item_list(r, rules, false, &mut local, depth + 2)?;
                            }
                            ("item" | "RecordItem" | "Book", TAG_COMPOUND) => {
                                audit_item_stack(r, rules, false, &mut local, depth + 2)?;
                            }
                            _ => r.skip_tag(bt, depth + 2)?,
                        }
                    }
                    let ckind = if kind.is_empty() {
                        "CONTAINER".to_string()
                    } else {
                        kind
                    };
                    for (sev, cat, det) in local {
                        out.push(RawAuditIssue {
                            severity: sev,
                            category: cat,
                            x,
                            y,
                            z,
                            detail: format!("{ckind} ({x},{y},{z}): {det}"),
                        });
                    }
                }
            }
            ("Level", TAG_COMPOUND) => scan_be_audit_compound(r, rules, out, depth + 1)?,
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

pub fn parse_chunk_entity_audit(
    data: &[u8],
    rules: &AuditRules<'_>,
) -> Result<Vec<RawAuditIssue>, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = Vec::new();
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        if name == "Entities" && nt == TAG_LIST {
            scan_entity_audit_list(&mut r, rules, &mut out, 1)?;
        } else {
            r.skip_tag(nt, 1)?;
        }
    }
    Ok(out)
}

fn scan_entity_audit_list(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    out: &mut Vec<RawAuditIssue>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en Entities".to_string());
    }
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        scan_single_entity_audit(r, rules, out, depth + 1)?;
    }
    Ok(())
}

fn scan_single_entity_audit(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    out: &mut Vec<RawAuditIssue>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en audit de entidad".to_string());
    }
    let mut kind = String::new();
    let mut pos = (0i32, 0i32, 0i32);
    let mut local: Vec<(&'static str, &'static str, String)> = Vec::new();
    loop {
        let et = r.read_u8()?;
        if et == TAG_END {
            break;
        }
        let ename = r.read_str()?;
        match (ename, et) {
            ("id", TAG_STRING) => kind = normalize_entity_id(r.read_str()?),
            ("Pos", TAG_LIST) => {
                let pt = r.read_u8()?;
                let plen = r.read_i32()?;
                if pt == TAG_DOUBLE && plen == 3 {
                    let px = r.read_f64()?;
                    let py = r.read_f64()?;
                    let pz = r.read_f64()?;
                    if px.is_finite() && py.is_finite() && pz.is_finite() {
                        pos = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
                    }
                } else if plen > 0 {
                    r.skip_list_payload(pt, plen, depth + 1)?;
                }
            }
            ("Items" | "HandItems" | "ArmorItems" | "Inventory", TAG_LIST) => {
                audit_item_list(r, rules, false, &mut local, depth + 1)?;
            }
            ("Item" | "item" | "body_armor_item" | "SaddleItem", TAG_COMPOUND) => {
                audit_item_stack(r, rules, false, &mut local, depth + 1)?;
            }
            ("equipment", TAG_COMPOUND) => {
                loop {
                    let st = r.read_u8()?;
                    if st == TAG_END {
                        break;
                    }
                    let _slot = r.read_str()?;
                    if st == TAG_COMPOUND {
                        audit_item_stack(r, rules, false, &mut local, depth + 2)?;
                    } else {
                        r.skip_tag(st, depth + 2)?;
                    }
                }
            }
            ("Passengers", TAG_LIST) => {
                scan_entity_audit_list(r, rules, out, depth + 1)?;
            }
            _ => r.skip_tag(et, depth + 1)?,
        }
    }
    let ckind = format!(
        "ENTITY:{}",
        if kind.is_empty() { "UNKNOWN" } else { &kind }
    );
    for (sev, cat, det) in local {
        out.push(RawAuditIssue {
            severity: sev,
            category: cat,
            x: pos.0,
            y: pos.1,
            z: pos.2,
            detail: format!("{ckind} ({},{},{}): {det}", pos.0, pos.1, pos.2),
        });
    }
    Ok(())
}

pub fn parse_player_audit(
    data: &[u8],
    player_label: &str,
    rules: &AuditRules<'_>,
) -> Result<PlayerAuditResult, String> {
    let mut r = NbtReader::new(data);
    r.read_root_header()?;
    let mut out = PlayerAuditResult::default();
    let mut inv_issues: Vec<(&'static str, &'static str, String)> = Vec::new();
    let mut ender_issues: Vec<(&'static str, &'static str, String)> = Vec::new();

    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("Dimension", TAG_STRING) => out.dimension = r.read_str()?.to_string(),
            ("Pos", TAG_LIST) => {
                let pt = r.read_u8()?;
                let plen = r.read_i32()?;
                if pt == TAG_DOUBLE && plen == 3 {
                    let px = r.read_f64()?;
                    let py = r.read_f64()?;
                    let pz = r.read_f64()?;
                    if px.is_finite() && py.is_finite() && pz.is_finite() {
                        out.x = px.floor() as i32;
                        out.y = py.floor() as i32;
                        out.z = pz.floor() as i32;
                    }
                } else if plen > 0 {
                    r.skip_list_payload(pt, plen, 1)?;
                }
            }
            ("Inventory", TAG_LIST) => {
                audit_item_list(&mut r, rules, false, &mut inv_issues, 2)?;
            }
            ("EnderItems", TAG_LIST) => {
                audit_item_list(&mut r, rules, false, &mut ender_issues, 2)?;
            }
            ("equipment", TAG_COMPOUND) => {
                loop {
                    let st = r.read_u8()?;
                    if st == TAG_END {
                        break;
                    }
                    let _slot = r.read_str()?;
                    if st == TAG_COMPOUND {
                        audit_item_stack(&mut r, rules, false, &mut inv_issues, 3)?;
                    } else {
                        r.skip_tag(st, 3)?;
                    }
                }
            }
            ("RootVehicle", TAG_COMPOUND) => {
                loop {
                    let vt = r.read_u8()?;
                    if vt == TAG_END {
                        break;
                    }
                    let vname = r.read_str()?;
                    if vname == "Entity" && vt == TAG_COMPOUND {
                        let mut vehicle_issues = Vec::new();
                        scan_single_entity_audit(&mut r, rules, &mut vehicle_issues, 3)?;
                        for vi in vehicle_issues {
                            inv_issues.push((vi.severity, vi.category, format!("RootVehicle {}", vi.detail)));
                        }
                    } else {
                        r.skip_tag(vt, 3)?;
                    }
                }
            }
            _ => r.skip_tag(nt, 1)?,
        }
    }

    for (sev, cat, det) in inv_issues {
        out.issues.push(RawAuditIssue {
            severity: sev,
            category: cat,
            x: out.x,
            y: out.y,
            z: out.z,
            detail: format!("PLAYER {player_label} (Inventory): {det}"),
        });
    }
    for (sev, cat, det) in ender_issues {
        out.issues.push(RawAuditIssue {
            severity: sev,
            category: cat,
            x: out.x,
            y: out.y,
            z: out.z,
            detail: format!("PLAYER {player_label} (EnderChest): {det}"),
        });
    }
    Ok(out)
}

fn audit_item_list(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    nested: bool,
    out: &mut Vec<(&'static str, &'static str, String)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en auditoría".to_string());
    }
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        audit_item_stack(r, rules, nested, out, depth + 1)?;
    }
    Ok(())
}

fn audit_item_stack(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    nested: bool,
    out: &mut Vec<(&'static str, &'static str, String)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en ItemStack".to_string());
    }
    let mut item_id: Option<String> = None;
    let mut stack_count: i64 = 1;
    let mut applied_enchants: Vec<(String, i32)> = Vec::new();
    let mut stored_enchants: Vec<(String, i32)> = Vec::new();
    let mut max_potion_amp: Option<(String, i32)> = None;

    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            break;
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("id", TAG_STRING) => item_id = Some(normalize_block_id(r.read_str()?)),
            ("count", TAG_INT) => stack_count = r.read_i32()? as i64,
            ("Count", TAG_BYTE) => stack_count = r.read_i8()? as i64,
            ("components", TAG_COMPOUND) => {
                audit_item_components(
                    r,
                    rules,
                    &mut applied_enchants,
                    &mut stored_enchants,
                    &mut max_potion_amp,
                    out,
                    depth + 1,
                )?;
            }
            ("tag", TAG_COMPOUND) => {
                audit_legacy_tag(
                    r,
                    rules,
                    &mut applied_enchants,
                    &mut stored_enchants,
                    &mut max_potion_amp,
                    out,
                    depth + 1,
                )?;
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }

    let Some(id) = item_id else {
        return Ok(());
    };
    let nest_tag = if nested { " [en shulker/bundle]" } else { "" };

    // 1) Ítem prohibido o spawn egg
    let is_banned = rules.banned_items.iter().any(|b| b == &id)
        || (rules.flag_spawn_eggs && id.ends_with("_spawn_egg"));
    if is_banned {
        out.push((
            "CRITICAL",
            "banned_item",
            format!("ítem prohibido {id} ×{stack_count}{nest_tag}"),
        ));
    }

    // 2) Tamaño de stack ilegal
    let max_stack = vanilla_max_stack_size(&id);
    if stack_count > max_stack || stack_count < 0 {
        out.push((
            "CRITICAL",
            "illegal_stack",
            format!("stack ilegal {id} ×{stack_count} (máx {max_stack}){nest_tag}"),
        ));
    }

    // 3) Encantamientos fuera de rango (aplicados y guardados)
    for (ench, lvl) in applied_enchants.iter().chain(stored_enchants.iter()) {
        let max_lvl = vanilla_max_enchant_level(ench);
        if *lvl > max_lvl || *lvl <= 0 {
            out.push((
                "CRITICAL",
                "illegal_enchant",
                format!("encantamiento imposible {ench} {lvl} (máx {max_lvl}) en {id}{nest_tag}"),
            ));
        }
    }

    // 4) Combinaciones incompatibles de encantamientos aplicados (excluye libros encantados)
    if applied_enchants.len() >= 2 && id != "minecraft:enchanted_book" {
        for (a, b) in find_enchant_conflicts(&applied_enchants) {
            out.push((
                "WARN",
                "illegal_enchant",
                format!("encantamientos incompatibles {a}+{b} en {id}{nest_tag}"),
            ));
        }
    }

    // 5) Pociones con amplificador modificado/imposible (incl. TAG_INT negativo)
    if let Some((eff, amp)) = max_potion_amp {
        if amp > rules.max_potion_amplifier || amp < 0 {
            out.push((
                "CRITICAL",
                "illegal_potion",
                format!(
                    "poción ilegal {eff} amp {amp} (máx {}) en {id}{nest_tag}",
                    rules.max_potion_amplifier
                ),
            ));
        }
    }

    Ok(())
}

fn audit_item_components(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    applied_enchants: &mut Vec<(String, i32)>,
    stored_enchants: &mut Vec<(String, i32)>,
    max_potion_amp: &mut Option<(String, i32)>,
    out: &mut Vec<(&'static str, &'static str, String)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en components".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("minecraft:enchantments" | "enchantments", TAG_COMPOUND) => {
                read_modern_enchants(r, applied_enchants, depth + 1)?;
            }
            ("minecraft:stored_enchantments" | "stored_enchantments", TAG_COMPOUND) => {
                read_modern_enchants(r, stored_enchants, depth + 1)?;
            }
            ("minecraft:potion_contents" | "potion_contents", TAG_COMPOUND) => {
                read_potion_contents(r, max_potion_amp, depth + 1)?;
            }
            ("minecraft:container" | "container", TAG_LIST) => {
                let elem_type = r.read_u8()?;
                let len = r.read_i32()?;
                if len <= 0 {
                    continue;
                }
                if elem_type != TAG_COMPOUND {
                    r.skip_list_payload(elem_type, len, depth + 1)?;
                    continue;
                }
                for _ in 0..(len as usize) {
                    loop {
                        let st = r.read_u8()?;
                        if st == TAG_END {
                            break;
                        }
                        let sname = r.read_str()?;
                        if sname == "item" && st == TAG_COMPOUND {
                            audit_item_stack(r, rules, true, out, depth + 3)?;
                        } else {
                            r.skip_tag(st, depth + 3)?;
                        }
                    }
                }
            }
            (
                "minecraft:bundle_contents"
                | "bundle_contents"
                | "minecraft:charged_projectiles"
                | "charged_projectiles",
                TAG_LIST,
            ) => {
                audit_item_list(r, rules, true, out, depth + 1)?;
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

/// Lee `minecraft:enchantments` tanto en formato 1.20.5-1.21.4 (`{levels: {...}}`)
/// como en formato simplificado 1.21.5+ (`{"minecraft:sharpness": 5}`).
fn read_modern_enchants(
    r: &mut NbtReader<'_>,
    out: &mut Vec<(String, i32)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en enchantments".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("levels", TAG_COMPOUND) => {
                read_modern_enchants(r, out, depth + 1)?;
            }
            ("show_in_tooltip", _) => {
                r.skip_tag(nt, depth + 1)?;
            }
            (ench, TAG_INT) => {
                let lvl = r.read_i32()?;
                out.push((normalize_block_id(ench), lvl));
            }
            (ench, TAG_SHORT) => {
                let lvl = r.read_i16()? as i32;
                out.push((normalize_block_id(ench), lvl));
            }
            (ench, TAG_BYTE) => {
                let lvl = r.read_i8()? as i32;
                out.push((normalize_block_id(ench), lvl));
            }
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

fn read_potion_contents(
    r: &mut NbtReader<'_>,
    max_amp: &mut Option<(String, i32)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en potion_contents".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        if name == "custom_effects" && nt == TAG_LIST {
            read_custom_effects_list(r, max_amp, depth + 1)?;
        } else {
            r.skip_tag(nt, depth + 1)?;
        }
    }
}

fn read_custom_effects_list(
    r: &mut NbtReader<'_>,
    max_amp: &mut Option<(String, i32)>,
    depth: usize,
) -> Result<(), String> {
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        let mut eff_id = "custom_effect".to_string();
        let mut amp: Option<i32> = None;
        loop {
            let et = r.read_u8()?;
            if et == TAG_END {
                break;
            }
            let ename = r.read_str()?;
            match (ename, et) {
                ("id", TAG_STRING) => eff_id = normalize_block_id(r.read_str()?),
                ("amplifier" | "Amplifier", TAG_BYTE) => amp = Some(r.read_u8()? as i32),
                ("amplifier" | "Amplifier", TAG_INT) => amp = Some(r.read_i32()?),
                _ => r.skip_tag(et, depth + 2)?,
            }
        }
        if let Some(a) = amp {
            let worse = match max_amp {
                None => true,
                Some((_, cur)) => {
                    (a < 0 && *cur >= 0) || (a >= 0 && *cur >= 0 && a > *cur) || (a < 0 && *cur < 0 && a < *cur)
                }
            };
            if worse {
                *max_amp = Some((eff_id, a));
            }
        }
    }
    Ok(())
}

fn audit_legacy_tag(
    r: &mut NbtReader<'_>,
    rules: &AuditRules<'_>,
    applied_enchants: &mut Vec<(String, i32)>,
    stored_enchants: &mut Vec<(String, i32)>,
    max_potion_amp: &mut Option<(String, i32)>,
    out: &mut Vec<(&'static str, &'static str, String)>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("profundidad NBT excedida en tag legado".to_string());
    }
    loop {
        let nt = r.read_u8()?;
        if nt == TAG_END {
            return Ok(());
        }
        let name = r.read_str()?;
        match (name, nt) {
            ("Enchantments", TAG_LIST) => read_legacy_enchants(r, applied_enchants, depth + 1)?,
            ("StoredEnchantments", TAG_LIST) => {
                read_legacy_enchants(r, stored_enchants, depth + 1)?
            }
            ("CustomPotionEffects", TAG_LIST) => {
                read_custom_effects_list(r, max_potion_amp, depth + 1)?
            }
            ("BlockEntityTag", TAG_COMPOUND) => {
                audit_legacy_tag(
                    r,
                    rules,
                    applied_enchants,
                    stored_enchants,
                    max_potion_amp,
                    out,
                    depth + 1,
                )?;
            }
            ("Items", TAG_LIST) => audit_item_list(r, rules, true, out, depth + 1)?,
            _ => r.skip_tag(nt, depth + 1)?,
        }
    }
}

fn read_legacy_enchants(
    r: &mut NbtReader<'_>,
    out: &mut Vec<(String, i32)>,
    depth: usize,
) -> Result<(), String> {
    let elem_type = r.read_u8()?;
    let len = r.read_i32()?;
    if len <= 0 {
        return Ok(());
    }
    if elem_type != TAG_COMPOUND {
        r.skip_list_payload(elem_type, len, depth)?;
        return Ok(());
    }
    for _ in 0..(len as usize) {
        let mut id: Option<String> = None;
        let mut lvl: Option<i32> = None;
        loop {
            let et = r.read_u8()?;
            if et == TAG_END {
                break;
            }
            let ename = r.read_str()?;
            match (ename, et) {
                ("id", TAG_STRING) => id = Some(normalize_block_id(r.read_str()?)),
                ("lvl", TAG_SHORT) => lvl = Some(r.read_i16()? as i32),
                ("lvl", TAG_INT) => lvl = Some(r.read_i32()?),
                ("lvl", TAG_BYTE) => lvl = Some(r.read_i8()? as i32),
                _ => r.skip_tag(et, depth + 2)?,
            }
        }
        if let (Some(e), Some(l)) = (id, lvl) {
            out.push((e, l));
        }
    }
    Ok(())
}

fn vanilla_max_stack_size(id: &str) -> i64 {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    if name.ends_with("shulker_box")
        || name.ends_with("_sword")
        || name.ends_with("_spear")
        || name.ends_with("_pickaxe")
        || name.ends_with("_axe")
        || name.ends_with("_shovel")
        || name.ends_with("_hoe")
        || name.ends_with("_helmet")
        || name.ends_with("_chestplate")
        || name.ends_with("_leggings")
        || name.ends_with("_boots")
        || name.ends_with("_horse_armor")
        || name.ends_with("_nautilus_armor")
        || name.ends_with("_harness")
        || name.ends_with("_bucket")
        || name.ends_with("_banner_pattern")
        || name.ends_with("_bed")
        || name.ends_with("_boat")
        || name.ends_with("_raft")
        || name.ends_with("minecart")
        || name.ends_with("potion")
        || name.ends_with("music_disc")
        || name.starts_with("music_disc_")
        || name.ends_with("bundle")
        || matches!(
            name,
            "totem_of_undying"
                | "elytra"
                | "trident"
                | "mace"
                | "bow"
                | "crossbow"
                | "shield"
                | "enchanted_book"
                | "knowledge_book"
                | "debug_stick"
                | "flint_and_steel"
                | "shears"
                | "fishing_rod"
                | "carrot_on_a_stick"
                | "warped_fungus_on_a_stick"
                | "spyglass"
                | "brush"
                | "saddle"
                | "wolf_armor"
                | "turtle_helmet"
                | "goat_horn"
                | "writable_book"
                | "mushroom_stew"
                | "rabbit_stew"
                | "beetroot_soup"
                | "suspicious_stew"
                | "cake"
        )
    {
        return 1;
    }
    if name.ends_with("_sign")
        || name.ends_with("_hanging_sign")
        || name.ends_with("_banner")
        || matches!(
            name,
            "ender_pearl"
                | "snowball"
                | "egg"
                | "blue_egg"
                | "brown_egg"
                | "bucket"
                | "honey_bottle"
                | "armor_stand"
                | "written_book"
        )
    {
        return 16;
    }
    64
}

fn vanilla_max_enchant_level(id: &str) -> i32 {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    match name {
        "mending" | "silk_touch" | "flame" | "infinity" | "aqua_affinity" | "channeling"
        | "multishot" | "binding_curse" | "vanishing_curse" => 1,
        "punch" | "knockback" | "fire_aspect" | "frost_walker" => 2,
        "unbreaking" | "fortune" | "looting" | "thorns" | "respiration" | "depth_strider"
        | "soul_speed" | "swift_sneak" | "sweeping_edge" | "loyalty" | "riptide"
        | "quick_charge" | "wind_burst" | "lunge" | "luck_of_the_sea" | "lure" => 3,
        "protection" | "fire_protection" | "blast_protection" | "projectile_protection"
        | "feather_falling" | "piercing" | "breach" => 4,
        "sharpness" | "smite" | "bane_of_arthropods" | "efficiency" | "power" | "impaling"
        | "density" => 5,
        _ => 5,
    }
}

fn find_enchant_conflicts(enchants: &[(String, i32)]) -> Vec<(&'static str, &'static str)> {
    let has = |k: &str| {
        enchants
            .iter()
            .any(|(e, _)| e.strip_prefix("minecraft:").unwrap_or(e) == k)
    };
    let pairs: &[(&str, &str)] = &[
        ("mending", "infinity"),
        ("silk_touch", "fortune"),
        ("multishot", "piercing"),
        ("riptide", "loyalty"),
        ("riptide", "channeling"),
        ("depth_strider", "frost_walker"),
        ("protection", "fire_protection"),
        ("protection", "blast_protection"),
        ("protection", "projectile_protection"),
        ("fire_protection", "blast_protection"),
        ("fire_protection", "projectile_protection"),
        ("blast_protection", "projectile_protection"),
        ("sharpness", "smite"),
        ("sharpness", "bane_of_arthropods"),
        ("smite", "bane_of_arthropods"),
        ("density", "breach"),
        ("density", "sharpness"),
        ("density", "smite"),
        ("density", "bane_of_arthropods"),
        ("breach", "sharpness"),
        ("breach", "smite"),
        ("breach", "bane_of_arthropods"),
    ];
    let mut conflicts = Vec::new();
    for &(a, b) in pairs {
        if has(a) && has(b) {
            conflicts.push((a, b));
        }
    }
    conflicts
}
