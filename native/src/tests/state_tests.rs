use super::{pick_free_port, send_raw_http, TempDir};
use crate::state::EngineState;
use std::collections::BTreeSet;
use std::fs;
use std::net::TcpListener;

#[test]
fn state_end_to_end_lifecycle_and_cancelled_scan_isolation() {
    let tmp = TempDir::new("engine-e2e");
    let port = pick_free_port();
    let init_cfg = format!(
        "history_max_entries\t10\nmetrics_enabled\tfalse\nmetrics_port\t{port}\n"
    );

    let mut eng = EngineState::default();
    let init_out = eng.init(tmp.path().to_str().unwrap(), &init_cfg);
    assert!(init_out.starts_with("OK\n"));

    let id_blocks = eng.begin_scan(
        "blocks".into(),
        "minecraft:diamond_block".into(),
        "world,world_nether",
        2,
        4,
    );
    let added_empty = eng
        .record_empty_chunks(&id_blocks, "world\t-1\t0\nworld\t1\t0\n")
        .unwrap();
    assert_eq!(added_empty, 2);

    let mut sec = vec![0i32; 4096];
    sec[0] = 42;
    sec[16 + 1] = 42;
    eng.feed_block_section(
        &id_blocks,
        "world",
        0,
        0,
        &sec,
        &[42],
        -64,
        16,
        0.0,
        -64.0,
        0.0,
        false,
        0,
    )
    .unwrap();
    eng.feed_block_section(
        &id_blocks,
        "world",
        0,
        0,
        &[],
        &[42],
        0,
        0,
        0.0,
        -64.0,
        0.0,
        true,
        5,
    )
    .unwrap();

    let mut nether_sec = vec![0i32; 256];
    nether_sec[0] = 42;
    eng.feed_block_section(
        &id_blocks,
        "world_nether",
        0,
        0,
        &nether_sec,
        &[42],
        80,
        1,
        10.0,
        80.0,
        10.0,
        true,
        3,
    )
    .unwrap();

    let finish_blocks = eng
        .finish_scan(&id_blocks, 35, 1, 2, false, true, false, false)
        .unwrap();
    assert!(finish_blocks.contains("3 × §eminecraft:diamond_block"));
    assert!(finish_blocks.contains("Optimización: palette omitió 2 chunks · secciones vacías omitidas: 8"));
    assert!(finish_blocks.contains("Omitidos 1 chunks no cargados."));
    assert!(finish_blocks.contains("Exportado:"));

    let exp_json = eng.export_scan(&id_blocks, "json").unwrap();
    let exp_csv = eng.export_scan(&id_blocks, "csv").unwrap();
    assert!(exp_json.contains(".json"));
    assert!(exp_csv.contains(".csv"));
    assert!(tmp
        .path()
        .join("exports")
        .join(format!("{id_blocks}-blocks.json"))
        .exists());
    assert!(tmp
        .path()
        .join("exports")
        .join(format!("{id_blocks}-blocks.csv"))
        .exists());

    let id_lag1 = eng.begin_scan("lag".into(), "lag".into(), "world", 2, 2);
    eng.feed_stats(
        &id_lag1,
        "CHUNK\tworld\t0\t0\t10\t1\nENTITY\tworld\t0\t0\tZOMBIE\t10\nTILE\tworld\t0\t0\tHOPPER\t1\n\
         CHUNK\tworld\t1\t0\t4\t0\nENTITY\tworld\t1\t0\tCOW\t4\n",
    )
    .unwrap();
    let lag1_out = eng
        .finish_scan(&id_lag1, 15, 0, 0, false, false, false, false)
        .unwrap();
    assert!(lag1_out.contains("Top chunks por lag"), "{lag1_out}");
    assert!(lag1_out.contains("CLICK_CHUNK\tworld\t0\t0\t"), "{lag1_out}");
    assert!(lag1_out.contains("17.0"), "{lag1_out}");

    let id_lag2 = eng.begin_scan("lag".into(), "lag".into(), "world", 2, 2);
    eng.feed_stats(
        &id_lag2,
        "CHUNK\tworld\t0\t0\t18\t2\nENTITY\tworld\t0\t0\tZOMBIE\t18\nTILE\tworld\t0\t0\tHOPPER\t2\n\
         CHUNK\tworld\t1\t0\t4\t0\nENTITY\tworld\t1\t0\tCOW\t4\n",
    )
    .unwrap();
    let lag2_out = eng
        .finish_scan(&id_lag2, 18, 0, 0, false, false, false, false)
        .unwrap();
    assert!(lag2_out.contains("Top chunks por lag"), "{lag2_out}");
    assert!(lag2_out.contains("32.0"), "{lag2_out}");

    let explicit_diff = eng.diff_scans(&id_lag1, &id_lag2).unwrap();
    assert!(explicit_diff.contains("ZOMBIE +8"), "{explicit_diff}");
    assert!(explicit_diff.contains("+15.0"), "{explicit_diff}");

    let clusters_out = eng.get_clusters("").unwrap();
    assert!(clusters_out.contains("Clusters detectados"));
    assert!(clusters_out.contains("2 chunks"));

    let heatmap_out = eng.get_heatmap("", "world").unwrap();
    assert!(heatmap_out.contains("HEADER\tworld\t0\t1\t0\t0"));

    let diff_out = eng.diff_scans("", "").unwrap();
    assert!(diff_out.contains(&id_lag1));
    assert!(diff_out.contains(&id_lag2));
    assert!(diff_out.contains("ZOMBIE +8"));
    assert!(diff_out.contains("HOPPER +1"));

    let history_before = eng.history.ids();
    let last_before = eng.last_scan.as_ref().unwrap().scan_id.clone();

    let id_cancelled = eng.begin_scan("blocks".into(), "minecraft:dirt".into(), "world", 8, 289);
    eng.record_empty_chunks(&id_cancelled, "world\t0\t0\n")
        .unwrap();
    let cancel_out = eng
        .finish_scan(&id_cancelled, 12, 0, 0, true, true, false, false)
        .unwrap();
    assert!(cancel_out.contains("Escaneo cancelado"));
    assert!(!cancel_out.contains("Exportado:"));
    assert!(!tmp
        .path()
        .join("exports")
        .join(format!("{id_cancelled}-blocks.json"))
        .exists());
    assert_eq!(eng.history.ids(), history_before);
    assert_eq!(eng.last_scan.as_ref().unwrap().scan_id, last_before);
    let pair = eng.history.find_latest_pair().unwrap();
    assert_eq!(
        (pair.0.scan_id.as_str(), pair.1.scan_id.as_str()),
        (id_lag1.as_str(), id_lag2.as_str())
    );
    let diff_after_cancel = eng.diff_scans(&id_lag1, "").unwrap();
    assert!(diff_after_cancel.contains(&id_lag2));

    let reconf_out = eng.reconfigure(&format!(
        "metrics_enabled\ttrue\nmetrics_bind\t127.0.0.1\nmetrics_port\t{port}\nmetrics_path\t/metrics\n"
    ));
    assert!(reconf_out.contains("Métricas Prometheus activas"));
    assert!(reconf_out.contains("Configuración recargada"));
    let health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(health.starts_with("HTTP/1.1 200 OK\r\n"));

    eng.shutdown();
    assert!(eng.active_scans.is_empty());
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[test]
fn stress_scan_100_sections_409600_blocks_exact_count_and_nearest() {
    let tmp = TempDir::new("stress-409k");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    let scan_id = eng.begin_scan(
        "blocks".into(),
        "minecraft:ancient_debris".into(),
        "world_nether",
        4,
        100,
    );

    const TARGET_ID: i32 = 9001;
    let mut expected_total: i64 = 0;

    for idx in 0..100i32 {
        let cx = (idx % 10) - 5;
        let cz = (idx / 10) - 5;
        let mut buf = vec![1i32; 4096];

        buf[0] = TARGET_ID;
        buf[5 * 256 + 7 * 16 + 9] = TARGET_ID;
        buf[15 * 256 + 15 * 16 + 15] = TARGET_ID;
        expected_total += 3;

        if cx == 0 && cz == 0 {
            buf[2 * 256 + 3 * 16 + 2] = TARGET_ID;
            expected_total += 1;
        }

        eng.feed_block_section(
            &scan_id,
            "world_nether",
            cx,
            cz,
            &buf,
            &[TARGET_ID],
            -64,
            16,
            0.0,
            -62.0,
            0.0,
            true,
            0,
        )
        .unwrap();
    }

    assert_eq!(expected_total, 301);
    let out = eng
        .finish_scan(&scan_id, 50, 0, 0, false, false, false, false)
        .unwrap();
    assert!(out.contains("301 × §eminecraft:ancient_debris §fen 100 chunks"));

    let last = eng.last_scan.as_ref().unwrap();
    assert_eq!(last.total, 301);
    assert_eq!(last.chunks_scanned, 100);
    let nearest = last.nearest.as_ref().expect("debe tener nearest");
    assert_eq!(nearest.world, "world_nether");
    assert_eq!((nearest.x, nearest.y, nearest.z), (0, -64, 0));
    assert!((nearest.distance - 2.0).abs() < 1e-9);
}

#[test]
fn state_feed_tiles_and_unknown_session_errors() {
    let tmp = TempDir::new("engine-tiles-err");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    assert!(eng
        .record_empty_chunks("no_existe", "world\t0\t0\n")
        .is_err());
    assert!(eng
        .feed_block_section(
            "no_existe",
            "world",
            0,
            0,
            &[],
            &[1],
            0,
            0,
            0.0,
            0.0,
            0.0,
            true,
            0
        )
        .is_err());
    assert!(eng
        .feed_tiles("no_existe", "CHUNK\tworld\t0\t0\t0\t0\t0\n")
        .is_err());
    assert!(eng
        .feed_stats("no_existe", "CHUNK\tworld\t0\t0\t1\t0\n")
        .is_err());
    assert!(eng
        .finish_scan("no_existe", 1, 0, 0, false, false, false, false)
        .is_err());
    assert!(eng.export_scan("", "json").is_err());
    assert!(eng.diff_scans("", "").is_err());
    assert!(eng.diff_scans("id_inexistente", "").is_err());
    assert!(eng.get_clusters("").is_err());
    assert!(eng.get_clusters("id_inexistente").is_err());
    assert!(eng.get_heatmap("", "").is_err());
    assert!(eng.get_heatmap("id_inexistente", "").is_err());

    let id = eng.begin_scan("blocks".into(), "minecraft:hopper".into(), "world", 1, 2);
    let scanned = eng
        .feed_tiles(
            &id,
            "CHUNK\tworld\t-1\t-1\t0.0\t64.0\t0.0\n\
             TILE\t-2\t64\t-2\n\
             CHUNK\tworld\t0\t0\t0.0\t64.0\t0.0\n\
             TILE\t5\t64\t5\n",
        )
        .unwrap();
    assert_eq!(scanned, 2);
    let out = eng
        .finish_scan(&id, 7, 0, 0, false, false, false, false)
        .unwrap();
    assert!(out.contains("2 × §eminecraft:hopper §fen 2 chunks"));
    let nearest = eng.last_scan.as_ref().unwrap().nearest.as_ref().unwrap();
    assert_eq!((nearest.x, nearest.y, nearest.z), (-2, 64, -2));
}

#[test]
fn state_entities_summary_clusters_and_blocks_diff_format() {
    let tmp = TempDir::new("ent-blk-diff");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    let ent_id = eng.begin_scan("entities".into(), "all".into(), "world", 1, 2);
    eng.feed_stats(
        &ent_id,
        "CHUNK\tworld\t0\t0\t6\t1\nENTITY\tworld\t0\t0\tZOMBIE\t4\nENTITY\tworld\t0\t0\tCOW\t2\n\
         CHUNK\tworld\t1\t0\t3\t0\nENTITY\tworld\t1\t0\tSHEEP\t3\n",
    )
    .unwrap();
    let ent_out = eng
        .finish_scan(&ent_id, 10, 0, 0, false, false, false, false)
        .unwrap();
    assert!(ent_out.contains("9 entidades"), "{ent_out}");
    assert!(ent_out.contains("ZOMBIE 4"), "{ent_out}");
    assert!(ent_out.contains("SHEEP 3"), "{ent_out}");

    let ent_clusters = eng.get_clusters(&ent_id).unwrap();
    assert!(ent_clusters.contains("1 cluster(s)"), "{ent_clusters}");
    assert!(ent_clusters.contains("2 chunks"), "{ent_clusters}");

    let b1 = eng.begin_scan(
        "blocks".into(),
        "minecraft:diamond_block".into(),
        "world",
        1,
        1,
    );
    let mut ids1 = vec![0i32; 256];
    ids1[0] = 7;
    eng.feed_block_section(&b1, "world", 0, 0, &ids1, &[7], 0, 1, 0.0, 0.0, 0.0, true, 0)
        .unwrap();
    let _ = eng
        .finish_scan(&b1, 5, 0, 0, false, false, false, false)
        .unwrap();

    let b2 = eng.begin_scan(
        "blocks".into(),
        "minecraft:diamond_block".into(),
        "world",
        1,
        1,
    );
    let mut ids2 = vec![0i32; 256];
    ids2[0] = 7;
    ids2[1] = 7;
    ids2[2] = 7;
    eng.feed_block_section(&b2, "world", 0, 0, &ids2, &[7], 0, 1, 0.0, 0.0, 0.0, true, 0)
        .unwrap();
    let _ = eng
        .finish_scan(&b2, 5, 0, 0, false, false, false, false)
        .unwrap();

    let bdiff = eng.diff_scans(&b1, &b2).unwrap();
    assert!(bdiff.contains("total: §f1 -> 3 (+2)"), "{bdiff}");
    assert!(bdiff.contains("CLICK_CHUNK\tworld\t0\t0\t"), "{bdiff}");
    assert!(bdiff.contains("(1 -> 3)"), "{bdiff}");
}

#[test]
fn state_begin_scan_generates_unique_8_hex_ids() {
    let mut eng = EngineState::default();
    let mut ids = BTreeSet::new();
    for _ in 0..32 {
        let id = eng.begin_scan("lag".into(), "lag".into(), "world", 2, 25);
        assert_eq!(id.len(), 8, "ID debe medir 8 caracteres: {id}");
        assert!(
            id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
            "ID debe ser hex minúscula: {id}"
        );
        assert!(ids.insert(id), "colisión de ID en llamadas consecutivas");
    }
    assert_eq!(ids.len(), 32);
}

#[test]
fn state_finish_blocks_zero_matches_opt_note_and_skipped_chunks() {
    let tmp = TempDir::new("blocks-zero");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    let id = eng.begin_scan(
        "blocks".into(),
        "minecraft:emerald_block".into(),
        "world",
        2,
        25,
    );
    eng.record_empty_chunks(&id, "world\t0\t0\nworld\t1\t0\n")
        .unwrap();
    eng.feed_block_section(&id, "world", 0, 1, &[], &[99], 0, 0, 0.0, 0.0, 0.0, true, 12)
        .unwrap();

    let out = eng
        .finish_scan(&id, 21, 4, 2, false, false, false, false)
        .unwrap();
    assert!(
        out.contains(&format!(
            "No se encontraron §fminecraft:emerald_block§7 en 3 chunks (21 ms, id {id})."
        )),
        "{out}"
    );
    assert!(
        out.contains("Optimización: palette omitió 2 chunks · secciones vacías omitidas: 12"),
        "{out}"
    );
    assert!(out.contains("Omitidos 4 chunks no cargados."), "{out}");
    assert_eq!(
        eng.export_scan("noexiste", "json").unwrap_err(),
        "Escaneo no encontrado: noexiste"
    );
}

#[test]
fn state_finish_lag_no_activity_summary() {
    let tmp = TempDir::new("lag-zero");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    let id = eng.begin_scan("lag".into(), "lag".into(), "world", 1, 2);
    eng.feed_stats(&id, "CHUNK\tworld\t0\t0\t0\t0\nCHUNK\tworld\t1\t0\t0\t0\n")
        .unwrap();

    let out = eng
        .finish_scan(&id, 9, 0, 0, false, false, false, false)
        .unwrap();
    assert!(out.contains("Top chunks por lag"), "{out}");
    assert!(out.contains("Sin actividad relevante."), "{out}");
    assert!(!out.contains("CLICK_CHUNK\t"));
}

#[test]
fn state_finish_watch_cancelled_returns_ok_without_alert_or_watch_run() {
    let tmp = TempDir::new("watch-cancel");
    let mut eng = EngineState::default();
    eng.init(
        tmp.path().to_str().unwrap(),
        "metrics_enabled\tfalse\nwatch_lag_threshold\t1.0\n",
    );

    let id = eng.begin_scan("lag".into(), "lag".into(), "world", 1, 1);
    eng.feed_stats(
        &id,
        "CHUNK\tworld\t0\t0\t50\t0\nENTITY\tworld\t0\t0\tZOMBIE\t50\n",
    )
    .unwrap();

    let out = eng
        .finish_scan(&id, 5, 0, 0, true, false, true, true)
        .unwrap();
    assert_eq!(out, "OK\n");
    assert_eq!(eng.watch.runs_completed, 0);
    assert_eq!(eng.watch.alerts_fired, 0);
    assert!(eng.history.ids().is_empty());
    assert!(eng.last_scan.is_none());
}

#[test]
fn state_record_empty_chunks_deduplicates_and_rejects_malformed() {
    let tmp = TempDir::new("empty-dedup");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    let id = eng.begin_scan("blocks".into(), "minecraft:stone".into(), "world", 2, 10);
    // Chunks duplicados en la misma llamada y en llamadas consecutivas no deben duplicar scanned_chunks
    let n1 = eng
        .record_empty_chunks(&id, "world\t0\t0\nworld\t0\t0\nworld\t-1\t2\n")
        .unwrap();
    assert_eq!(n1, 2);
    let n2 = eng.record_empty_chunks(&id, "world\t-1\t2\nworld\t3\t-4\n").unwrap();
    assert_eq!(n2, 1);

    // Líneas malformadas devuelven Err en lugar de convertirse silenciosamente en (0,0)
    assert!(eng.record_empty_chunks(&id, "world\tnot_int\t0\n").is_err());
    assert!(eng.record_empty_chunks(&id, "world\t0\tnot_int\n").is_err());
    assert!(eng.record_empty_chunks(&id, "world\t0\n").is_err());

    let out = eng
        .finish_scan(&id, 8, 0, 3, false, true, false, false)
        .unwrap();
    assert!(out.contains("en 3 chunks"), "{out}");
    assert!(out.contains("Exportado:"), "{out}");

    // También verifica export_scan sin ID explícito (último escaneo)
    let csv_out = eng.export_scan("", "csv").unwrap();
    assert!(csv_out.contains(&format!("{id}-blocks.csv")), "{csv_out}");
    let csv_text = fs::read_to_string(tmp.path().join("exports").join(format!("{id}-blocks.csv"))).unwrap();
    assert_eq!(csv_text.lines().count(), 4); // header + 3 chunks únicos
}
