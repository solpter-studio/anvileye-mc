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

const MAX_DEPTH: usize = 64;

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

    fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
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
                    for _ in 0..(len as usize) {
                        r.skip_tag(elem_type, depth + 1)?;
                    }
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
                if elem_type != TAG_COMPOUND {
                    for _ in 0..count {
                        bs.skip_tag(elem_type, depth + 2)?;
                    }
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
                        if pname == "Name" && pt == TAG_STRING {
                            let block_name = bs.read_str()?;
                            matched = targets.iter().any(|t| {
                                t.eq_ignore_ascii_case(block_name)
                                    || (!block_name.contains(':')
                                        && t.eq_ignore_ascii_case(&format!(
                                            "minecraft:{block_name}"
                                        )))
                            });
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

    let base_x = cx * 16;
    let base_z = cz * 16;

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
                    for _ in 0..(len as usize) {
                        r.skip_tag(elem_type, depth + 1)?;
                    }
                    continue;
                }
                for _ in 0..(len as usize) {
                    let mut id_found: Option<String> = None;
                    loop {
                        let bt = r.read_u8()?;
                        if bt == TAG_END {
                            break;
                        }
                        let bname = r.read_str()?;
                        if bname == "id" && bt == TAG_STRING {
                            id_found = Some(normalize_tile_id(r.read_str()?));
                        } else {
                            r.skip_tag(bt, depth + 2)?;
                        }
                    }
                    if let Some(tid) = id_found {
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
        for _ in 0..(len as usize) {
            r.skip_tag(elem_type, depth + 1)?;
        }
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
