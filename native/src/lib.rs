mod analysis;
mod exporter;
mod history;
mod metrics;
mod model;
mod scanner;
mod state;
mod watch;
mod webhook;

use jni::objects::{JClass, JIntArray, JString};
use jni::sys::{jboolean, jdouble, jint, jlong, jstring};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn to_java_string(env: &mut JNIEnv, s: String) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn read_str(env: &mut JNIEnv, s: &JString) -> Result<String, String> {
    if s.is_null() {
        return Ok(String::new());
    }
    env.get_string(s)
        .map(|js| js.to_string_lossy().into_owned())
        .map_err(|e| format!("string JNI: {e}"))
}

fn err_line(msg: impl Into<String>) -> String {
    format!(
        "ERR\t1\t{}",
        msg.into().replace(['\t', '\n', '\r'], " ")
    )
}

fn guarded<F>(env: &mut JNIEnv, label: &str, f: F) -> jstring
where
    F: FnOnce(&mut JNIEnv) -> Result<String, String>,
{
    let out = match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => err_line(e),
        Err(_) => err_line(format!("panic en {label}")),
    };
    to_java_string(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_version(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    to_java_string(&mut env, env!("CARGO_PKG_VERSION").to_string())
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_init(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    config_tsv: JString,
) -> jstring {
    guarded(&mut env, "init", |env| {
        let dir = read_str(env, &data_dir)?;
        let cfg = read_str(env, &config_tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.init(&dir, &cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_configure(
    mut env: JNIEnv,
    _class: JClass,
    config_tsv: JString,
) -> jstring {
    guarded(&mut env, "configure", |env| {
        let cfg = read_str(env, &config_tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.reconfigure(&cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_shutdown(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "shutdown", |_| {
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.shutdown();
        Ok("OK\n".to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_beginScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_type: JString,
    target_label: JString,
    worlds_csv: JString,
    radius: jint,
    total_chunks: jint,
) -> jstring {
    guarded(&mut env, "beginScan", |env| {
        let st = read_str(env, &scan_type)?;
        let tl = read_str(env, &target_label)?;
        let wc = read_str(env, &worlds_csv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.begin_scan(st, tl, &wc, radius, total_chunks))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_recordEmptyChunks(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "recordEmptyChunks", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let n = eng.record_empty_chunks(&id, &text)?;
        Ok(format!("OK\t{n}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedBlockSection(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    world: JString,
    chunk_x: jint,
    chunk_z: jint,
    ids: JIntArray,
    targets: JIntArray,
    min_y: jint,
    height: jint,
    ox: jdouble,
    oy: jdouble,
    oz: jdouble,
    mark_done: jboolean,
    empty_sections: jlong,
) -> jstring {
    guarded(&mut env, "feedBlockSection", |env| {
        let id = read_str(env, &scan_id)?;
        let w = read_str(env, &world)?;

        let id_buf = if ids.is_null() {
            Vec::new()
        } else {
            let len = env
                .get_array_length(&ids)
                .map_err(|e| format!("array len: {e}"))? as usize;
            let mut b = vec![0i32; len];
            if len > 0 {
                env.get_int_array_region(&ids, 0, &mut b)
                    .map_err(|e| format!("array read: {e}"))?;
            }
            b
        };

        let target_buf = if targets.is_null() {
            Vec::new()
        } else {
            let tlen = env
                .get_array_length(&targets)
                .map_err(|e| format!("targets len: {e}"))? as usize;
            let mut tb = vec![0i32; tlen];
            if tlen > 0 {
                env.get_int_array_region(&targets, 0, &mut tb)
                    .map_err(|e| format!("targets read: {e}"))?;
            }
            tb
        };

        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.feed_block_section(
            &id,
            &w,
            chunk_x,
            chunk_z,
            &id_buf,
            &target_buf,
            min_y,
            height,
            ox,
            oy,
            oz,
            mark_done != 0,
            empty_sections,
        )?;
        Ok("OK".to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedTiles(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "feedTiles", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let scanned = eng.feed_tiles(&id, &text)?;
        Ok(format!("OK\t{scanned}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedStats(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "feedStats", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let scanned = eng.feed_stats(&id, &text)?;
        Ok(format!("OK\t{scanned}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_finishScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    duration_ms: jlong,
    skipped_chunks: jint,
    palette_skipped: jint,
    cancelled: jboolean,
    auto_export: jboolean,
    is_watch: jboolean,
    manual_watch: jboolean,
) -> jstring {
    guarded(&mut env, "finishScan", |env| {
        let id = read_str(env, &scan_id)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.finish_scan(
            &id,
            duration_ms,
            skipped_chunks,
            palette_skipped,
            cancelled != 0,
            auto_export != 0,
            is_watch != 0,
            manual_watch != 0,
        )
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_exportScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    format: JString,
) -> jstring {
    guarded(&mut env, "exportScan", |env| {
        let id = read_str(env, &scan_id)?;
        let fmt = read_str(env, &format)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.export_scan(&id, &fmt)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHistory(
    mut env: JNIEnv,
    _class: JClass,
    limit: jint,
) -> jstring {
    guarded(&mut env, "getHistory", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.history.format_history_lines(limit.max(1) as usize))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHistoryIds(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "getHistoryIds", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.history.ids().join("\n"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_diffScans(
    mut env: JNIEnv,
    _class: JClass,
    id_a: JString,
    id_b: JString,
) -> jstring {
    guarded(&mut env, "diffScans", |env| {
        let a = read_str(env, &id_a)?;
        let b = read_str(env, &id_b)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.diff_scans(&a, &b)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getClusters(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
) -> jstring {
    guarded(&mut env, "getClusters", |env| {
        let id = read_str(env, &scan_id)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.get_clusters(&id)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHeatmap(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    world: JString,
) -> jstring {
    guarded(&mut env, "getHeatmap", |env| {
        let id = read_str(env, &scan_id)?;
        let w = read_str(env, &world)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.get_heatmap(&id, &w)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_watchStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "watchStatus", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.watch.format_status(&eng.config))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_watchSetEnabled(
    mut env: JNIEnv,
    _class: JClass,
    enabled: jboolean,
) -> jstring {
    guarded(&mut env, "watchSetEnabled", |_| {
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let cfg = eng.config.clone();
        Ok(eng.watch.set_enabled(enabled != 0, &cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_metricsStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "metricsStatus", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.metrics.format_status())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_updateServerMetrics(
    _env: JNIEnv,
    _class: JClass,
    tps: jdouble,
    mspt: jdouble,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Ok(eng) = state::engine().lock() {
            eng.metrics.update_server(tps, mspt);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChunkRecord, EngineConfig, ScanRecord};
    use std::collections::BTreeMap;

    #[test]
    fn scan_single_and_multi_target() {
        let mut buf = vec![0i32; 256 * 2];
        buf[0] = 42;
        buf[5] = 42;
        buf[324] = 99;
        let single = scanner::scan_block_ids(&buf, &[42], 0, 0, 60, 2, 0.0, 60.0, 0.0).unwrap();
        assert_eq!(single.count, 2);
        assert_eq!(single.nearest.unwrap().0, 0);

        let multi = scanner::scan_block_ids(&buf, &[42, 99], 0, 0, 60, 2, 0.0, 60.0, 0.0).unwrap();
        assert_eq!(multi.count, 3);
    }

    #[test]
    fn scan_rejects_bad_input() {
        assert!(scanner::scan_block_ids(&[1, 2, 3], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
        assert!(scanner::scan_block_ids(&vec![0; 256], &[], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    }

    #[test]
    fn tile_batch_counts_and_validates() {
        let input = "CHUNK\tworld\t0\t0\t0.0\t5.0\t0.0\n\
                     TILE\t1\t64\t1\n\
                     TILE\t2\t64\t2\n\
                     CHUNK\tworld_nether\t1\t0\t0.0\t5.0\t0.0\n\
                     TILE\t20\t70\t0\n";
        let res = scanner::parse_tile_batch(input).unwrap();
        assert_eq!(res.total, 3);
        assert_eq!(res.nearest.unwrap().x, 1);

        let bad = "CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t20\t64\t0\n";
        assert!(scanner::parse_tile_batch(bad).is_err());
    }

    #[test]
    fn stats_batch_scores_chunks() {
        let cfg = EngineConfig::default();
        let input = "CHUNK\tworld\t0\t0\t3\t1\n\
                     ENTITY\tworld\t0\t0\tZOMBIE\t3\n\
                     TILE\tworld\t0\t0\tHOPPER\t1\n\
                     CHUNK\tworld\t1\t0\t10\t0\n\
                     ENTITY\tworld\t1\t0\tCOW\t10\n";
        let res = scanner::analyze_stats_batch(input, &cfg).unwrap();
        assert_eq!(res.chunks[0].x, 0);
        assert!((res.chunks[0].score - 10.0).abs() < 1e-6);
        assert_eq!(res.entity_totals["ZOMBIE"], 3);
        assert_eq!(res.tile_totals["HOPPER"], 1);
    }

    #[test]
    fn diff_and_clusters_and_heatmap() {
        let mut a = ScanRecord {
            scan_id: "aaaa1111".into(),
            scan_type: "lag".into(),
            target_label: "lag".into(),
            worlds: vec!["world".into()],
            total: 25,
            chunks_scanned: 25,
            entity_totals: BTreeMap::from([("ZOMBIE".into(), 20), ("COW".into(), 5)]),
            tile_totals: BTreeMap::from([("HOPPER".into(), 3)]),
            chunks: vec![
                ChunkRecord { world: "world".into(), x: 0, z: 0, score: 25.0, entities: 25, ..Default::default() },
                ChunkRecord { world: "world".into(), x: 1, z: 1, score: 24.0, tiles: 4, hoppers: 2, spawners: 2, ..Default::default() },
                ChunkRecord { world: "world".into(), x: 2, z: 1, score: 7.0, tiles: 1, hoppers: 1, ..Default::default() },
                ChunkRecord { world: "world".into(), x: 2, z: 2, score: 2.0, tiles: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        let mut b = a.clone();
        b.scan_id = "bbbb2222".into();
        b.total = 30;
        *b.entity_totals.get_mut("ZOMBIE").unwrap() = 25;
        *b.tile_totals.get_mut("HOPPER").unwrap() = 4;
        b.chunks[0].score = 30.0;
        b.chunks[0].entities = 30;
        b.chunks[2].score = 14.0;
        b.chunks[2].tiles = 2;
        b.chunks[2].hoppers = 2;

        let diff = analysis::diff_records(&a, &b).unwrap();
        assert_eq!(diff.delta_total, 5);
        assert_eq!(diff.chunk_deltas[0].x, 2);
        assert!((diff.chunk_deltas[0].delta - 7.0).abs() < 1e-6);

        let clusters = analysis::find_clusters(&b, 0.0001);
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].chunk_count, 3);
        assert!((clusters[0].total_value - 40.0).abs() < 1e-6);

        let hm = analysis::render_heatmap(&b, Some("world"), 15).unwrap();
        assert!(hm.contains("HEADER\tworld\t0\t2\t0\t2\t30.00\t0\t0"));

        a.scan_type = "blocks".into();
        assert!(analysis::diff_records(&a, &b).is_err());
    }

    #[test]
    fn export_json_and_csv_format() {
        let rec = ScanRecord {
            scan_id: "deadbeef".into(),
            scan_type: "blocks".into(),
            target_label: "minecraft:diamond_block".into(),
            worlds: vec!["world".into(), "world_nether".into()],
            total: 8,
            chunks_scanned: 50,
            chunks: vec![
                ChunkRecord { world: "world".into(), x: 0, z: 0, count: 7, ..Default::default() },
                ChunkRecord { world: "world_nether".into(), x: 0, z: 0, count: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        let json = exporter::to_json(&rec);
        assert!(json.contains("\"worlds\":[\"world\",\"world_nether\"]"));
        assert!(json.contains("\"world\":\"world_nether\""));

        let csv = exporter::to_csv(&rec);
        assert!(csv.contains("world_nether,0,0,1,0.00"));
    }

    #[test]
    fn history_roundtrip_and_trim() {
        let dir = std::env::temp_dir().join(format!("rustscan-hist-test-{}", model::now_millis()));
        let mut store = history::HistoryStore::default();
        for i in 0..3 {
            store.record(
                ScanRecord {
                    scan_id: format!("id00000{i}"),
                    scan_type: "lag".into(),
                    target_label: "lag".into(),
                    worlds: vec!["world".into()],
                    total: i * 10,
                    ..Default::default()
                },
                &dir,
                2,
            );
        }
        let mut reloaded = history::HistoryStore::default();
        reloaded.load(&dir, 2);
        assert_eq!(reloaded.ids(), vec!["id000002", "id000001"]);
        let pair = reloaded.find_latest_pair().unwrap();
        assert_eq!(pair.0.scan_id, "id000001");
        assert_eq!(pair.1.scan_id, "id000002");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watch_triggers_threshold_and_spike_alerts() {
        let mut cfg = EngineConfig::default();
        cfg.watch_lag_threshold = 20.0;
        cfg.watch_delta_threshold = 4.0;
        cfg.watch_cooldown_seconds = 0;

        let metrics = metrics::MetricsRuntime::default();
        let mut watch = watch::WatchEngine::default();

        let r1 = ScanRecord {
            scan_id: "aaaa1111".into(),
            scan_type: "lag".into(),
            worlds: vec!["world".into()],
            total: 25,
            chunks: vec![
                ChunkRecord { world: "world".into(), x: 0, z: 0, score: 25.0, entities: 25, ..Default::default() },
                ChunkRecord { world: "world".into(), x: 2, z: 1, score: 7.0, tiles: 1, hoppers: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        let out1 = watch.evaluate(&r1, &cfg, &metrics, true);
        assert!(out1.contains("Umbral de lag superado"));

        let mut r2 = r1.clone();
        r2.scan_id = "bbbb2222".into();
        r2.chunks[1].score = 14.0;
        let out2 = watch.evaluate(&r2, &cfg, &metrics, true);
        assert!(out2.contains("Pico de lag +7.0"));
    }

    #[test]
    fn webhook_payload_contains_hotspot_and_delta() {
        let rec = ScanRecord {
            scan_id: "12345678".into(),
            scan_type: "lag".into(),
            worlds: vec!["world".into()],
            total: 30,
            chunks_scanned: 25,
            ..Default::default()
        };
        let hot = ChunkRecord {
            world: "world".into(),
            x: 2,
            z: 1,
            score: 14.0,
            tiles: 2,
            hoppers: 2,
            ..Default::default()
        };
        let json = webhook::build_alert_payload("lag_threshold_and_spike", "msg", &rec, Some(&hot), Some(7.0));
        assert!(json.contains("\"alertType\":\"lag_threshold_and_spike\""));
        assert!(json.contains("\"deltaScore\":7.00"));
        assert!(json.contains("\"chunkX\":2,\"chunkZ\":1"));
    }
}
