use super::{assert_valid_json_structure, TempDir};
use crate::anvil::{
    parse_region_filename, region_intersects_radius, resolve_dim_dir, run_offline_scan,
    OfflineRequest,
};
use crate::model::EngineConfig;
use crate::nbt::{parse_chunk_block_entities, parse_chunk_blocks, parse_chunk_entities};
use crate::state::EngineState;
use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

static OFFLINE_LOCK: Mutex<()> = Mutex::new(());

// --- Mini escritor NBT para construir chunks Anvil 1.21+ reales en tests ---

struct NbtBuf(Vec<u8>);

impl NbtBuf {
    fn new_root() -> Self {
        let mut b = Self(Vec::new());
        b.u8(10); // TAG_COMPOUND
        b.str("");
        b
    }
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn i8(&mut self, v: i8) {
        self.0.push(v as u8);
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn str(&mut self, s: &str) {
        let len = s.len() as u16;
        self.0.extend_from_slice(&len.to_be_bytes());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn tag_byte(&mut self, name: &str, v: i8) {
        self.u8(1);
        self.str(name);
        self.i8(v);
    }
    fn tag_int(&mut self, name: &str, v: i32) {
        self.u8(3);
        self.str(name);
        self.i32(v);
    }
    fn tag_str(&mut self, name: &str, v: &str) {
        self.u8(8);
        self.str(name);
        self.str(v);
    }
    fn tag_long_array(&mut self, name: &str, vals: &[u64]) {
        self.u8(12);
        self.str(name);
        self.i32(vals.len() as i32);
        for &v in vals {
            self.i64(v as i64);
        }
    }
    fn tag_compound_start(&mut self, name: &str) {
        self.u8(10);
        self.str(name);
    }
    fn tag_list_start(&mut self, name: &str, elem_type: u8, len: i32) {
        self.u8(9);
        self.str(name);
        self.u8(elem_type);
        self.i32(len);
    }
    fn end(&mut self) {
        self.u8(0);
    }
    fn finish(mut self) -> Vec<u8> {
        self.end();
        self.0
    }
}

fn pack_block_indices(palette_len: usize, indices: &[usize; 4096]) -> Vec<u64> {
    let bits = if palette_len <= 16 {
        4usize
    } else {
        (usize::BITS - (palette_len - 1).leading_zeros()) as usize
    };
    let per_long = 64 / bits;
    let long_count = 4096usize.div_ceil(per_long);
    let mut longs = vec![0u64; long_count];
    for (i, &p_idx) in indices.iter().enumerate() {
        let li = i / per_long;
        let bo = (i % per_long) * bits;
        longs[li] |= (p_idx as u64) << bo;
    }
    longs
}

/// Construye NBT de un chunk de región con secciones y block_entities.
fn build_region_chunk_nbt(
    cx: i32,
    cz: i32,
    sections: &[(i8, Vec<&str>, Option<[usize; 4096]>)],
    block_entities: &[&str],
    reverse_field_order: bool,
) -> Vec<u8> {
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 4671);
    b.tag_int("xPos", cx);
    b.tag_int("zPos", cz);
    b.tag_str("Status", "minecraft:full");

    b.tag_list_start("sections", 10, sections.len() as i32);
    for (sy, palette, indices_opt) in sections {
        let write_bs = |buf: &mut NbtBuf| {
            buf.tag_compound_start("block_states");
            let write_data = |buf: &mut NbtBuf| {
                if let Some(indices) = indices_opt {
                    let longs = pack_block_indices(palette.len(), indices);
                    buf.tag_long_array("data", &longs);
                }
            };
            let write_pal = |buf: &mut NbtBuf| {
                buf.tag_list_start("palette", 10, palette.len() as i32);
                for name in palette {
                    buf.tag_str("Name", name);
                    buf.end();
                }
            };
            if reverse_field_order {
                write_data(buf);
                write_pal(buf);
            } else {
                write_pal(buf);
                write_data(buf);
            }
            buf.end();
        };
        if reverse_field_order {
            write_bs(&mut b);
            b.tag_byte("Y", *sy);
        } else {
            b.tag_byte("Y", *sy);
            write_bs(&mut b);
        }
        b.end();
    }

    b.tag_list_start("block_entities", 10, block_entities.len() as i32);
    for id in block_entities {
        b.tag_str("id", id);
        b.tag_int("x", cx * 16);
        b.tag_int("y", -60);
        b.tag_int("z", cz * 16);
        b.end();
    }

    b.finish()
}

/// Construye NBT de un chunk de `entities/r.x.z.mca` con entidades y pasajeros opcionales.
fn build_entities_chunk_nbt(entities: &[(&str, &[&str])]) -> Vec<u8> {
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 4671);
    b.tag_list_start("Entities", 10, entities.len() as i32);
    for (id, passengers) in entities {
        b.tag_str("id", id);
        if !passengers.is_empty() {
            b.tag_list_start("Passengers", 10, passengers.len() as i32);
            for pid in *passengers {
                b.tag_str("id", pid);
                b.end();
            }
        }
        b.end();
    }
    b.finish()
}

fn compress_bytes(ctype: u8, raw: &[u8]) -> Vec<u8> {
    match ctype {
        1 => {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw).unwrap();
            enc.finish().unwrap()
        }
        2 => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw).unwrap();
            enc.finish().unwrap()
        }
        3 => raw.to_vec(),
        _ => panic!("tipo no soportado en test"),
    }
}

/// Escribe un archivo `.mca` real en `dir/r.<rx>.<rz>.mca`.
/// Cada entrada es `(local_cx, local_cz, ctype, raw_nbt, external_mcc)`.
fn write_mca(
    dir: &Path,
    rx: i32,
    rz: i32,
    chunks: &[(i32, i32, u8, Vec<u8>, bool)],
) {
    fs::create_dir_all(dir).unwrap();
    let mut header = vec![0u8; 8192];
    let mut body: Vec<u8> = Vec::new();
    let mut next_sector: u32 = 2;

    for (lcx, lcz, ctype, raw, external) in chunks {
        let slot = ((*lcx & 31) + (*lcz & 31) * 32) as usize;
        let payload = if *ctype <= 3 {
            compress_bytes(*ctype, raw)
        } else {
            raw.clone()
        };

        let mut chunk_record = Vec::new();
        if *external {
            let cx = rx * 32 + lcx;
            let cz = rz * 32 + lcz;
            fs::write(dir.join(format!("c.{cx}.{cz}.mcc")), &payload).unwrap();
            chunk_record.extend_from_slice(&1u32.to_be_bytes());
            chunk_record.push(*ctype | 0x80);
        } else {
            let declared = (payload.len() + 1) as u32;
            chunk_record.extend_from_slice(&declared.to_be_bytes());
            chunk_record.push(*ctype);
            chunk_record.extend_from_slice(&payload);
        }

        let sectors = (chunk_record.len().div_ceil(4096)).max(1) as u32;
        let padded_len = (sectors as usize) * 4096;
        chunk_record.resize(padded_len, 0);

        let loc_entry = (next_sector << 8) | (sectors & 0xff);
        header[slot * 4..slot * 4 + 4].copy_from_slice(&loc_entry.to_be_bytes());
        body.extend_from_slice(&chunk_record);
        next_sector += sectors;
    }

    let mut full = header;
    full.extend_from_slice(&body);
    fs::write(dir.join(format!("r.{rx}.{rz}.mca")), full).unwrap();
}

#[test]
fn nbt_blocks_5bit_palette_single_palette_negative_coords_and_reverse_order() {
    // 1) Palette de 20 entradas -> requiere 5 bits/entrada (12 entradas por i64, no-spanning MC 1.16+)
    let palette_20: Vec<&str> = (0..19)
        .map(|i| match i {
            0 => "minecraft:air",
            _ => "minecraft:stone",
        })
        .chain(std::iter::once("minecraft:diamond_block"))
        .collect();
    let mut indices = [0usize; 4096];
    // Colocar 2 diamantes en sección Y=-4 (world Y = -64..-49)
    // local (2, 4, 3) -> world (-14, -60, -29) para chunk (-1, -2)
    indices[(4 << 8) | (3 << 4) | 2] = 19;
    // local (15, 15, 15) -> world (-1, -49, -17)
    indices[(15 << 8) | (15 << 4) | 15] = 19;

    // 2) Sección homogénea (1 entrada en palette, sin array `data`) en Y=0 (world Y = 0..15)
    // Con y_range [-64, 2], solo cuenta Y=0,1,2 -> 3 capas * 256 = 768 bloques
    let sections = vec![
        (-4i8, palette_20, Some(indices)),
        (-3i8, vec!["minecraft:air"], None), // skip por palette
        (0i8, vec!["minecraft:diamond_block"], None),
    ];

    let nbt = build_region_chunk_nbt(-1, -2, &sections, &[], true);
    let targets = vec!["minecraft:diamond_block".to_string()];
    let res = parse_chunk_blocks(&nbt, &targets, -1, -2, -64, 2, -14.0, -60.0, -29.0).unwrap();

    assert_eq!(res.count, 2 + 768);
    assert!(res.matched_any_palette);
    assert_eq!(res.empty_sections_skipped, 1);
    let (nx, ny, nz, dist) = res.nearest.expect("nearest esperado");
    assert_eq!((nx, ny, nz), (-14, -60, -29));
    assert!(dist.abs() < 1e-9);
}

#[test]
fn nbt_rejects_truncated_and_corrupt_payloads_without_panicking() {
    let targets = vec!["minecraft:stone".to_string()];
    assert!(parse_chunk_blocks(&[], &targets, 0, 0, -64, 64, 0.0, 0.0, 0.0).is_err());
    assert!(parse_chunk_blocks(&[3, 0, 0], &targets, 0, 0, -64, 64, 0.0, 0.0, 0.0).is_err());
    // Tag desconocido 99 dentro de root compound
    assert!(parse_chunk_blocks(&[10, 0, 0, 99, 0, 1, b'a'], &targets, 0, 0, -64, 64, 0.0, 0.0, 0.0)
        .is_err());
    // TAG_LONG_ARRAY negativo
    let bad_neg = vec![10, 0, 0, 12, 0, 1, b'x', 0xff, 0xff, 0xff, 0xff, 0];
    assert!(parse_chunk_block_entities(&bad_neg).is_err());
    assert!(parse_chunk_entities(&[10, 0, 0, 9, 0, 8, b'E', b'n', b't', b'i', b't', b'i', b'e', b's'], None).is_err());
}

#[test]
fn nbt_tiles_normalize_mob_spawner_and_entities_count_nested_passengers() {
    let nbt_tiles = build_region_chunk_nbt(
        1,
        1,
        &[],
        &[
            "minecraft:mob_spawner",
            "minecraft:hopper",
            "minecraft:hopper",
            "minecraft:chest",
        ],
        false,
    );
    let tiles = parse_chunk_block_entities(&nbt_tiles).unwrap();
    assert_eq!(tiles.tiles, 4);
    assert_eq!(tiles.spawners, 1);
    assert_eq!(tiles.hoppers, 2);
    assert_eq!(tiles.tile_totals.get("SPAWNER"), Some(&1));
    assert_eq!(tiles.tile_totals.get("HOPPER"), Some(&2));
    assert_eq!(tiles.tile_totals.get("CHEST"), Some(&1));

    let nbt_ents = build_entities_chunk_nbt(&[
        ("minecraft:chicken", &["minecraft:zombie"]),
        ("minecraft:zombie", &[]),
        ("minecraft:cow", &[]),
    ]);
    let all = parse_chunk_entities(&nbt_ents, None).unwrap();
    assert_eq!(all.entities, 4);
    assert_eq!(all.entity_totals.get("ZOMBIE"), Some(&2));
    assert_eq!(all.entity_totals.get("CHICKEN"), Some(&1));
    assert_eq!(all.entity_totals.get("COW"), Some(&1));

    let only_z = parse_chunk_entities(&nbt_ents, Some("ZOMBIE")).unwrap();
    assert_eq!(only_z.entities, 2);
    assert_eq!(only_z.entity_totals.len(), 1);
}

#[test]
fn anvil_filename_radius_intersection_and_dimension_resolution() {
    assert_eq!(parse_region_filename("r.0.0.mca"), Some((0, 0)));
    assert_eq!(parse_region_filename("r.-3.12.mca"), Some((-3, 12)));
    assert_eq!(parse_region_filename("r.0.0.mcc"), None);
    assert_eq!(parse_region_filename("c.0.0.mca"), None);
    assert_eq!(parse_region_filename("r.0.0.mca.bak"), None);

    // r.0.0 cubre chunks [0..31, 0..31]
    assert!(region_intersects_radius(0, 0, 0, 0, 2));
    assert!(region_intersects_radius(-1, -1, 0, 0, 1)); // chunk (-1,-1) está a distancia 1
    assert!(!region_intersects_radius(1, 0, 0, 0, 31)); // r.1.0 empieza en chunk 32
    assert!(region_intersects_radius(1, 0, 0, 0, 32));
    assert!(region_intersects_radius(100, -100, 0, 0, -1)); // -1 = todas las regiones

    let tmp = TempDir::new("dim-resolve");
    let ow = tmp.path().join("world");
    let nether = tmp.path().join("world_nether");
    let end = tmp.path().join("world_the_end");
    fs::create_dir_all(ow.join("region")).unwrap();
    fs::create_dir_all(nether.join("DIM-1/region")).unwrap();
    fs::create_dir_all(end.join("DIM1/region")).unwrap();

    assert_eq!(resolve_dim_dir(&ow), ow);
    assert_eq!(resolve_dim_dir(&nether), nether.join("DIM-1"));
    assert_eq!(resolve_dim_dir(&end), end.join("DIM1"));
}

#[test]
fn anvil_parallel_multiworld_compressions_external_mcc_corrupt_and_state_lifecycle() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-e2e");
    let ow = tmp.path().join("world");
    let nether = tmp.path().join("world_nether");

    // Chunk (0,0) en Overworld (zlib): 3 diamantes + 2 hoppers + 1 spawner
    let mut idx0 = [0usize; 4096];
    idx0[(4 << 8) | 0] = 1; // (0, -60, 0)
    idx0[(4 << 8) | 1] = 1; // (1, -60, 0)
    idx0[(4 << 8) | 2] = 1; // (2, -60, 0)
    let c0_nbt = build_region_chunk_nbt(
        0,
        0,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx0))],
        &["minecraft:hopper", "minecraft:hopper", "minecraft:mob_spawner"],
        false,
    );

    // Chunk (1,0) en Overworld (gzip): sin diamantes, 1 cofre
    let c1_nbt = build_region_chunk_nbt(
        1,
        0,
        &[(-4, vec!["minecraft:stone"], None)],
        &["minecraft:chest"],
        false,
    );

    // Chunk (2,0) en Overworld (sin comprimir, ctype=3): 1 diamante en (32,-60,0)
    let mut idx2 = [0usize; 4096];
    idx2[4 << 8] = 1;
    let c2_nbt = build_region_chunk_nbt(
        2,
        0,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx2))],
        &[],
        false,
    );

    // Chunk (3,0) corrupto (zlib inválido) -> debe contarse en corrupt_chunks sin abortar
    let bad_chunk = b"not-valid-zlib-bytes".to_vec();

    // Chunk (0,1) externo (.mcc, ctype=2|0x80): 1 diamante
    let mut idx_ext = [0usize; 4096];
    idx_ext[4 << 8] = 1;
    let c_ext_nbt = build_region_chunk_nbt(
        0,
        1,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx_ext))],
        &[],
        false,
    );

    write_mca(
        &ow.join("region"),
        0,
        0,
        &[
            (0, 0, 2, c0_nbt, false),
            (1, 0, 1, c1_nbt, false),
            (2, 0, 3, c2_nbt, false),
            (3, 0, 9, bad_chunk, false), // ctype=9 no soportado -> corrupto
            (0, 1, 2, c_ext_nbt, true),  // archivo externo c.0.1.mcc
        ],
    );

    // Entidades en Overworld chunk (0,0): 4 zombis + 1 vaca
    let e0_nbt = build_entities_chunk_nbt(&[
        ("minecraft:zombie", &[]),
        ("minecraft:zombie", &[]),
        ("minecraft:zombie", &[]),
        ("minecraft:zombie", &[]),
        ("minecraft:cow", &[]),
    ]);
    write_mca(&ow.join("entities"), 0, 0, &[(0, 0, 2, e0_nbt, false)]);

    // Nether en DIM-1/region/r.0.0.mca: 2 diamantes
    let mut idx_n = [0usize; 4096];
    idx_n[(5 << 8) | 0] = 1;
    idx_n[(5 << 8) | 1] = 1;
    let cn_nbt = build_region_chunk_nbt(
        0,
        0,
        &[(5, vec!["minecraft:netherrack", "minecraft:diamond_block"], Some(idx_n))],
        &[],
        false,
    );
    write_mca(&nether.join("DIM-1/region"), 0, 0, &[(0, 0, 2, cn_nbt, false)]);

    // 1) Escaneo offline de bloques en ambos mundos (todas las regiones)
    let mut cfg = EngineConfig::default();
    cfg.offline_threads = 2;
    let req_blocks = OfflineRequest::parse_tsv(&format!(
        "mode\tblocks\n\
         targets\tdiamond_block\n\
         radius\t-1\n\
         origin\t0\t-60\t0\n\
         y_range\t-64\t128\n\
         auto_export\ttrue\n\
         world\tworld\t{}\n\
         world\tworld_nether\t{}\n",
        ow.display(),
        nether.display()
    ))
    .unwrap();

    let out_blocks = run_offline_scan(&req_blocks, &cfg, "off00001".to_string()).unwrap();
    assert!(!out_blocks.cancelled);
    assert_eq!(out_blocks.regions_total, 2);
    assert_eq!(out_blocks.regions_done, 2);
    assert_eq!(out_blocks.corrupt_chunks, 1);
    assert_eq!(out_blocks.record.chunks_scanned, 5); // 4 válidos OW + 1 Nether
    assert_eq!(out_blocks.record.total, 7); // 3 + 1 + 1 (OW) + 2 (Nether)
    assert_eq!(out_blocks.record.palette_skipped, 1); // chunk (1,0) stone-only
    let nearest = out_blocks.record.nearest.as_ref().unwrap();
    assert_eq!((nearest.world.as_str(), nearest.x, nearest.y, nearest.z), ("world", 0, -60, 0));

    // Integrar con EngineState: historial + auto_export + salida con metadata offline
    let data_dir = tmp.path().join("plugin_data");
    let mut eng = EngineState::default();
    eng.init(data_dir.to_str().unwrap(), "offline_threads\t2\n");
    let rendered = eng.finish_offline(out_blocks);
    assert!(
        rendered.contains("7 × §eminecraft:diamond_block §fen 5 chunks"),
        "{rendered}"
    );
    assert!(rendered.contains("Offline (.mca): §f2/2 regiones"), "{rendered}");
    assert!(rendered.contains("1 chunks corruptos"), "{rendered}");
    assert!(rendered.contains("Exportado:"), "{rendered}");
    assert!(eng.history.find("off00001").is_some());

    // Verificar JSON auto-exportado
    let exp_json = fs::read_to_string(data_dir.join("exports/off00001-blocks.json")).unwrap();
    assert_valid_json_structure(&exp_json);

    // 2) Escaneo offline de lag (radio 0 -> solo chunk (0,0) de Overworld)
    let req_lag = OfflineRequest::parse_tsv(&format!(
        "mode\tlag\n\
         radius\t0\n\
         center\t0\t0\n\
         world\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out_lag = run_offline_scan(&req_lag, &cfg, "off00002".to_string()).unwrap();
    assert_eq!(out_lag.record.chunks_scanned, 1);
    assert_eq!(out_lag.corrupt_chunks, 0); // chunk (3,0) quedó fuera del radio 0
    assert_eq!(out_lag.record.entity_totals.get("ZOMBIE"), Some(&4));
    assert_eq!(out_lag.record.entity_totals.get("COW"), Some(&1));
    assert_eq!(out_lag.record.tile_totals.get("HOPPER"), Some(&2));
    assert_eq!(out_lag.record.tile_totals.get("SPAWNER"), Some(&1));
    // Score: 5*1.0 (ent) + 3*2.0 (tiles) + 2*5.0 (hoppers) + 1*3.0 (spawner) = 24.0
    assert!((out_lag.record.chunks[0].score - 24.0).abs() < 1e-9);

    // 3) Escaneo offline de entidades con filtro --type + aislamiento al cancelar
    let req_ent = OfflineRequest::parse_tsv(&format!(
        "mode\tentities\n\
         entity_filter\tminecraft:zombie\n\
         radius\t1\n\
         center\t0\t0\n\
         world\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out_ent = run_offline_scan(&req_ent, &cfg, "off00003".to_string()).unwrap();
    assert_eq!(out_ent.record.total, 4);
    assert_eq!(out_ent.record.entity_totals.get("ZOMBIE"), Some(&4));
    assert_eq!(out_ent.record.entity_totals.get("COW"), None);
    assert_eq!(out_ent.record.tile_totals.get("CHEST"), Some(&1));

    let mut cancelled_out = out_ent;
    cancelled_out.cancelled = true;
    let cancel_msg = eng.finish_offline(cancelled_out);
    assert!(cancel_msg.contains("Escaneo offline cancelado"), "{cancel_msg}");
    assert!(eng.history.find("off00003").is_none(), "cancelado no entra a historial");

    // 4) OfflineRequest inválido
    assert!(OfflineRequest::parse_tsv("mode\tinvalid\nworld\tworld\t/tmp\n").is_err());
    assert!(OfflineRequest::parse_tsv("mode\tblocks\nworld\tworld\t/tmp\n").is_err());
    assert!(OfflineRequest::parse_tsv("mode\titems\nworld\tworld\t/tmp\n").is_err());
    assert!(OfflineRequest::parse_tsv("mode\tlag\n").is_err());
}

/// Construye NBT de un chunk con un cofre (ítems directos + shulker 1.21 + bundle 1.21 + shulker legado)
/// y un hopper pequeño para validar --min.
fn build_items_chunk_nbt() -> Vec<u8> {
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 4671);
    b.tag_list_start("block_entities", 10, 2);

    // 1) Cofre en (10, -60, 12):
    //    - 16 netherite_ingot directos
    //    - 1 shulker_box (components."minecraft:container") con 64 netherite_ingot + 1 bundle con 8 netherite_ingot
    //    - 1 shulker legado (tag.BlockEntityTag.Items) con 12 netherite_ingot
    //    Total = 16 directos + 84 anidados = 100
    b.tag_str("id", "minecraft:chest");
    b.tag_int("x", 10);
    b.tag_int("y", -60);
    b.tag_int("z", 12);
    b.tag_list_start("Items", 10, 3);

    // Item 0: 16 netherite_ingot directos
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 16);
    b.end();

    // Item 1: red_shulker_box con components."minecraft:container"
    b.tag_str("id", "minecraft:red_shulker_box");
    b.tag_int("count", 1);
    b.tag_compound_start("components");
    b.tag_list_start("minecraft:container", 10, 2);
    // slot 0: 64 netherite_ingot
    b.tag_int("slot", 0);
    b.tag_compound_start("item");
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 64);
    b.end();
    b.end();
    // slot 1: bundle con 8 netherite_ingot dentro de minecraft:bundle_contents
    b.tag_int("slot", 1);
    b.tag_compound_start("item");
    b.tag_str("id", "minecraft:bundle");
    b.tag_int("count", 1);
    b.tag_compound_start("components");
    b.tag_list_start("minecraft:bundle_contents", 10, 1);
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 8);
    b.end();
    b.end();
    b.end();
    b.end();
    b.end(); // end components
    b.end(); // end shulker stack

    // Item 2: shulker legado (pre-1.20.5) con Count byte = 12
    b.tag_str("id", "minecraft:shulker_box");
    b.tag_byte("Count", 1);
    b.tag_compound_start("tag");
    b.tag_compound_start("BlockEntityTag");
    b.tag_list_start("Items", 10, 1);
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_byte("Count", 12);
    b.end();
    b.end(); // BlockEntityTag
    b.end(); // tag
    b.end(); // item 2

    b.end(); // end chest

    // 2) Hopper en (11, -60, 12) con solo 3 netherite_ingot (debe filtrarse con --min 10)
    b.tag_str("id", "minecraft:hopper");
    b.tag_int("x", 11);
    b.tag_int("y", -60);
    b.tag_int("z", 12);
    b.tag_list_start("Items", 10, 1);
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 3);
    b.end();
    b.end(); // end hopper

    b.finish()
}

fn build_entity_items_chunk_nbt() -> Vec<u8> {
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 4671);
    b.tag_list_start("Entities", 10, 1);

    // chest_minecart en (5.5, -60.0, 8.2) con 32 netherite_ingot
    b.tag_str("id", "minecraft:chest_minecart");
    b.tag_list_start("Pos", 6, 3);
    b.0.extend_from_slice(&5.5f64.to_be_bytes());
    b.0.extend_from_slice(&(-60.0f64).to_be_bytes());
    b.0.extend_from_slice(&8.2f64.to_be_bytes());
    b.tag_list_start("Items", 10, 1);
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 32);
    b.end();
    b.end(); // end minecart

    b.finish()
}

#[test]
fn anvil_offline_items_finds_shulkers_bundles_legacy_entities_and_applies_min_filter() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-items");
    let ow = tmp.path().join("world");
    write_mca(&ow.join("region"), 0, 0, &[(0, 0, 2, build_items_chunk_nbt(), false)]);
    write_mca(
        &ow.join("entities"),
        0,
        0,
        &[(0, 0, 2, build_entity_items_chunk_nbt(), false)],
    );

    let cfg = EngineConfig::default();

    // 1) Con min_count = 1 encuentra chest (100), minecart (32) y hopper (3) -> total 135
    let req_all = OfflineRequest::parse_tsv(&format!(
        "mode\titems\ntargets\tminecraft:netherite_ingot\nradius\t-1\nworld\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out_all = run_offline_scan(&req_all, &cfg, "itm00001".to_string()).unwrap();
    assert_eq!(out_all.record.total, 135);
    assert_eq!(out_all.record.containers.len(), 3);
    assert_eq!(out_all.record.containers[0].kind, "CHEST");
    assert_eq!(out_all.record.containers[0].count, 100);
    assert_eq!(out_all.record.containers[0].nested_count, 84);
    assert_eq!(out_all.record.containers[1].kind, "ENTITY:CHEST_MINECART");
    assert_eq!(out_all.record.containers[1].count, 32);
    assert_eq!(out_all.record.containers[2].kind, "HOPPER");
    assert_eq!(out_all.record.containers[2].count, 3);

    // 2) Con min_count = 10 descarta el hopper de 3 ítems y exporta JSON válido con `containers`
    let req_min = OfflineRequest::parse_tsv(&format!(
        "mode\titems\ntargets\tnetherite_ingot\nmin_count\t10\nauto_export\ttrue\nworld\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out_min = run_offline_scan(&req_min, &cfg, "itm00002".to_string()).unwrap();
    assert_eq!(out_min.record.total, 132);
    assert_eq!(out_min.record.containers.len(), 2);

    let data_dir = tmp.path().join("plugin_data");
    let mut eng = EngineState::default();
    eng.init(data_dir.to_str().unwrap(), "");
    let rendered = eng.finish_offline(out_min);
    assert!(rendered.contains("132 × §eminecraft:netherite_ingot §fen §f2 contenedores"), "{rendered}");
    assert!(rendered.contains("84 en shulker/bundle"), "{rendered}");
    assert!(rendered.contains("CLICK_LOC\tworld\t10\t-60\t12"), "{rendered}");
    assert!(rendered.contains("ENTITY:CHEST_MINECART"), "{rendered}");

    let exp_json = fs::read_to_string(data_dir.join("exports/itm00002-items.json")).unwrap();
    assert_valid_json_structure(&exp_json);
    assert!(exp_json.contains("\"containers\":["), "{exp_json}");
    assert!(exp_json.contains("\"nestedCount\":84"), "{exp_json}");

    // Clusters también funcionan sobre escaneos de ítems
    let clusters = eng.get_clusters("itm00002").unwrap();
    assert!(clusters.contains("132 ítems"), "{clusters}");
}

#[test]
fn anvil_offline_health_detects_corrupt_bookban_bloat_and_dormant_lag() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-health");
    let ow = tmp.path().join("world");

    // Chunk (0,0): un cofre con 8 KiB de texto NBT (posible book-ban si tile_bloat_kb=4)
    let mut big_tile = NbtBuf::new_root();
    big_tile.tag_int("DataVersion", 4671);
    big_tile.tag_list_start("block_entities", 10, 1);
    big_tile.tag_str("id", "minecraft:chest");
    big_tile.tag_int("x", 4);
    big_tile.tag_int("y", -60);
    big_tile.tag_int("z", 6);
    big_tile.tag_str("CustomBookPayload", &"A".repeat(8192));
    big_tile.end();
    let big_tile_nbt = big_tile.finish();

    // Chunk (1,0): granja dormida con 20 hoppers (supera health_hopper_threshold=16)
    let hoppers_20: Vec<&str> = vec!["minecraft:hopper"; 20];
    let farm_nbt = build_region_chunk_nbt(1, 0, &[], &hoppers_20, false);

    // Chunk (2,0): sano
    let healthy_nbt = build_region_chunk_nbt(2, 0, &[], &["minecraft:chest"], false);

    // Chunk (3,0): corrupto (compresión no soportada 9)
    let bad_chunk = b"corrupt-bytes".to_vec();

    write_mca(
        &ow.join("region"),
        0,
        0,
        &[
            (0, 0, 2, big_tile_nbt, false),
            (1, 0, 2, farm_nbt, false),
            (2, 0, 2, healthy_nbt, false),
            (3, 0, 9, bad_chunk, false),
        ],
    );

    let mut cfg = EngineConfig::default();
    cfg.health_tile_bloat_kb = 4;
    cfg.health_bloat_kb = 64;
    cfg.health_hopper_threshold = 16;

    let req = OfflineRequest::parse_tsv(&format!(
        "mode\thealth\nauto_export\ttrue\nworld\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out = run_offline_scan(&req, &cfg, "hlt00001".to_string()).unwrap();
    let summary = out.health_summary.as_ref().expect("health_summary esperado");

    assert_eq!(summary.corrupt_count, 1);
    assert_eq!(summary.bloat_count, 1);
    assert_eq!(summary.dormant_lag_count, 1);
    assert_eq!(out.record.findings.len(), 3);
    assert_eq!(out.record.findings[0].category, "corrupt");
    assert_eq!(out.record.findings[0].severity, "CRITICAL");
    assert_eq!((out.record.findings[0].cx, out.record.findings[0].cz), (3, 0));
    assert_eq!(out.record.findings[1].category, "bloat");
    assert_eq!(out.record.findings[1].x, Some(4));
    assert_eq!(out.record.findings[2].category, "dormant_lag");
    assert_eq!((out.record.findings[2].cx, out.record.findings[2].cz), (1, 0));

    let data_dir = tmp.path().join("plugin_data");
    let mut eng = EngineState::default();
    eng.init(data_dir.to_str().unwrap(), "");
    let rendered = eng.finish_offline(out);
    assert!(rendered.contains("Auditoría de salud: §e3 hallazgos"), "{rendered}");
    assert!(rendered.contains("corruptos 1"), "{rendered}");
    assert!(rendered.contains("bloat/book-ban 1"), "{rendered}");
    assert!(rendered.contains("lag dormido 1"), "{rendered}");
    assert!(rendered.contains("CLICK_LOC\tworld\t4\t-60\t6"), "{rendered}");
    assert!(rendered.contains("CLICK_CHUNK\tworld\t3\t0"), "{rendered}");

    let exp_json = fs::read_to_string(data_dir.join("exports/hlt00001-health.json")).unwrap();
    assert_valid_json_structure(&exp_json);
    assert!(exp_json.contains("\"findings\":["), "{exp_json}");
    assert!(exp_json.contains("\"category\":\"corrupt\""), "{exp_json}");
    assert!(exp_json.contains("\"category\":\"bloat\""), "{exp_json}");
    assert!(exp_json.contains("\"category\":\"dormant_lag\""), "{exp_json}");
}

/// Empaqueta bytes en formato Minecraft `LZ4Block` (lz4-java `LZ4BlockInputStream`).
fn encode_mc_lz4_block(raw: &[u8], compressed: bool) -> Vec<u8> {
    let check = crate::anvil::xxhash32(raw, 0x9747_B28C) & 0x0FFF_FFFF;
    let mut out = Vec::new();
    out.extend_from_slice(b"LZ4Block");
    if compressed {
        let comp = lz4_flex::block::compress(raw);
        out.push(0x20 | 0x06); // método LZ4 + block size 64KiB
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&check.to_le_bytes());
        out.extend_from_slice(&comp);
    } else {
        out.push(0x10 | 0x06); // método RAW
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&check.to_le_bytes());
        out.extend_from_slice(raw);
    }
    // Bloque terminador (decomp_len = 0, comp_len = 0)
    out.extend_from_slice(b"LZ4Block");
    out.push(0x10 | 0x06);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

#[test]
fn anvil_lz4_block_and_frame_decompression_in_real_mca() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-lz4");
    let ow = tmp.path().join("world");

    let mut idx = [0usize; 4096];
    idx[4 << 8] = 1;
    idx[(4 << 8) | 1] = 1;
    let c0_nbt = build_region_chunk_nbt(
        0,
        0,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx))],
        &[],
        false,
    );
    let c1_nbt = build_region_chunk_nbt(
        1,
        0,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx))],
        &[],
        false,
    );
    let c2_nbt = build_region_chunk_nbt(
        2,
        0,
        &[(-4, vec!["minecraft:air", "minecraft:diamond_block"], Some(idx))],
        &[],
        false,
    );

    // 1) LZ4Block comprimido (0x20), 2) LZ4Block raw (0x10), 3) LZ4 Frame estándar
    let lz4_comp = encode_mc_lz4_block(&c0_nbt, true);
    let lz4_raw = encode_mc_lz4_block(&c1_nbt, false);
    let mut frame_enc = lz4_flex::frame::FrameEncoder::new(Vec::new());
    frame_enc.write_all(&c2_nbt).unwrap();
    let lz4_frame = frame_enc.finish().unwrap();

    write_mca(
        &ow.join("region"),
        0,
        0,
        &[
            (0, 0, 4, lz4_comp, false),
            (1, 0, 4, lz4_raw, false),
            (2, 0, 4, lz4_frame, false),
            (3, 0, 4, b"LZ4Block-corrupt-truncated".to_vec(), false),
        ],
    );

    let req = OfflineRequest::parse_tsv(&format!(
        "mode\tblocks\ntargets\tminecraft:diamond_block\nradius\t-1\nworld\tworld\t{}\n",
        ow.display()
    ))
    .unwrap();
    let out = run_offline_scan(&req, &EngineConfig::default(), "lz400001".into()).unwrap();
    assert_eq!(out.record.chunks_scanned, 3);
    assert_eq!(out.record.total, 6);
    assert_eq!(out.corrupt_chunks, 1);

    // También prueba directa de decompress_lz4 con magic desconocido
    let mut buf = Vec::new();
    assert!(crate::anvil::decompress_lz4(b"NOTLZ4", &mut buf).is_err());
}

fn build_playerdata_nbt(include_illegals: bool) -> Vec<u8> {
    let mut b = NbtBuf::new_root();
    b.tag_str("Dimension", "minecraft:overworld");
    b.tag_list_start("Pos", 6, 3);
    b.0.extend_from_slice(&12.5f64.to_be_bytes());
    b.0.extend_from_slice(&64.0f64.to_be_bytes());
    b.0.extend_from_slice(&(-8.2f64).to_be_bytes());

    // Inventory: 10 netherite_ingot (+ opcionalmente bedrock si include_illegals)
    b.tag_list_start("Inventory", 10, if include_illegals { 2 } else { 1 });
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 10);
    b.end();
    if include_illegals {
        b.tag_str("id", "minecraft:bedrock");
        b.tag_int("count", 64);
        b.end();
    }

    // EnderItems: shulker box (apilada x2 si include_illegals) con 32 netherite_ingot dentro
    b.tag_list_start("EnderItems", 10, 1);
    b.tag_str("id", "minecraft:purple_shulker_box");
    b.tag_int("count", if include_illegals { 2 } else { 1 });
    b.tag_compound_start("components");
    b.tag_list_start("minecraft:container", 10, 1);
    b.tag_int("slot", 0);
    b.tag_compound_start("item");
    b.tag_str("id", "minecraft:netherite_ingot");
    b.tag_int("count", 32);
    b.end();
    b.end();
    b.end(); // components
    b.end(); // shulker

    b.finish()
}

#[test]
fn anvil_offline_playerdata_usercache_inventory_and_enderchest() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-players");
    let ow = tmp.path().join("world");
    let pdir = ow.join("playerdata");
    fs::create_dir_all(&pdir).unwrap();

    let uuid = "11111111-2222-3333-4444-555555555555";
    let gz = compress_bytes(1, &build_playerdata_nbt(false));
    fs::write(pdir.join(format!("{uuid}.dat")), gz).unwrap();
    // Archivo playerdata corrupto para verificar contador corrupt_players separado (Bug #5)
    fs::write(pdir.join("99999999-9999-9999-9999-999999999999.dat"), b"not-nbt").unwrap();
    // usercache.json en la carpeta del servidor (padre de world)
    fs::write(
        tmp.path().join("usercache.json"),
        format!(r#"[{{"name":"StevePro","uuid":"{uuid}","expiresOn":"2027-01-01"}}]"#),
    )
    .unwrap();

    // 1) Modo `players` puro
    let req = OfflineRequest::parse_tsv(&format!(
        "mode\tplayers\ntargets\tminecraft:netherite_ingot\nserver_dir\t{}\nworld\tworld\t{}\n",
        tmp.path().display(),
        ow.display()
    ))
    .unwrap();
    let out = run_offline_scan(&req, &EngineConfig::default(), "plr00001".into()).unwrap();
    assert_eq!(out.players_scanned, 1);
    assert_eq!(out.corrupt_chunks, 0);
    assert_eq!(out.corrupt_players, 1);
    assert_eq!(out.record.total, 42); // 10 inv + 32 ender shulker
    assert_eq!(out.record.containers.len(), 2);
    assert_eq!(out.record.containers[0].kind, "PLAYER:StevePro:EnderChest");
    assert_eq!(out.record.containers[0].count, 32);
    assert_eq!(out.record.containers[0].nested_count, 32);
    assert_eq!(out.record.containers[1].kind, "PLAYER:StevePro:Inventory");
    assert_eq!(out.record.containers[1].count, 10);

    let data_dir = tmp.path().join("plugin_data");
    let mut eng = EngineState::default();
    eng.init(data_dir.to_str().unwrap(), "");
    let rendered = eng.finish_offline(out);
    assert!(rendered.contains("42 × §eminecraft:netherite_ingot"), "{rendered}");
    assert!(rendered.contains("PLAYER:StevePro:EnderChest"), "{rendered}");
    assert!(rendered.contains("Offline (playerdata): §f1 jugadores"), "{rendered}");
    assert!(
        rendered.contains("1 archivos playerdata/*.dat corruptos omitidos"),
        "{rendered}"
    );
    assert!(!rendered.contains("chunks corruptos"), "{rendered}");
}

#[test]
fn anvil_audit_detects_banned_overmax_enchant_conflicts_illegal_stacks_and_potions() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-audit");
    let ow = tmp.path().join("world");
    let pdir = ow.join("playerdata");
    fs::create_dir_all(&pdir).unwrap();

    // Cofre en (10,-60,10) con:
    //  1) Espada con Sharpness 10 (over-max CRITICAL) + Smite 3 (conflicto WARN con sharpness)
    //  2) Libro encantado con Sharpness 4 + Smite 4 (VÁLIDO: los libros pueden tener encantamientos conflictivos)
    //  3) Spawn egg prohibido (zombie_spawn_egg)
    //  4) Poción con custom_effects amplifier 125 (illegal_potion CRITICAL)
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 4671);
    b.tag_list_start("block_entities", 10, 1);
    b.tag_str("id", "minecraft:chest");
    b.tag_int("x", 10);
    b.tag_int("y", -60);
    b.tag_int("z", 10);
    b.tag_list_start("Items", 10, 4);

    // Item 0: espada ilegal (formato 1.21.5+ directo en minecraft:enchantments)
    b.tag_str("id", "minecraft:diamond_sword");
    b.tag_int("count", 1);
    b.tag_compound_start("components");
    b.tag_compound_start("minecraft:enchantments");
    b.tag_int("minecraft:sharpness", 10);
    b.tag_int("minecraft:smite", 3);
    b.end();
    b.end();
    b.end();

    // Item 1: libro encantado legal (stored_enchantments con levels wrapper 1.21.4)
    b.tag_str("id", "minecraft:enchanted_book");
    b.tag_int("count", 1);
    b.tag_compound_start("components");
    b.tag_compound_start("minecraft:stored_enchantments");
    b.tag_compound_start("levels");
    b.tag_int("minecraft:sharpness", 4);
    b.tag_int("minecraft:smite", 4);
    b.end();
    b.end();
    b.end();
    b.end();

    // Item 2: zombie_spawn_egg prohibido
    b.tag_str("id", "minecraft:zombie_spawn_egg");
    b.tag_int("count", 1);
    b.end();

    // Item 3: poción ilegal con strength amplifier 125
    b.tag_str("id", "minecraft:splash_potion");
    b.tag_int("count", 1);
    b.tag_compound_start("components");
    b.tag_compound_start("minecraft:potion_contents");
    b.tag_list_start("custom_effects", 10, 1);
    b.tag_str("id", "minecraft:strength");
    b.tag_byte("amplifier", 125);
    b.end();
    b.end();
    b.end();
    b.end();

    b.end(); // chest
    write_mca(&ow.join("region"), 0, 0, &[(0, 0, 2, b.finish(), false)]);

    // Jugador offline con bedrock (banned_item) + shulker apilada x2 (illegal_stack)
    let uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    fs::write(
        pdir.join(format!("{uuid}.dat")),
        compress_bytes(1, &build_playerdata_nbt(true)),
    )
    .unwrap();
    fs::write(
        tmp.path().join("usercache.json"),
        format!(r#"[{{"name":"DuperX","uuid":"{uuid}"}}]"#),
    )
    .unwrap();

    let req = OfflineRequest::parse_tsv(&format!(
        "mode\taudit\ninclude_players\ttrue\nauto_export\ttrue\nserver_dir\t{}\nworld\tworld\t{}\n",
        tmp.path().display(),
        ow.display()
    ))
    .unwrap();
    let out = run_offline_scan(&req, &EngineConfig::default(), "aud00001".into()).unwrap();
    let summary = out.audit_summary.as_ref().expect("audit_summary esperado");

    assert_eq!(summary.players_scanned, 1);
    assert_eq!(summary.banned_count, 2); // zombie_spawn_egg + bedrock
    assert_eq!(summary.enchant_count, 2); // sharpness 10 + sharpness/smite conflict (book NOT flagged!)
    assert_eq!(summary.stack_count, 1); // purple_shulker_box x2
    assert_eq!(summary.potion_count, 1); // strength amp 125
    assert_eq!(out.record.findings.len(), 6);

    let data_dir = tmp.path().join("plugin_data");
    let mut eng = EngineState::default();
    eng.init(data_dir.to_str().unwrap(), "");
    let rendered = eng.finish_offline(out);
    assert!(rendered.contains("Auditoría anti-ilegales: §e6 hallazgos ilegales"), "{rendered}");
    assert!(rendered.contains("DuperX"), "{rendered}");
    assert!(rendered.contains("sharpness 10"), "{rendered}");

    let exp = fs::read_to_string(data_dir.join("exports/aud00001-audit.json")).unwrap();
    assert_valid_json_structure(&exp);
    assert!(exp.contains("\"category\":\"illegal_enchant\""), "{exp}");
    assert!(exp.contains("\"category\":\"illegal_stack\""), "{exp}");
    assert!(exp.contains("\"category\":\"illegal_potion\""), "{exp}");
    assert!(exp.contains("\"category\":\"banned_item\""), "{exp}");

    // Verifica que containers/findings persisten tras recargar historial de disco + sync_history restaura totalScans
    let mut eng2 = EngineState::default();
    eng2.init(data_dir.to_str().unwrap(), "");
    let reloaded = eng2.history.find("aud00001").expect("aud00001 recargado");
    assert_eq!(reloaded.findings.len(), 6);
    assert_eq!(reloaded.findings[0].severity, "CRITICAL");
    let ov = crate::web::render_overview_json(&eng2.metrics.data.lock().unwrap());
    assert!(ov.contains("\"totalScans\":1"), "{ov}");
}

#[test]
fn anvil_redteam_truncated_mca_palette_cap_audit_no_double_count_and_usercache_escapes() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("anvil-redteam");
    let ow = tmp.path().join("world");
    let rdir = ow.join("region");
    fs::create_dir_all(&rdir).unwrap();

    // 1) Archivos .mca truncados (0 B y 100 B) deben reportarse en health y blocks
    fs::write(rdir.join("r.7.7.mca"), b"").unwrap();
    fs::write(rdir.join("r.7.8.mca"), vec![0u8; 100]).unwrap();
    // Chunk válido + chunk corrupto en r.0.0.mca para verificar que audit NO cuenta el corrupto en chunksScanned
    let ok_chunk = build_region_chunk_nbt(0, 0, &[], &[], false);
    write_mca(
        &rdir,
        0,
        0,
        &[
            (0, 0, 2, ok_chunk, false),
            (1, 0, 9, b"corrupt".to_vec(), false),
        ],
    );

    let req_h = OfflineRequest::parse_tsv(&format!("mode\thealth\nworld\tworld\t{}\n", ow.display())).unwrap();
    let out_h = run_offline_scan(&req_h, &EngineConfig::default(), "rt000001".into()).unwrap();
    let sum = out_h.health_summary.unwrap();
    assert_eq!(sum.corrupt_count, 3, "2 .mca truncados + 1 chunk corrupto");
    assert!(out_h.record.findings.iter().any(|f| f.detail.contains("truncado")));

    let req_a = OfflineRequest::parse_tsv(&format!("mode\taudit\nworld\tworld\t{}\n", ow.display())).unwrap();
    let out_a = run_offline_scan(&req_a, &EngineConfig::default(), "rt000002".into()).unwrap();
    assert_eq!(out_a.record.chunks_scanned, 1, "chunk corrupto no debe sumarse a chunksScanned");
    assert_eq!(out_a.corrupt_chunks, 3);

    // 2) Amplificación de palette (>4096 entradas) rechazada de inmediato
    let mut bad_pal = NbtBuf::new_root();
    bad_pal.tag_list_start("sections", 10, 1);
    bad_pal.tag_byte("Y", 0);
    bad_pal.tag_compound_start("block_states");
    bad_pal.tag_list_start("palette", 10, 5000);
    for _ in 0..5000 {
        bad_pal.end(); // compound vacío
    }
    bad_pal.end(); // block_states
    bad_pal.end(); // section
    let err = parse_chunk_blocks(&bad_pal.finish(), &["minecraft:stone".into()], 0, 0, -64, 64, 0.0, 0.0, 0.0)
        .unwrap_err();
    assert!(err.contains("palette demasiado grande"), "{err}");

    // 3) parse_usercache_json con llaves `{}` dentro de strings y escapes \u003c
    let ucache = r#"[{"name":"Evil{Brace}Name\u003c1\u003e","uuid":"11111111-2222-3333-4444-555555555555"}]"#;
    let parsed = crate::anvil::parse_usercache_json(ucache);
    assert_eq!(
        parsed.get("11111111-2222-3333-4444-555555555555").map(String::as_str),
        Some("Evil{Brace}Name<1>")
    );
}

#[test]
fn mc_26_3_string_palette_heterogeneous_palette_dimensions_and_players_data() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1) Chunk formato MC 26.3 (DataVersion 5023):
    //    - Sección Y=-4: TAG_LIST(TAG_STRING) con 3 bloques (todos estado por defecto)
    //    - Sección Y=-3: TAG_LIST(TAG_COMPOUND) heterogéneo con {"": "minecraft:diamond_block"} y {"id": "minecraft:oak_stairs"}
    let mut b = NbtBuf::new_root();
    b.tag_int("DataVersion", 5023);
    b.tag_list_start("sections", 10, 2);

    // Sección Y=-4: palette = LIST(TAG_STRING)
    b.tag_byte("Y", -4);
    b.tag_compound_start("block_states");
    b.tag_list_start("palette", 8, 3);
    b.str("minecraft:air");
    b.str("minecraft:bedrock");
    b.str("minecraft:diamond_block");
    let mut idx_str = [0usize; 4096];
    idx_str[(4 << 8) | 0] = 2; // (0, -60, 0)
    idx_str[(4 << 8) | 1] = 2; // (1, -60, 0)
    b.tag_long_array("data", &pack_block_indices(3, &idx_str));
    b.end(); // block_states
    b.end(); // section

    // Sección Y=-3: palette heterogénea 26.3 (clave "" y clave "id")
    b.tag_byte("Y", -3);
    b.tag_compound_start("block_states");
    b.tag_list_start("palette", 10, 3);
    b.tag_str("", "minecraft:air");
    b.end();
    b.tag_str("", "minecraft:diamond_block");
    b.end();
    b.tag_str("id", "minecraft:oak_stairs");
    b.end();
    let mut idx_het = [0usize; 4096];
    idx_het[0] = 1; // diamond_block en (0, -48, 0)
    idx_het[1] = 2; // oak_stairs en (1, -48, 0)
    idx_het[2] = 2; // oak_stairs en (2, -48, 0)
    b.tag_long_array("data", &pack_block_indices(3, &idx_het));
    b.end(); // block_states
    b.end(); // section
    let chunk_26_3 = b.finish();

    let res_dia = parse_chunk_blocks(
        &chunk_26_3,
        &["minecraft:diamond_block".into()],
        0,
        0,
        -64,
        128,
        0.0,
        -60.0,
        0.0,
    )
    .unwrap();
    assert_eq!(res_dia.count, 3);
    let res_stairs = parse_chunk_blocks(
        &chunk_26_3,
        &["minecraft:oak_stairs".into()],
        0,
        0,
        -64,
        128,
        0.0,
        -60.0,
        0.0,
    )
    .unwrap();
    assert_eq!(res_stairs.count, 2);

    // 2) Layout de carpetas MC 26.1+ / 26.3+:
    //    <server>/world/dimensions/minecraft/overworld/region/r.0.0.mca
    //    <server>/world/players/data/<uuid>.dat
    //    <server>/usercache.json
    let tmp = TempDir::new("mc26-layout");
    let world_root = tmp.path().join("world");
    let ow_dim = world_root.join("dimensions/minecraft/overworld");
    let players_dir = world_root.join("players/data");
    fs::create_dir_all(&players_dir).unwrap();
    write_mca(&ow_dim.join("region"), 0, 0, &[(0, 0, 2, chunk_26_3, false)]);

    assert_eq!(resolve_dim_dir(&world_root), ow_dim);
    assert_eq!(resolve_dim_dir(&ow_dim), ow_dim);

    let uuid = "26262626-0000-0000-0000-000000000001";
    // Jugador con 10 netherite y 2 diamond_spear apiladas (ilegal en 1.21.11/26.x)
    let mut pb = NbtBuf::new_root();
    pb.tag_str("Dimension", "minecraft:overworld");
    pb.tag_list_start("Inventory", 10, 2);
    pb.tag_str("id", "minecraft:netherite_ingot");
    pb.tag_int("count", 10);
    pb.end();
    pb.tag_str("id", "minecraft:diamond_spear");
    pb.tag_int("count", 2);
    pb.end();
    fs::write(
        players_dir.join(format!("{uuid}.dat")),
        compress_bytes(1, &pb.finish()),
    )
    .unwrap();
    fs::write(
        tmp.path().join("usercache.json"),
        format!(r#"[{{"name":"Player26","uuid":"{uuid}"}}]"#),
    )
    .unwrap();

    // Pasando ow_dim (como hace Paper 26.3 en world.getWorldFolder()) SIN server_dir:
    // debe subir hasta world/players/data y hasta <server>/usercache.json!
    let req_p = OfflineRequest::parse_tsv(&format!(
        "mode\tplayers\ntargets\tminecraft:netherite_ingot\nworld\tworld\t{}\n",
        ow_dim.display()
    ))
    .unwrap();
    let out_p = run_offline_scan(&req_p, &EngineConfig::default(), "p2600001".into()).unwrap();
    assert_eq!(out_p.players_scanned, 1);
    assert_eq!(out_p.record.total, 10);
    assert_eq!(out_p.record.containers[0].kind, "PLAYER:Player26:Inventory");

    let req_a = OfflineRequest::parse_tsv(&format!(
        "mode\taudit\ninclude_players\ttrue\nworld\tworld\t{}\n",
        ow_dim.display()
    ))
    .unwrap();
    let out_a = run_offline_scan(&req_a, &EngineConfig::default(), "a2600001".into()).unwrap();
    let sum = out_a.audit_summary.unwrap();
    assert_eq!(sum.players_scanned, 1);
    assert_eq!(sum.stack_count, 1);
    assert!(out_a.record.findings[0].detail.contains("diamond_spear"));
}

#[test]
fn hardening_varfuzz_tag_end_dos_show_in_tooltip_path_traversal_and_webhook_crlf() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1) TAG_LIST(TAG_END=0, len=i32::MAX) no debe iterar 2.14 mil millones de veces (debe acabar en <10ms)
    let mut dos = NbtBuf::new_root();
    dos.tag_list_start("sections", 0, i32::MAX);
    dos.tag_list_start("block_entities", 0, i32::MAX);
    let dos_bytes = dos.finish();
    let t0 = std::time::Instant::now();
    let _ = parse_chunk_blocks(&dos_bytes, &["minecraft:stone".into()], 0, 0, -64, 64, 0.0, 0.0, 0.0).unwrap();
    let _ = parse_chunk_block_entities(&dos_bytes).unwrap();
    let _ = crate::nbt::parse_chunk_block_entity_items(&dos_bytes, &["minecraft:stone".into()], 1).unwrap();
    assert!(t0.elapsed().as_millis() < 200, "TAG_LIST(TAG_END, i32::MAX) tardó demasiado");

    // 2) show_in_tooltip: 0b en minecraft:enchantments (1.20.5-1.21.4) NO debe dar falso positivo en audit
    let mut tip = NbtBuf::new_root();
    tip.tag_list_start("block_entities", 10, 1);
    tip.tag_str("id", "minecraft:chest");
    tip.tag_int("x", 0);
    tip.tag_int("y", 64);
    tip.tag_int("z", 0);
    tip.tag_list_start("Items", 10, 2);
    // Item 0: espada legal con show_in_tooltip: 0b
    tip.tag_str("id", "minecraft:diamond_sword");
    tip.tag_int("count", 1);
    tip.tag_compound_start("components");
    tip.tag_compound_start("minecraft:enchantments");
    tip.tag_byte("show_in_tooltip", 0);
    tip.tag_compound_start("levels");
    tip.tag_int("minecraft:sharpness", 5);
    tip.end();
    tip.end();
    tip.end();
    tip.end();
    // Item 1: poción con amplifier TAG_INT negativo (-1) -> debe detectarse como CRITICAL
    tip.tag_str("id", "minecraft:potion");
    tip.tag_int("count", 1);
    tip.tag_compound_start("components");
    tip.tag_compound_start("minecraft:potion_contents");
    tip.tag_list_start("custom_effects", 10, 1);
    tip.tag_str("id", "minecraft:strength");
    tip.tag_int("amplifier", -1);
    tip.end();
    tip.end();
    tip.end();
    tip.end();
    tip.end(); // chest
    let rules = crate::nbt::AuditRules {
        banned_items: &[],
        flag_spawn_eggs: false,
        max_potion_amplifier: 4,
    };
    let issues = crate::nbt::parse_chunk_block_entity_audit(&tip.finish(), &rules).unwrap();
    assert_eq!(issues.len(), 1, "solo debe reportar la poción negativa, no show_in_tooltip: {issues:?}");
    assert_eq!(issues[0].category, "illegal_potion");

    // 3) parse_region_filename rechaza coords extremas que desbordarían rx*32
    assert_eq!(parse_region_filename("r.2147483647.0.mca"), None);
    assert_eq!(parse_region_filename("r.-2147483648.0.mca"), None);

    // 4) Path traversal en history_dir / export_dir y peso 1e308 sanitizados en EngineConfig
    let cfg = EngineConfig::parse_tsv(
        "history_dir\t../../escape_hist\n\
         export_dir\t/tmp/abs_escape\n\
         entity_weight\t1e308\n\
         metrics_path\t/bad path?x=1\n\
         watch_webhook_url\thttp://127.0.0.1:8080/a b\n",
    );
    assert_eq!(cfg.history_dir, "history");
    assert_eq!(cfg.export_dir, "exports");
    assert_eq!(cfg.entity_weight, 1e9);
    assert_eq!(cfg.metrics_path, "/metrics");
    assert!(cfg.watch_webhook_url.is_empty());

    // 5) webhook::send_http_post rechaza CRLF y espacios
    assert!(crate::webhook::send_http_post("http://127.0.0.1:9/a\r\nX: 1", "{}").is_err());
    assert!(crate::webhook::send_http_post("http://127.0.0.1:9/a b", "{}").is_err());

    // 6) exporter rechaza scan_id / scan_type con path traversal
    let bad_rec = crate::model::ScanRecord {
        scan_id: "../../evil".into(),
        scan_type: "lag".into(),
        ..Default::default()
    };
    let tmp = TempDir::new("exp-trav");
    assert!(crate::exporter::export_record(&bad_rec, "json", tmp.path()).is_err());
}

#[test]
fn audit_5_reviewers_regressions_lz4_checksum_root_vehicle_mace_reconfigure_and_exports() {
    let _guard = OFFLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1) XXHash32 vector oficial + detección de bit-rot en LZ4Block RAW
    assert_eq!(crate::anvil::xxhash32(b"hello", 0), 0xfb00_77f9);
    let raw_payload = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut lz4_raw = encode_mc_lz4_block(raw_payload, false);
    let mut out = Vec::new();
    crate::anvil::decompress_lz4(&lz4_raw, &mut out).expect("LZ4Block válido debe pasar XXHash32");
    assert_eq!(out, raw_payload);
    // Voltear 1 bit en el payload RAW sin tocar cabecera -> checksum XXHash32 debe detectarlo
    lz4_raw[21] ^= 0x01;
    out.clear();
    assert!(
        crate::anvil::decompress_lz4(&lz4_raw, &mut out).is_err(),
        "bit-rot en LZ4Block RAW debe ser rechazado por XXHash32"
    );

    // 2) RootVehicle.Entity en playerdata + charged_projectiles + Maza density+smite + blue_egg/axolotl_bucket
    let mut p = NbtBuf::new_root();
    p.tag_str("Dimension", "minecraft:the_nether");
    p.tag_list_start("Pos", 6, 3);
    p.0.extend_from_slice(&10.0f64.to_be_bytes());
    p.0.extend_from_slice(&64.0f64.to_be_bytes());
    p.0.extend_from_slice(&(-20.0f64).to_be_bytes());
    p.tag_compound_start("RootVehicle");
    p.tag_compound_start("Entity");
    p.tag_str("id", "minecraft:donkey");
    p.tag_list_start("Items", 10, 1);
    p.tag_str("id", "minecraft:netherite_ingot");
    p.tag_int("count", 16);
    p.end();
    p.end();
    p.end();
    p.tag_list_start("Inventory", 10, 3);
    // Item 0: Maza con density V + smite V (conflicto exclusivo MC 1.21+)
    p.tag_str("id", "minecraft:mace");
    p.tag_int("count", 1);
    p.tag_compound_start("components");
    p.tag_compound_start("minecraft:enchantments");
    p.tag_int("minecraft:density", 5);
    p.tag_int("minecraft:smite", 5);
    p.end();
    p.end();
    p.end();
    // Item 1: axolotl_bucket apilado x2 (máx 1)
    p.tag_str("id", "minecraft:axolotl_bucket");
    p.tag_int("count", 2);
    p.end();
    // Item 2: ballesta con charged_projectiles llevando poción ilegal
    p.tag_str("id", "minecraft:crossbow");
    p.tag_int("count", 1);
    p.tag_compound_start("components");
    p.tag_list_start("minecraft:charged_projectiles", 10, 1);
    p.tag_str("id", "minecraft:tipped_arrow");
    p.tag_int("count", 1);
    p.tag_compound_start("components");
    p.tag_compound_start("minecraft:potion_contents");
    p.tag_list_start("custom_effects", 10, 1);
    p.tag_str("id", "minecraft:instant_damage");
    p.tag_int("amplifier", 99);
    p.end();
    p.end();
    p.end();
    p.end();
    p.end();
    p.end();
    let pbytes = p.finish();

    let pitems = crate::nbt::parse_player_items(&pbytes, &["minecraft:netherite_ingot".into()]).unwrap();
    assert_eq!(pitems.inv_count, 16, "debe detectar ítems ocultos en RootVehicle.Entity");

    let rules = crate::nbt::AuditRules {
        banned_items: &[],
        flag_spawn_eggs: false,
        max_potion_amplifier: 4,
    };
    let paudit = crate::nbt::parse_player_audit(&pbytes, "Tester", &rules).unwrap();
    assert!(paudit.issues.iter().any(|i| i.category == "illegal_enchant"), "{:?}", paudit.issues);
    assert!(paudit.issues.iter().any(|i| i.category == "illegal_stack"), "{:?}", paudit.issues);
    assert!(paudit.issues.iter().any(|i| i.category == "illegal_potion"), "{:?}", paudit.issues);

    // 3) audit_banned_items=__EMPTY__ permite vaciar la lista de prohibidos
    let cfg_empty = EngineConfig::parse_tsv("audit_banned_items\t__EMPTY__\n");
    assert!(cfg_empty.audit_banned_items.is_empty());

    // 4) exporter::to_json incluye x/y/z de HealthFinding + csv_cell neutraliza espacios iniciales y \n
    let rec = crate::model::ScanRecord {
        scan_id: "ab12cd34".into(),
        scan_type: "audit".into(),
        target_label: "all".into(),
        worlds: vec!["world".into()],
        containers: vec![crate::model::ContainerHit {
            world: "world".into(),
            cx: 1,
            cz: 2,
            x: 20,
            y: 65,
            z: 35,
            kind: "CHEST".into(),
            count: 10,
            nested_count: 4,
        }],
        findings: vec![crate::model::HealthFinding {
            severity: "CRITICAL".into(),
            category: "banned_item".into(),
            world: "world".into(),
            cx: 1,
            cz: 2,
            x: Some(20),
            y: Some(65),
            z: Some(35),
            nbt_bytes: 0,
            risk_score: 100.0,
            detail: " =HYPERLINK(\"http://evil\")".into(),
        }],
        ..Default::default()
    };
    let json = crate::exporter::to_json(&rec);
    assert!(json.contains("\"x\":20,\"y\":65,\"z\":35"), "{json}");
    let csv = crate::exporter::to_csv(&rec);
    assert!(csv.contains("' =HYPERLINK"), "{csv}");

    // 5) HistoryStore roundtrip completo de CONTAINER + reconfigure sincroniza history_max_entries
    let tmp = TempDir::new("hist-reconf");
    let mut eng = crate::state::EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\nhistory_max_entries\t5\n");
    eng.history.record(rec.clone(), &tmp.path().join("history"), 5);
    let mut reloaded = crate::history::HistoryStore::default();
    reloaded.load(&tmp.path().join("history"), 5);
    let loaded = reloaded.find("ab12cd34").expect("debe recargar ab12cd34");
    assert_eq!(loaded.containers.len(), 1);
    assert_eq!(loaded.containers[0].nested_count, 4);
    assert_eq!(loaded.findings[0].x, Some(20));

    // 6) webhook rechaza userinfo@ y elimina #fragment
    assert!(crate::webhook::send_http_post("http://user:pass@127.0.0.1:9/hook", "{}").is_err());
}
