use crate::analysis;
use crate::model::{ChunkRecord, ScanRecord};
use std::collections::BTreeMap;

#[test]
fn analysis_diff_positive_negative_appear_disappear_modes_and_identical() {
    let a = ScanRecord {
        scan_id: "aaaa0001".into(),
        scan_type: "lag".into(),
        target_label: "lag".into(),
        worlds: vec!["world".into()],
        total: 30,
        entity_totals: BTreeMap::from([("ZOMBIE".into(), 20), ("COW".into(), 10)]),
        tile_totals: BTreeMap::from([("HOPPER".into(), 2)]),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 15.0, entities: 15, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, score: 5.0, entities: 5, ..Default::default() },
        ],
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "bbbb0002".into(),
        scan_type: "lag".into(),
        target_label: "lag".into(),
        worlds: vec!["world".into()],
        total: 42,
        entity_totals: BTreeMap::from([("ZOMBIE".into(), 38), ("COW".into(), 4)]),
        tile_totals: BTreeMap::from([("HOPPER".into(), 1), ("SPAWNER".into(), 2)]),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 25.0, entities: 25, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 3, z: 0, score: 12.0, entities: 12, ..Default::default() },
        ],
        ..Default::default()
    };

    let diff = analysis::diff_records(&a, &b).unwrap();
    assert_eq!(diff.delta_total, 12);
    assert_eq!(diff.ent_delta, 12);
    assert_eq!(diff.tile_delta, 1);
    assert_eq!(diff.chunk_deltas.len(), 4);
    assert_eq!((diff.chunk_deltas[0].x, diff.chunk_deltas[0].delta), (0, 15.0));
    assert_eq!((diff.chunk_deltas[1].x, diff.chunk_deltas[1].delta), (3, 12.0));
    assert_eq!((diff.chunk_deltas[2].x, diff.chunk_deltas[2].delta), (1, -10.0));
    assert_eq!((diff.chunk_deltas[3].x, diff.chunk_deltas[3].delta), (2, -5.0));

    let same = analysis::diff_records(&a, &a).unwrap();
    assert!(same.chunk_deltas.is_empty());
    assert_eq!(same.delta_total, 0);
    let formatted_same = analysis::format_diff_output(&a, &a, &same, 10);
    assert!(formatted_same.contains("Sin cambios relevantes"));

    let ba = ScanRecord {
        scan_id: "blk1".into(),
        scan_type: "blocks".into(),
        target_label: "minecraft:diamond_block".into(),
        total: 5,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, count: 5, ..Default::default() },
        ],
        ..Default::default()
    };
    let bb = ScanRecord {
        scan_id: "blk2".into(),
        scan_type: "blocks".into(),
        target_label: "minecraft:diamond_block".into(),
        total: 9,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, count: 2, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, count: 7, ..Default::default() },
        ],
        ..Default::default()
    };
    let bdiff = analysis::diff_records(&ba, &bb).unwrap();
    assert_eq!(bdiff.delta_total, 4);
    assert_eq!(bdiff.chunk_deltas[0].x, 1);
    assert!((bdiff.chunk_deltas[0].delta - 7.0).abs() < 1e-9);
    assert_eq!(bdiff.chunk_deltas[1].x, 0);
    assert!((bdiff.chunk_deltas[1].delta - (-3.0)).abs() < 1e-9);

    assert!(analysis::diff_records(&ba, &b).is_err());
}

#[test]
fn analysis_clusters_world_isolation_4_connected_u_shape_blocks_and_min_value() {
    let scan = ScanRecord {
        scan_id: "clust001".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 1, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 2, score: 2.0, entities: 2, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 2, score: 2.0, entities: 2, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 2, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 1, score: 12.0, entities: 10, tiles: 1, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 3, z: -1, score: 8.0, entities: 8, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 20.0, entities: 20, ..Default::default() },
        ],
        ..Default::default()
    };

    let clusters = analysis::find_clusters(&scan, 0.0001);
    assert_eq!(clusters.len(), 3);
    assert_eq!(clusters[0].world, "world");
    assert_eq!(clusters[0].chunk_count, 7);
    assert!((clusters[0].total_value - 36.0).abs() < 1e-9);
    assert_eq!((clusters[0].peak_x, clusters[0].peak_z), (2, 1));
    assert_eq!((clusters[0].min_x, clusters[0].max_x, clusters[0].min_z, clusters[0].max_z), (0, 2, 0, 2));
    assert_eq!(clusters[1].world, "world_nether");
    assert_eq!(clusters[1].chunk_count, 1);
    assert!((clusters[1].total_value - 20.0).abs() < 1e-9);
    assert_eq!(clusters[2].world, "world");
    assert_eq!(clusters[2].chunk_count, 1);
    assert_eq!((clusters[2].peak_x, clusters[2].peak_z), (3, -1));

    let filtered = analysis::find_clusters(&scan, 3.0);
    assert_eq!(filtered.len(), 4);
    assert_eq!(filtered[0].chunk_count, 3);
    assert!((filtered[0].total_value - 22.0).abs() < 1e-9);

    let blocks_scan = ScanRecord {
        scan_id: "blkclust".into(),
        scan_type: "blocks".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, count: 3, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 1, count: 4, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 2, count: 9, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 2, count: 2, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 2, count: 1, ..Default::default() },
        ],
        ..Default::default()
    };
    let bclusters = analysis::find_clusters(&blocks_scan, 1.0);
    assert_eq!(bclusters.len(), 1);
    assert_eq!(bclusters[0].chunk_count, 5);
    assert!((bclusters[0].total_value - 19.0).abs() < 1e-9);
    assert_eq!((bclusters[0].peak_x, bclusters[0].peak_z), (0, 2));
    let out = analysis::format_clusters_output(&blocks_scan, &bclusters, 10);
    assert!(out.contains("19 bloques"));

    let diag_scan = ScanRecord {
        scan_id: "diag4".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 10, z: 10, score: 15.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 11, z: 11, score: 6.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 11, z: 9, score: 5.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 9, z: 11, score: 4.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 9, z: 9, score: 3.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let dclusters = analysis::find_clusters(&diag_scan, 0.0001);
    assert_eq!(dclusters.len(), 5, "las 4 diagonales deben ser clusters separados");
    assert!(dclusters.iter().all(|c| c.chunk_count == 1));
}

#[test]
fn analysis_heatmap_crop_edges_all_zero_missing_world_and_auto_select() {
    let mut chunks = Vec::new();
    for x in 0..=20 {
        for z in 0..=20 {
            chunks.push(ChunkRecord {
                world: "world".into(),
                x,
                z,
                score: if x == 10 && z == 10 { 50.0 } else { 1.0 },
                ..Default::default()
            });
        }
    }
    let rec_center = ScanRecord {
        scan_id: "hm001".into(),
        scan_type: "lag".into(),
        chunks: chunks.clone(),
        ..Default::default()
    };
    let hm_center = analysis::render_heatmap(&rec_center, Some("world"), 5).unwrap();
    assert!(hm_center.contains("HEADER\tworld\t8\t12\t8\t12\t50.00\t10\t10\thm001\tlag"));
    assert!(hm_center.contains("ROW\t8\t░░░░░\t1,1,1,1,1\n"), "{hm_center}");
    assert!(hm_center.contains("ROW\t10\t░░█░░\t1,1,4,1,1\n"), "{hm_center}");
    assert!(hm_center.contains("CELL\t10\t10\t4\t50.00\t0\t0\n"), "{hm_center}");

    let levels_scan = ScanRecord {
        scan_id: "hmlvl".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 0.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, score: 30.0, entities: 20, tiles: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 3, z: 0, score: 60.0, entities: 40, tiles: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 4, z: 0, score: 100.0, entities: 50, tiles: 25, ..Default::default() },
        ],
        ..Default::default()
    };
    let hm_lvls = analysis::render_heatmap(&levels_scan, Some("world"), 15).unwrap();
    assert!(hm_lvls.contains("ROW\t0\t.░▒▓█\t0,1,2,3,4\n"), "{hm_lvls}");
    assert!(hm_lvls.contains("CELL\t1\t0\t1\t10.00\t10\t0\n"), "{hm_lvls}");
    assert!(hm_lvls.contains("CELL\t2\t0\t2\t30.00\t20\t5\n"), "{hm_lvls}");
    assert!(hm_lvls.contains("CELL\t3\t0\t3\t60.00\t40\t10\n"), "{hm_lvls}");
    assert!(hm_lvls.contains("CELL\t4\t0\t4\t100.00\t50\t25\n"), "{hm_lvls}");
    assert!(!hm_lvls.contains("CELL\t0\t0\t"));

    let mut edge_chunks = chunks;
    for c in &mut edge_chunks {
        c.score = if c.x == 20 && c.z == 20 { 80.0 } else { 1.0 };
    }
    let rec_edge = ScanRecord {
        scan_id: "hm002".into(),
        scan_type: "lag".into(),
        chunks: edge_chunks,
        ..Default::default()
    };
    let hm_edge = analysis::render_heatmap(&rec_edge, Some("world"), 5).unwrap();
    assert!(
        hm_edge.contains("HEADER\tworld\t16\t20\t16\t20\t80.00\t20\t20\thm002\tlag"),
        "ventana en borde máximo incorrecta:\n{hm_edge}"
    );

    let zero_scan = ScanRecord {
        scan_id: "hm003".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: -2, z: -2, score: 0.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 2, score: 0.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let hm_zero = analysis::render_heatmap(&zero_scan, None, 15).unwrap();
    assert!(hm_zero.contains("HEADER\tworld\t-2\t2\t-2\t2\t0.00\t0\t0\thm003\tlag"));
    assert!(!hm_zero.contains("\nCELL\t"));

    assert!(analysis::render_heatmap(&zero_scan, Some("no_existe"), 15).is_err());

    let empty_scan = ScanRecord::default();
    assert!(analysis::render_heatmap(&empty_scan, None, 15).is_err());

    let multi_world = ScanRecord {
        scan_id: "hm004".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 5.0, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 1, z: 1, score: 40.0, ..Default::default() },
            ChunkRecord { world: "world_the_end".into(), x: 2, z: 2, score: 10.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let hm_auto = analysis::render_heatmap(&multi_world, None, 15).unwrap();
    assert!(hm_auto.contains("HEADER\tworld_nether\t1\t1\t1\t1\t40.00\t1\t1\thm004\tlag"));
}

#[test]
fn analysis_heatmap_blocks_entities_and_min_edge_crop() {
    let mut chunks = Vec::new();
    for x in -7..=7 {
        for z in -7..=7 {
            chunks.push(ChunkRecord {
                world: "world".into(),
                x,
                z,
                count: if x == -7 && z == -7 { 12 } else { 1 },
                entities: if x == -7 && z == -7 { 20 } else { 0 },
                ..Default::default()
            });
        }
    }
    let blocks_rec = ScanRecord {
        scan_id: "hmb1".into(),
        scan_type: "blocks".into(),
        chunks: chunks.clone(),
        ..Default::default()
    };
    let hm_blocks = analysis::render_heatmap(&blocks_rec, Some("world"), 5).unwrap();
    assert!(hm_blocks.contains("HEADER\tworld\t-7\t-3\t-7\t-3\t12.00\t-7\t-7\thmb1\tblocks"));
    assert!(hm_blocks.contains("ROW\t-7\t█░░░░\t4,1,1,1,1\n"), "{hm_blocks}");
    assert!(hm_blocks.contains("CELL\t-7\t-7\t4\t12.00\t20\t0\n"), "{hm_blocks}");

    let entities_rec = ScanRecord {
        scan_id: "hme1".into(),
        scan_type: "entities".into(),
        chunks,
        ..Default::default()
    };
    let hm_entities = analysis::render_heatmap(&entities_rec, Some("world"), 5).unwrap();
    assert!(hm_entities.contains("HEADER\tworld\t-7\t-3\t-7\t-3\t20.00\t-7\t-7\thme1\tentities"));
    assert!(hm_entities.contains("ROW\t-7\t█....\t4,0,0,0,0\n"), "{hm_entities}");
    assert!(hm_entities.contains("CELL\t-7\t-7\t4\t20.00\t20\t0\n"), "{hm_entities}");
}

#[test]
fn analysis_diff_blocks_negative_deltas_zero_to_positive_and_disappeared_chunk() {
    let a = ScanRecord {
        scan_id: "bm01".into(),
        scan_type: "blocks".into(),
        target_label: "minecraft:diamond_ore".into(),
        total: 14,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, count: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, count: 0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, count: 4, ..Default::default() },
        ],
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "bm02".into(),
        scan_type: "blocks".into(),
        target_label: "minecraft:diamond_ore".into(),
        total: 8,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, count: 3, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, count: 5, ..Default::default() },
            // (2, 0) desaparece por completo
        ],
        ..Default::default()
    };

    let diff = analysis::diff_records(&a, &b).unwrap();
    assert_eq!(diff.delta_total, -6);
    assert_eq!(diff.chunk_deltas.len(), 3);
    // Ordenado por |delta|: (0,0) -7, (1,0) +5, (2,0) -4
    assert_eq!((diff.chunk_deltas[0].x, diff.chunk_deltas[0].delta), (0, -7.0));
    assert_eq!((diff.chunk_deltas[1].x, diff.chunk_deltas[1].delta), (1, 5.0));
    assert_eq!((diff.chunk_deltas[2].x, diff.chunk_deltas[2].delta), (2, -4.0));
}

#[test]
fn analysis_diff_entities_new_and_removed_types() {
    let a = ScanRecord {
        scan_id: "ed01".into(),
        scan_type: "entities".into(),
        total: 12,
        entity_totals: BTreeMap::from([("SKELETON".into(), 9), ("COW".into(), 3)]),
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "ed02".into(),
        scan_type: "entities".into(),
        total: 10,
        entity_totals: BTreeMap::from([("COW".into(), 3), ("CREEPER".into(), 7)]),
        ..Default::default()
    };

    let diff = analysis::diff_records(&a, &b).unwrap();
    assert_eq!(diff.ent_delta, -2);
    // COW sin cambio no debe aparecer; SKELETON (-9) primero por |delta|, CREEPER (+7) segundo
    assert_eq!(
        diff.entity_deltas,
        vec![
            ("SKELETON".to_string(), 9, 0, -9),
            ("CREEPER".to_string(), 0, 7, 7),
        ]
    );
}

#[test]
fn analysis_diff_multi_world_same_coords_isolated() {
    let a = ScanRecord {
        scan_id: "mw01".into(),
        scan_type: "lag".into(),
        total: 20,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
        ],
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "mw02".into(),
        scan_type: "lag".into(),
        total: 26,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 16.0, entities: 16, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
        ],
        ..Default::default()
    };

    let diff = analysis::diff_records(&a, &b).unwrap();
    assert_eq!(diff.chunk_deltas.len(), 1);
    assert_eq!(diff.chunk_deltas[0].world, "world");
    assert_eq!((diff.chunk_deltas[0].x, diff.chunk_deltas[0].z), (0, 0));
    assert!((diff.chunk_deltas[0].delta - 6.0).abs() < 1e-9);
}

#[test]
fn analysis_format_diff_truncates_top_chunks_and_caps_entity_tile_summary_at_6() {
    let mut ent_b = BTreeMap::new();
    for i in 1..=10 {
        ent_b.insert(format!("ENT_{i:02}"), i * 10);
    }
    let mut tile_b = BTreeMap::new();
    for i in 1..=8 {
        tile_b.insert(format!("TILE_{i:02}"), i * 5);
    }
    let mut chunks_b = Vec::new();
    for i in 1..=12 {
        chunks_b.push(ChunkRecord {
            world: "world".into(),
            x: i,
            z: 0,
            score: i as f64 * 2.0,
            entities: i as i64,
            ..Default::default()
        });
    }

    let a = ScanRecord {
        scan_id: "tr01".into(),
        scan_type: "lag".into(),
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "tr02".into(),
        scan_type: "lag".into(),
        total: 550,
        entity_totals: ent_b,
        tile_totals: tile_b,
        chunks: chunks_b,
        ..Default::default()
    };

    let diff = analysis::diff_records(&a, &b).unwrap();
    let out = analysis::format_diff_output(&a, &b, &diff, 3);

    let click_count = out.lines().filter(|l| l.starts_with("CLICK_CHUNK\t")).count();
    assert_eq!(click_count, 3, "debe truncar a top_chunks=3:\n{out}");
    // Top 6 entidades: ENT_10..ENT_05 presentes, ENT_04..ENT_01 ausentes
    assert!(out.contains("ENT_10 +100"));
    assert!(out.contains("ENT_05 +50"));
    assert!(!out.contains("ENT_04"));
    // Top 6 tiles: TILE_08..TILE_03 presentes, TILE_02..TILE_01 ausentes
    assert!(out.contains("TILE_08 +40"));
    assert!(out.contains("TILE_03 +15"));
    assert!(!out.contains("TILE_02"));
}

#[test]
fn analysis_clusters_entities_zero_score_fallback_and_empty_format() {
    let scan = ScanRecord {
        scan_id: "ce01".into(),
        scan_type: "entities".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 0.0, entities: 6, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 0.0, entities: 4, ..Default::default() },
        ],
        ..Default::default()
    };

    let clusters = analysis::find_clusters(&scan, 1.0);
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].chunk_count, 2);
    assert!((clusters[0].total_value - 10.0).abs() < 1e-9);
    assert_eq!((clusters[0].peak_x, clusters[0].peak_z), (0, 0));

    let empty = analysis::find_clusters(&scan, 50.0);
    assert!(empty.is_empty());
    let formatted = analysis::format_clusters_output(&scan, &empty, 10);
    assert!(formatted.contains("No se detectaron clusters activos."));
}

#[test]
fn analysis_clusters_negative_coords_and_peak_tiebreak() {
    // Cluster en coordenadas negativas (-10..-8, -5..-3) con empate de pico 10.0 en (-8,-3) y (-10,-5)
    let scan = ScanRecord {
        scan_id: "cneg".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: -8, z: -3, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: -9, z: -3, score: 4.0, entities: 4, ..Default::default() },
            ChunkRecord { world: "world".into(), x: -9, z: -4, score: 4.0, entities: 4, ..Default::default() },
            ChunkRecord { world: "world".into(), x: -9, z: -5, score: 4.0, entities: 4, ..Default::default() },
            ChunkRecord { world: "world".into(), x: -10, z: -5, score: 10.0, entities: 10, ..Default::default() },
        ],
        ..Default::default()
    };

    let clusters = analysis::find_clusters(&scan, 0.1);
    assert_eq!(clusters.len(), 1);
    let c = &clusters[0];
    assert_eq!(c.chunk_count, 5);
    assert!((c.total_value - 32.0).abs() < 1e-9);
    assert_eq!((c.min_x, c.max_x, c.min_z, c.max_z), (-10, -8, -5, -3));
    // Desempate determinista por (x, z) menor: (-10, -5) < (-8, -3)
    assert_eq!((c.peak_x, c.peak_z), (-10, -5));
}

#[test]
fn analysis_heatmap_max_size_clamps_low_and_high() {
    let chunks: Vec<ChunkRecord> = (0..40)
        .map(|x| ChunkRecord {
            world: "world".into(),
            x,
            z: 0,
            score: if x == 20 { 50.0 } else { 5.0 },
            ..Default::default()
        })
        .collect();
    let rec = ScanRecord {
        scan_id: "hmclamp".into(),
        scan_type: "lag".into(),
        chunks,
        ..Default::default()
    };

    // max_size = 1 -> clamp a 3 -> ventana 19..=21 (ancho 3)
    let hm_low = analysis::render_heatmap(&rec, Some("world"), 1).unwrap();
    assert!(
        hm_low.contains("HEADER\tworld\t19\t21\t0\t0\t50.00\t20\t0\thmclamp\tlag"),
        "{hm_low}"
    );
    let row_low = hm_low.lines().find(|l| l.starts_with("ROW\t0\t")).unwrap();
    assert_eq!(row_low.split('\t').nth(3).unwrap().split(',').count(), 3);

    // max_size = 99 -> clamp a 31 -> ventana 5..=35 (ancho 31)
    let hm_high = analysis::render_heatmap(&rec, Some("world"), 99).unwrap();
    assert!(
        hm_high.contains("HEADER\tworld\t5\t35\t0\t0\t50.00\t20\t0\thmclamp\tlag"),
        "{hm_high}"
    );
    let row_high = hm_high.lines().find(|l| l.starts_with("ROW\t0\t")).unwrap();
    assert_eq!(row_high.split('\t').nth(3).unwrap().split(',').count(), 31);
}

#[test]
fn analysis_heatmap_missing_cells_render_space_and_minus_one() {
    // 3x3 con agujero no escaneado en el centro (1, 1)
    let rec = ScanRecord {
        scan_id: "hmhole".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 10.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, score: 10.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 1, score: 10.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 1, score: 10.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 2, score: 0.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 2, score: 10.0, ..Default::default() },
        ],
        ..Default::default()
    };

    let hm = analysis::render_heatmap(&rec, Some("world"), 15).unwrap();
    assert!(hm.contains("ROW\t1\t█ █\t4,-1,4\n"), "{hm}");
    assert!(hm.contains("ROW\t2\t. █\t0,-1,4\n"), "{hm}");
    assert!(!hm.contains("CELL\t1\t1\t"));
}

#[test]
fn analysis_heatmap_auto_world_selection_deterministic_tiebreak() {
    let rec = ScanRecord {
        scan_id: "hmtie".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world_the_end".into(), x: 0, z: 0, score: 25.0, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 25.0, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 25.0, ..Default::default() },
        ],
        ..Default::default()
    };

    let hm = analysis::render_heatmap(&rec, None, 15).unwrap();
    // Empate en suma 25.0 -> desempate determinista elige lexicográficamente menor ("world")
    assert!(
        hm.contains("HEADER\tworld\t0\t0\t0\t0\t25.00\t0\t0\thmtie\tlag"),
        "{hm}"
    );
}

#[test]
fn analysis_diff_multi_world_20_chunks_abs_delta_ordering_and_truncation() {
    let mut chunks_a = Vec::new();
    let mut chunks_b = Vec::new();
    let worlds = ["world", "world_nether", "world_the_end"];
    for (wi, &w) in worlds.iter().enumerate() {
        for i in 0..7 {
            let base = 10.0;
            // Deltas alternos positivos y negativos de distinta magnitud
            let delta = if (wi + i) % 2 == 0 {
                (wi as f64 + 1.0) * 5.0 + i as f64
            } else {
                -((wi as f64 + 1.0) * 4.0 + i as f64)
            };
            chunks_a.push(ChunkRecord {
                world: w.into(),
                x: i as i32,
                z: -(wi as i32),
                score: base,
                ..Default::default()
            });
            chunks_b.push(ChunkRecord {
                world: w.into(),
                x: i as i32,
                z: -(wi as i32),
                score: (base + delta).max(0.0),
                ..Default::default()
            });
        }
    }
    let a = ScanRecord {
        scan_id: "mw1".into(),
        scan_type: "lag".into(),
        chunks: chunks_a,
        ..Default::default()
    };
    let b = ScanRecord {
        scan_id: "mw2".into(),
        scan_type: "lag".into(),
        chunks: chunks_b,
        ..Default::default()
    };

    let report = analysis::diff_records(&a, &b).unwrap();
    assert_eq!(report.chunk_deltas.len(), 21);
    for pair in report.chunk_deltas.windows(2) {
        assert!(
            pair[0].delta.abs() >= pair[1].delta.abs() - 1e-9,
            "orden por |delta| violado: {:?} antes de {:?}",
            pair[0],
            pair[1]
        );
    }

    let formatted = analysis::format_diff_output(&a, &b, &report, 5);
    let click_lines: Vec<&str> = formatted
        .lines()
        .filter(|l| l.starts_with("CLICK_CHUNK\t"))
        .collect();
    assert_eq!(click_lines.len(), 5, "debe truncar a top_chunks=5");
    assert!(click_lines[0].contains("world_the_end\t6\t-2"), "{formatted}");
}
