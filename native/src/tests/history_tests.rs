use super::TempDir;
use crate::history::HistoryStore;
use crate::model::{ChunkRecord, NearestBlock, ScanRecord};
use std::collections::BTreeMap;
use std::fs;

#[test]
fn history_full_roundtrip_all_fields() {
    let tmp = TempDir::new("hist-roundtrip");
    let mut store = HistoryStore::default();
    let rec = ScanRecord {
        scan_id: "a1b2c3d4".into(),
        scan_type: "blocks".into(),
        target_label: "minecraft:diamond_block,minecraft:spawner".into(),
        timestamp_ms: 1_700_000_123_456,
        worlds: vec!["world".into(), "world_nether".into()],
        radius: 6,
        chunks_scanned: 49,
        chunks_skipped: 3,
        palette_skipped: 12,
        empty_sections_skipped: 80,
        duration_ms: 142,
        total: 15,
        nearest: Some(NearestBlock {
            world: "world_nether".into(),
            x: -12,
            y: 72,
            z: 34,
            distance: 19.25,
        }),
        entity_totals: BTreeMap::from([("ZOMBIE".into(), 11), ("COW".into(), 4)]),
        tile_totals: BTreeMap::from([("HOPPER".into(), 3), ("SPAWNER".into(), 2)]),
        chunks: vec![
            ChunkRecord {
                world: "world".into(),
                x: -1,
                z: 2,
                count: 10,
                score: 37.50,
                entities: 11,
                tiles: 5,
                hoppers: 3,
                spawners: 2,
            },
            ChunkRecord {
                world: "world_nether".into(),
                x: -1,
                z: 2,
                count: 5,
                score: 0.0,
                ..Default::default()
            },
        ],
    };

    store.record(rec.clone(), tmp.path(), 10);

    let mut reloaded = HistoryStore::default();
    reloaded.load(tmp.path(), 10);
    let got = reloaded.find("a1b2c3d4").expect("debe recargar el registro");

    assert_eq!(got.scan_id, rec.scan_id);
    assert_eq!(got.scan_type, rec.scan_type);
    assert_eq!(got.target_label, rec.target_label);
    assert_eq!(got.timestamp_ms, rec.timestamp_ms);
    assert_eq!(got.worlds, rec.worlds);
    assert_eq!(got.radius, rec.radius);
    assert_eq!(got.chunks_scanned, rec.chunks_scanned);
    assert_eq!(got.chunks_skipped, rec.chunks_skipped);
    assert_eq!(got.duration_ms, rec.duration_ms);
    assert_eq!(got.total, rec.total);

    let n = got.nearest.as_ref().expect("nearest debe persistir");
    assert_eq!(n.world, "world_nether");
    assert_eq!((n.x, n.y, n.z), (-12, 72, 34));
    assert!((n.distance - 19.25).abs() < 1e-2);

    assert_eq!(got.entity_totals, rec.entity_totals);
    assert_eq!(got.tile_totals, rec.tile_totals);
    assert_eq!(got.chunks.len(), 2);
    assert_eq!(got.chunks[0].hoppers, 3);
    assert_eq!(got.chunks[0].spawners, 2);
    assert!((got.chunks[0].score - 37.50).abs() < 1e-2);
    assert_eq!(got.chunks[1].world, "world_nether");
    assert_eq!(got.chunks[1].count, 5);
}

#[test]
fn history_lookup_exact_unique_ambiguous_missing_and_latest_pair_skipping() {
    let tmp = TempDir::new("hist-lookup");
    let mut store = HistoryStore::default();

    let entries = [
        ("aa110001", "lag"),
        ("aa110002", "blocks"),
        ("bb220003", "lag"),
        ("aa11", "entities"),
    ];
    for (id, ty) in entries {
        store.record(
            ScanRecord {
                scan_id: id.into(),
                scan_type: ty.into(),
                worlds: vec!["world".into()],
                ..Default::default()
            },
            tmp.path(),
            10,
        );
    }

    assert_eq!(store.find("BB220003").unwrap().scan_id, "bb220003");
    assert_eq!(store.find("aa11").unwrap().scan_id, "aa11");
    assert_eq!(store.find("bb22").unwrap().scan_id, "bb220003");
    assert!(store.find("aa").is_none());
    assert!(store.find("aa1100").is_none());
    assert!(store.find("zzzz").is_none());
    assert!(store.find("   ").is_none());

    assert!(store.find_latest_pair().is_none());

    store.record(
        ScanRecord {
            scan_id: "cc330004".into(),
            scan_type: "lag".into(),
            worlds: vec!["world".into()],
            ..Default::default()
        },
        tmp.path(),
        10,
    );
    let (base, curr) = store.find_latest_pair().expect("debe encontrar par lag");
    assert_eq!(base.scan_id, "bb220003");
    assert_eq!(curr.scan_id, "cc330004");
}

#[test]
fn history_trim_physically_deletes_old_tsv_files() {
    let tmp = TempDir::new("hist-trim");
    let mut store = HistoryStore::default();
    for i in 0..5 {
        store.record(
            ScanRecord {
                scan_id: format!("id00000{i}"),
                scan_type: "lag".into(),
                total: i,
                ..Default::default()
            },
            tmp.path(),
            2,
        );
    }

    for i in 0..3 {
        let evicted = tmp.path().join(format!("id00000{i}.tsv"));
        assert!(
            !evicted.exists(),
            "el archivo viejo {:?} debería haberse eliminado",
            evicted
        );
    }
    for i in 3..5 {
        let kept = tmp.path().join(format!("id00000{i}.tsv"));
        assert!(kept.exists(), "el archivo retenido {:?} debería existir", kept);
    }

    let index_text = fs::read_to_string(tmp.path().join("index.tsv")).unwrap();
    let lines: Vec<&str> = index_text.lines().collect();
    assert_eq!(lines, vec!["id000003", "id000004"]);

    let mut smaller = HistoryStore::default();
    smaller.load(tmp.path(), 1);
    assert_eq!(smaller.ids(), vec!["id000004"]);
    assert!(!tmp.path().join("id000003.tsv").exists());
    assert_eq!(
        fs::read_to_string(tmp.path().join("index.tsv"))
            .unwrap()
            .trim(),
        "id000004"
    );
}

#[test]
fn history_skips_corrupt_tsv_files_gracefully() {
    let tmp = TempDir::new("hist-corrupt");
    fs::write(
        tmp.path().join("index.tsv"),
        "bad001\ngood001\nmissing001\n",
    )
    .unwrap();
    fs::write(tmp.path().join("bad001.tsv"), "META\tbad001\tlag\tCORRUPTO\n").unwrap();
    fs::write(
        tmp.path().join("good001.tsv"),
        "META\tgood001\tlag\tlag\t1000\tworld\t2\t5\t0\t12\t9\n",
    )
    .unwrap();

    let mut store = HistoryStore::default();
    store.load(tmp.path(), 10);
    assert_eq!(store.ids(), vec!["good001"]);
    assert_eq!(store.latest().unwrap().total, 9);
}

#[test]
fn history_load_nonexistent_directory_stays_empty() {
    let tmp = TempDir::new("hist-missing");
    let missing = tmp.path().join("no_existe_aun");
    let mut store = HistoryStore::default();
    store.load(&missing, 10);
    assert!(store.ids().is_empty());
    assert!(store.latest().is_none());
    assert!(store.recent(5).is_empty());
}

#[test]
fn history_recent_limit_zero_overflow_and_newest_first_order() {
    let tmp = TempDir::new("hist-recent");
    let mut store = HistoryStore::default();
    for id in ["first001", "second02", "third003"] {
        store.record(
            ScanRecord {
                scan_id: id.into(),
                scan_type: "lag".into(),
                ..Default::default()
            },
            tmp.path(),
            10,
        );
    }

    let zero_clamped: Vec<&str> = store.recent(0).iter().map(|r| r.scan_id.as_str()).collect();
    assert_eq!(zero_clamped, vec!["third003"]);

    let overflow: Vec<&str> = store
        .recent(999)
        .iter()
        .map(|r| r.scan_id.as_str())
        .collect();
    assert_eq!(overflow, vec!["third003", "second02", "first001"]);
}

#[test]
fn history_find_case_insensitive_and_blank_queries() {
    let tmp = TempDir::new("hist-case");
    let mut store = HistoryStore::default();
    store.record(
        ScanRecord {
            scan_id: "aa11bb22".into(),
            scan_type: "blocks".into(),
            ..Default::default()
        },
        tmp.path(),
        10,
    );

    assert_eq!(store.find("AA11BB22").unwrap().scan_id, "aa11bb22");
    assert_eq!(store.find("  Aa11  ").unwrap().scan_id, "aa11bb22");
    assert!(store.find("").is_none());
    assert!(store.find("   \t\n ").is_none());
}

#[test]
fn history_find_latest_pair_empty_single_and_all_distinct_types() {
    let tmp = TempDir::new("hist-pair-none");
    let mut store = HistoryStore::default();
    assert!(store.find_latest_pair().is_none());

    store.record(
        ScanRecord {
            scan_id: "only0001".into(),
            scan_type: "blocks".into(),
            ..Default::default()
        },
        tmp.path(),
        10,
    );
    assert!(store.find_latest_pair().is_none());

    store.record(
        ScanRecord {
            scan_id: "only0002".into(),
            scan_type: "entities".into(),
            ..Default::default()
        },
        tmp.path(),
        10,
    );
    store.record(
        ScanRecord {
            scan_id: "only0003".into(),
            scan_type: "lag".into(),
            ..Default::default()
        },
        tmp.path(),
        10,
    );
    assert!(store.find_latest_pair().is_none());
}

#[test]
fn history_format_lines_empty_and_multiple_entries() {
    let tmp = TempDir::new("hist-fmt");
    let mut store = HistoryStore::default();
    assert_eq!(
        store.format_history_lines(5),
        "OK\nLINE\t§7[RustScan] El historial está vacío.\n"
    );

    store.record(
        ScanRecord {
            scan_id: "h0000001".into(),
            scan_type: "blocks".into(),
            target_label: "minecraft:diamond_block".into(),
            worlds: vec!["world".into()],
            total: 7,
            chunks_scanned: 25,
            duration_ms: 41,
            ..Default::default()
        },
        tmp.path(),
        10,
    );
    store.record(
        ScanRecord {
            scan_id: "h0000002".into(),
            scan_type: "lag".into(),
            target_label: "lag".into(),
            worlds: vec!["world".into(), "world_nether".into()],
            total: 30,
            chunks_scanned: 50,
            duration_ms: 19,
            ..Default::default()
        },
        tmp.path(),
        10,
    );

    let out = store.format_history_lines(10);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "OK");
    assert_eq!(lines[1], "LINE\t§b[RustScan] §fHistorial reciente §7(2):");
    assert_eq!(
        lines[2],
        "LINE\t§eh0000002 §7[lag] §flag §7· world, world_nether · total §f30 §7(50 chunks, 19 ms)"
    );
    assert_eq!(
        lines[3],
        "LINE\t§eh0000001 §7[blocks] §fminecraft:diamond_block §7· world · total §f7 §7(25 chunks, 41 ms)"
    );
}
