use crate::model::EngineConfig;
use crate::scanner;

#[test]
fn scanner_negative_chunk_coords_and_negative_min_y_exact_distance() {
    // chunk (-3, -5) -> x in [-48..-33], z in [-80..-65], min_y = -64, height = 4
    let mut buf = vec![0i32; 256 * 4];
    // Bloque 1: ly=0 (y=-64), lz=2 (z=-78), lx=3 (x=-45)
    let idx1 = 0 * 256 + 2 * 16 + 3;
    buf[idx1] = 77;
    // Bloque 2: ly=3 (y=-61), lz=10 (z=-70), lx=15 (x=-33)
    let idx2 = 3 * 256 + 10 * 16 + 15;
    buf[idx2] = 77;

    let res = scanner::scan_block_ids(&buf, &[77], -3, -5, -64, 4, -42.0, -60.0, -78.0).unwrap();
    assert_eq!(res.count, 2);
    let (nx, ny, nz, dist) = res.nearest.expect("debe encontrar bloque más cercano");
    assert_eq!((nx, ny, nz), (-45, -64, -78));
    assert!(
        (dist - 5.0).abs() < 1e-9,
        "distancia esperada 5.0, obtuvo {dist}"
    );
}

#[test]
fn scanner_single_multi_target_and_zero_matches() {
    let mut buf = vec![0i32; 256 * 2];
    buf[0] = 42;
    buf[5] = 42;
    buf[324] = 99; // ly=1, rem=68 -> lz=4, lx=4

    let single = scanner::scan_block_ids(&buf, &[42], 0, 0, 60, 2, 0.0, 60.0, 0.0).unwrap();
    assert_eq!(single.count, 2);
    assert_eq!(single.nearest.unwrap().0, 0);
    assert!((single.nearest.unwrap().3 - 0.0).abs() < 1e-9);

    let multi = scanner::scan_block_ids(&buf, &[42, 99, 123], 0, 0, 60, 2, 4.0, 61.0, 4.0).unwrap();
    assert_eq!(multi.count, 3);
    let (nx, ny, nz, dist) = multi.nearest.unwrap();
    assert_eq!((nx, ny, nz), (4, 61, 4));
    assert!((dist - 0.0).abs() < 1e-9);

    let none = scanner::scan_block_ids(&buf, &[555], 0, 0, 60, 2, 0.0, 60.0, 0.0).unwrap();
    assert_eq!(none.count, 0);
    assert!(none.nearest.is_none());
}

#[test]
fn scanner_rejects_invalid_arguments() {
    assert!(scanner::scan_block_ids(&[], &[1], 0, 0, 0, 0, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&vec![0; 256], &[1], 0, 0, 0, -2, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&vec![0; 256], &[], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&[1, 2, 3], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&vec![0; 257], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
}

#[test]
fn scanner_tile_batch_negative_coords_multi_world_and_errors() {
    let input = "\
        CHUNK\tworld\t-1\t-1\t0.0\t64.0\t0.0\n\
        TILE\t-1\t64\t-1\n\
        TILE\t-16\t64\t-16\n\
        CHUNK\tworld\t-2\t-2\t0.0\t64.0\t0.0\n\
        TILE\t-17\t64\t-17\n\
        CHUNK\tworld_nether\t1\t0\t16.0\t70.0\t0.0\n\
        TILE\t16\t70\t0\n";
    let res = scanner::parse_tile_batch(input).unwrap();
    assert_eq!(res.total, 4);
    assert_eq!(
        res.chunks,
        vec![
            ("world".to_string(), -2, -2, 1),
            ("world".to_string(), -1, -1, 2),
            ("world_nether".to_string(), 1, 0, 1),
        ]
    );
    let n = res.nearest.unwrap();
    assert_eq!(n.world, "world_nether");
    assert_eq!((n.x, n.y, n.z), (16, 70, 0));
    assert!((n.distance - 0.0).abs() < 1e-9);

    let err_x_pos =
        scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t16\t64\t0\n")
            .unwrap_err();
    assert!(err_x_pos.contains("fuera del chunk"), "{err_x_pos}");
    let err_x_neg =
        scanner::parse_tile_batch("CHUNK\tworld\t-1\t-1\t0.0\t0.0\t0.0\nTILE\t-17\t64\t-1\n")
            .unwrap_err();
    assert!(err_x_neg.contains("fuera del chunk"), "{err_x_neg}");
    let err_z_pos =
        scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t0\t64\t16\n")
            .unwrap_err();
    assert!(err_z_pos.contains("fuera del chunk"), "{err_z_pos}");
    let err_z_neg =
        scanner::parse_tile_batch("CHUNK\tworld\t-1\t-1\t0.0\t0.0\t0.0\nTILE\t-1\t64\t-17\n")
            .unwrap_err();
    assert!(err_z_neg.contains("fuera del chunk"), "{err_z_neg}");
    assert!(scanner::parse_tile_batch("TILE\t0\t64\t0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t1\t2\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\txyz\t0\t0.0\t0.0\t0.0\n").is_err());
    assert!(
        scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t1\tmal\t0\n").is_err()
    );
}

#[test]
fn scanner_stats_batch_custom_weights_multi_world_ties_and_errors() {
    let mut cfg = EngineConfig::default();
    cfg.entity_weight = 2.0;
    cfg.tile_weight = 3.0;
    cfg.hopper_weight = 10.0;
    cfg.spawner_weight = 8.0;

    let input = "\
        CHUNK\tworld\t1\t0\t5\t2\n\
        ENTITY\tworld\t1\t0\tZOMBIE\t5\n\
        TILE\tworld\t1\t0\tHOPPER\t1\n\
        TILE\tworld\t1\t0\tSPAWNER\t1\n\
        CHUNK\tworld_nether\t-1\t0\t17\t0\n\
        ENTITY\tworld_nether\t-1\t0\tPIGLIN\t17\n\
        CHUNK\tworld\t0\t0\t17\t0\n\
        ENTITY\tworld\t0\t0\tCOW\t17\n\
        CHUNK\tworld\t0\t-1\t17\t0\n\
        ENTITY\tworld\t0\t-1\tSHEEP\t17\n";

    let res = scanner::analyze_stats_batch(input, &cfg).unwrap();
    assert_eq!(res.chunks.len(), 4);
    for c in &res.chunks {
        assert!((c.score - 34.0).abs() < 1e-9, "score inesperado en {:?}", c);
    }
    let ordered: Vec<(&str, i32, i32)> = res
        .chunks
        .iter()
        .map(|c| (c.world.as_str(), c.x, c.z))
        .collect();
    assert_eq!(
        ordered,
        vec![
            ("world", 0, -1),
            ("world", 0, 0),
            ("world", 1, 0),
            ("world_nether", -1, 0),
        ]
    );
    assert_eq!(res.chunks[2].hoppers, 1);
    assert_eq!(res.chunks[2].spawners, 1);
    assert_eq!(res.entity_totals["ZOMBIE"], 5);
    assert_eq!(res.entity_totals["PIGLIN"], 17);
    assert_eq!(res.tile_totals["HOPPER"], 1);
    assert_eq!(res.tile_totals["SPAWNER"], 1);

    assert!(scanner::analyze_stats_batch("CHUNK\tworld\t0\t0\n", &cfg).is_err());
    assert!(scanner::analyze_stats_batch("ENTITY\tworld\t0\t0\tZOMBIE\n", &cfg).is_err());
    assert!(scanner::analyze_stats_batch("TILE\tworld\t0\t0\tHOPPER\tno_num\n", &cfg).is_err());
}

#[test]
fn scanner_all_eight_chunk_corners_positive_and_negative_chunks() {
    let min_y = -64;
    let height = 16; // max_y = -49
    let corners = [
        (0usize, 0usize, 0usize),
        (15, 0, 0),
        (0, 0, 15),
        (15, 0, 15),
        (0, 15, 0),
        (15, 15, 0),
        (0, 15, 15),
        (15, 15, 15),
    ];

    for (cx, cz) in [(2, 3), (-4, -2)] {
        for (lx, ly, lz) in corners {
            let mut buf = vec![0i32; 256 * height as usize];
            let idx = ly * 256 + lz * 16 + lx;
            buf[idx] = 777;

            let exp_x = cx * 16 + lx as i32;
            let exp_y = min_y + ly as i32;
            let exp_z = cz * 16 + lz as i32;

            let res = scanner::scan_block_ids(
                &buf,
                &[777],
                cx,
                cz,
                min_y,
                height,
                exp_x as f64,
                exp_y as f64,
                exp_z as f64,
            )
            .unwrap();
            assert_eq!(res.count, 1);
            let (nx, ny, nz, dist) = res.nearest.expect("esquina debe detectarse");
            assert_eq!((nx, ny, nz), (exp_x, exp_y, exp_z));
            assert!(dist.abs() < 1e-9);
        }
    }
}

#[test]
fn scanner_saturated_chunk_all_blocks_match() {
    let height = 3;
    let buf = vec![55i32; 256 * height as usize];
    let res = scanner::scan_block_ids(&buf, &[55], 0, 0, 60, height, 7.2, 61.1, 8.4).unwrap();
    assert_eq!(res.count, 256 * height as i64);
    let (nx, ny, nz, dist) = res.nearest.unwrap();
    assert_eq!((nx, ny, nz), (7, 61, 8));
    let expected_dist = (0.2f64.powi(2) + 0.1f64.powi(2) + 0.4f64.powi(2)).sqrt();
    assert!((dist - expected_dist).abs() < 1e-9);
}

#[test]
fn scanner_multi_target_only_last_target_matches() {
    let mut buf = vec![1i32; 256 * 2];
    buf[256 + 3 * 16 + 9] = 40; // ly=1, lz=3, lx=9
    buf[5 * 16 + 2] = 40; // ly=0, lz=5, lx=2
    let res = scanner::scan_block_ids(&buf, &[10, 20, 30, 40], 1, -1, 10, 2, 18.0, 10.0, -11.0)
        .unwrap();
    assert_eq!(res.count, 2);
    let (nx, ny, nz, dist) = res.nearest.unwrap();
    // chunk (1, -1): x = 16 + 2 = 18, y = 10 + 0 = 10, z = -16 + 5 = -11
    assert_eq!((nx, ny, nz), (18, 10, -11));
    assert!(dist.abs() < 1e-9);
}

#[test]
fn scanner_distance_tie_deterministic_first_index() {
    let mut buf = vec![0i32; 256];
    // (0, 0, 0) y (2, 0, 0) están ambos a distancia exacta 1.0 del origen (1.0, 0.0, 0.0)
    buf[0] = 88;
    buf[2] = 88;
    let res = scanner::scan_block_ids(&buf, &[88], 0, 0, 0, 1, 1.0, 0.0, 0.0).unwrap();
    assert_eq!(res.count, 2);
    let (nx, ny, nz, dist) = res.nearest.unwrap();
    assert_eq!((nx, ny, nz), (0, 0, 0));
    assert!((dist - 1.0).abs() < 1e-9);
}

#[test]
fn scanner_tile_batch_empty_chunks_registered_with_zero() {
    let input = "\
        CHUNK\tworld_nether\t3\t-2\t0.0\t64.0\t0.0\n\
        CHUNK\tworld\t0\t0\t0.0\t64.0\t0.0\n\
        CHUNK\tworld\t-1\t2\t0.0\t64.0\t0.0\n";
    let res = scanner::parse_tile_batch(input).unwrap();
    assert_eq!(res.total, 0);
    assert!(res.nearest.is_none());
    assert_eq!(
        res.chunks,
        vec![
            ("world".to_string(), -1, 2, 0),
            ("world".to_string(), 0, 0, 0),
            ("world_nether".to_string(), 3, -2, 0),
        ]
    );
}

#[test]
fn scanner_tile_batch_ignores_unknown_blank_lines_and_picks_later_nearest() {
    let input = "\
        \n\
        COMMENT\tignorado\n\
        CHUNK\tworld\t0\t0\t12.0\t70.0\t13.0\n\
        \n\
        TILE\t0\t64\t0\n\
        UNKNOWN\t1\t2\t3\n\
        TILE\t5\t68\t5\n\
        TILE\t12\t70\t12\n";
    let res = scanner::parse_tile_batch(input).unwrap();
    assert_eq!(res.total, 3);
    assert_eq!(res.chunks, vec![("world".to_string(), 0, 0, 3)]);
    let n = res.nearest.unwrap();
    assert_eq!((n.x, n.y, n.z), (12, 70, 12));
    assert!((n.distance - 1.0).abs() < 1e-9);
}

#[test]
fn scanner_tile_batch_negative_decimal_origin_and_origin_z_parse_errors() {
    let input = "\
        CHUNK\tworld\t-1\t-2\t-12.5\t-60.25\t-19.75\n\
        TILE\t-12\t-60\t-20\n";
    let res = scanner::parse_tile_batch(input).unwrap();
    assert_eq!(res.total, 1);
    let n = res.nearest.unwrap();
    let expected = (0.5f64.powi(2) + 0.25f64.powi(2) + (-0.25f64).powi(2)).sqrt();
    assert!((n.distance - expected).abs() < 1e-9);

    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\tbad\t0\t0\t0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\tbad\t0\t0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0\tbad\t0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0\t0\tbad\n").is_err());
    assert!(
        scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0\t0\t0\nTILE\tbad\t64\t0\n").is_err()
    );
    assert!(
        scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0\t0\t0\nTILE\t0\t64\tbad\n").is_err()
    );
}

#[test]
fn scanner_stats_batch_accumulates_repeated_chunk_entity_tile_and_zero_weights() {
    let mut cfg = EngineConfig::default();
    cfg.entity_weight = 0.0;
    cfg.tile_weight = 0.0;
    cfg.hopper_weight = 0.0;
    cfg.spawner_weight = 0.0;

    let input = "\
        CHUNK\tworld\t2\t1\t3\t1\n\
        CHUNK\tworld\t2\t1\t4\t2\n\
        ENTITY\tworld\t2\t1\tZOMBIE\t3\n\
        ENTITY\tworld\t2\t1\tZOMBIE\t4\n\
        TILE\tworld\t2\t1\tHOPPER\t1\n\
        TILE\tworld\t2\t1\tHOPPER\t2\n\
        TILE\tworld\t2\t1\tSPAWNER\t1\n\
        CHUNK\tworld\t0\t0\t1\t0\n";

    let res = scanner::analyze_stats_batch(input, &cfg).unwrap();
    assert_eq!(res.chunks.len(), 2);
    // Ambos tienen score 0.0 -> orden por (world, x, z): (0,0) luego (2,1)
    assert_eq!((res.chunks[0].x, res.chunks[0].z), (0, 0));
    assert_eq!((res.chunks[1].x, res.chunks[1].z), (2, 1));
    assert!((res.chunks[1].score - 0.0).abs() < 1e-9);
    assert_eq!(res.chunks[1].entities, 7);
    assert_eq!(res.chunks[1].tiles, 3);
    assert_eq!(res.chunks[1].hoppers, 3);
    assert_eq!(res.chunks[1].spawners, 1);
    assert_eq!(res.entity_totals["ZOMBIE"], 7);
    assert_eq!(res.tile_totals["HOPPER"], 3);
    assert_eq!(res.tile_totals["SPAWNER"], 1);
}

#[test]
fn scanner_stats_batch_tiles_only_and_non_hopper_spawner_tiles() {
    let cfg = EngineConfig::default(); // tile_weight=2.0, hopper_weight=5.0
    let input = "\
        CHUNK\tworld\t0\t0\t0\t5\n\
        TILE\tworld\t0\t0\tCHEST\t2\n\
        TILE\tworld\t0\t0\tFURNACE\t2\n\
        TILE\tworld\t0\t0\tBARREL\t1\n\
        CHUNK\tworld\t1\t0\t0\t1\n\
        TILE\tworld\t1\t0\tHOPPER\t1\n";

    let res = scanner::analyze_stats_batch(input, &cfg).unwrap();
    assert!(res.entity_totals.is_empty());
    assert_eq!(res.tile_totals["CHEST"], 2);
    assert_eq!(res.tile_totals["FURNACE"], 2);
    assert_eq!(res.tile_totals["BARREL"], 1);
    assert_eq!(res.tile_totals["HOPPER"], 1);

    // (0,0): 5*2.0 = 10.0, hoppers=0, spawners=0
    // (1,0): 1*2.0 + 1*5.0 = 7.0, hoppers=1, spawners=0
    assert_eq!((res.chunks[0].x, res.chunks[0].z), (0, 0));
    assert!((res.chunks[0].score - 10.0).abs() < 1e-9);
    assert_eq!(res.chunks[0].hoppers, 0);
    assert_eq!(res.chunks[0].spawners, 0);

    assert_eq!((res.chunks[1].x, res.chunks[1].z), (1, 0));
    assert!((res.chunks[1].score - 7.0).abs() < 1e-9);
    assert_eq!(res.chunks[1].hoppers, 1);
    assert_eq!(res.chunks[1].spawners, 0);
}
