use crate::analysis;
use crate::exporter;
use crate::history::HistoryStore;
use crate::metrics::MetricsRuntime;
use crate::model::{
    clean_tsv, json_escape, now_millis, ChunkRecord, EngineConfig, NearestBlock, ScanRecord,
};
use crate::scanner;
use crate::state::EngineState;
use crate::watch::WatchEngine;
use crate::webhook;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rustscan-{prefix}-{}-{}-{}",
            std::process::id(),
            now_millis(),
            id
        ));
        fs::create_dir_all(&path).expect("crear directorio temporal de test");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn pick_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind puerto libre");
    listener.local_addr().unwrap().port()
}

fn send_raw_http(port: u16, request: &str) -> String {
    let mut last_err = None;
    for _ in 0..20 {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                stream.flush().unwrap();
                let mut resp = String::new();
                stream.read_to_string(&mut resp).unwrap();
                return resp;
            }
            Err(e) => {
                last_err = Some(e);
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    panic!(
        "no se pudo conectar a 127.0.0.1:{port}: {:?}",
        last_err
    );
}

fn spawn_one_shot_http_server(
    status_line: &'static str,
) -> (u16, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock webhook");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "mock webhook en 127.0.0.1:{port} nunca recibió conexión"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("accept mock webhook falló: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&raw[..pos]);
                        let content_len: usize = headers
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + content_len {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let response = format!(
            "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
        String::from_utf8_lossy(&raw).into_owned()
    });
    (port, handle)
}

// ============================================================================
// 1. model.rs
// ============================================================================

#[test]
fn model_config_parse_tsv_clamps_and_normalizes() {
    let tsv = "\
        entity_weight\t1.5\n\
        tile_weight\t2.5\n\
        hopper_weight\t7.0\n\
        spawner_weight\t4.0\n\
        top_chunks\t0\n\
        history_max_entries\t999\n\
        history_dir\tcustom_hist\n\
        export_dir\tcustom_exp\n\
        watch_enabled\ttrue\n\
        watch_interval_seconds\t1\n\
        watch_radius\t-5\n\
        watch_lag_threshold\t0.0\n\
        watch_delta_threshold\t-3.0\n\
        watch_cooldown_seconds\t-10\n\
        watch_webhook_url\thttp://127.0.0.1:9999/hook\n\
        metrics_enabled\ttrue\n\
        metrics_bind\t0.0.0.0\n\
        metrics_port\t80\n\
        metrics_path\tprom\n\
        unknown_key\tignored\n";
    let cfg = EngineConfig::parse_tsv(tsv);
    assert!((cfg.entity_weight - 1.5).abs() < 1e-9);
    assert!((cfg.tile_weight - 2.5).abs() < 1e-9);
    assert!((cfg.hopper_weight - 7.0).abs() < 1e-9);
    assert!((cfg.spawner_weight - 4.0).abs() < 1e-9);
    assert_eq!(cfg.top_chunks, 1);
    assert_eq!(cfg.history_max_entries, 200);
    assert_eq!(cfg.history_dir, "custom_hist");
    assert_eq!(cfg.export_dir, "custom_exp");
    assert!(cfg.watch_enabled);
    assert_eq!(cfg.watch_interval_seconds, 5);
    assert_eq!(cfg.watch_radius, 0);
    assert!((cfg.watch_lag_threshold - 0.1).abs() < 1e-9);
    assert!((cfg.watch_delta_threshold - 0.1).abs() < 1e-9);
    assert_eq!(cfg.watch_cooldown_seconds, 0);
    assert_eq!(cfg.watch_webhook_url, "http://127.0.0.1:9999/hook");
    assert!(cfg.metrics_enabled);
    assert_eq!(cfg.metrics_bind, "0.0.0.0");
    assert_eq!(cfg.metrics_port, 1024);
    assert_eq!(cfg.metrics_path, "/prom");
}

#[test]
fn model_clean_tsv_and_json_escape() {
    assert_eq!(clean_tsv("a\tb\nc\rd"), "a b c d");
    let escaped = json_escape("a\"b\\c\nd\re\tf\x01\x1f");
    assert_eq!(escaped, r#"a\"b\\c\nd\re\tf\u0001\u001f"#);
}

// ============================================================================
// 2. scanner.rs
// ============================================================================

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

    // Origen en (-42.0, -60.0, -78.0):
    // dist1 = sqrt((-45 - -42)^2 + (-64 - -60)^2 + (-78 - -78)^2) = sqrt(9 + 16 + 0) = 5.0
    // dist2 = sqrt((-33 - -42)^2 + (-61 - -60)^2 + (-70 - -78)^2) = sqrt(81 + 1 + 64) = sqrt(146)
    let res = scanner::scan_block_ids(&buf, &[77], -3, -5, -64, 4, -42.0, -60.0, -78.0).unwrap();
    assert_eq!(res.count, 2);
    let (nx, ny, nz, dist) = res.nearest.expect("debe encontrar bloque más cercano");
    assert_eq!((nx, ny, nz), (-45, -64, -78));
    assert!((dist - 5.0).abs() < 1e-9, "distancia esperada 5.0, obtuvo {dist}");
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
    // height <= 0
    assert!(scanner::scan_block_ids(&[], &[1], 0, 0, 0, 0, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&vec![0; 256], &[1], 0, 0, 0, -2, 0.0, 0.0, 0.0).is_err());
    // targets vacío
    assert!(scanner::scan_block_ids(&vec![0; 256], &[], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    // tamaño de buffer incorrecto (muy corto y muy largo)
    assert!(scanner::scan_block_ids(&[1, 2, 3], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
    assert!(scanner::scan_block_ids(&vec![0; 257], &[1], 0, 0, 0, 1, 0.0, 0.0, 0.0).is_err());
}

#[test]
fn scanner_tile_batch_negative_coords_multi_world_and_errors() {
    // -1.div_euclid(16) == -1, -16.div_euclid(16) == -1, -17.div_euclid(16) == -2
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
    // El tile (16,70,0) está a distancia 0.0 del origen de su chunk en world_nether
    let n = res.nearest.unwrap();
    assert_eq!(n.world, "world_nether");
    assert_eq!((n.x, n.y, n.z), (16, 70, 0));
    assert!((n.distance - 0.0).abs() < 1e-9);

    // Tile fuera de chunk en X y en Z (positivo y negativo)
    let err_x_pos = scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t16\t64\t0\n").unwrap_err();
    assert!(err_x_pos.contains("fuera del chunk"), "{err_x_pos}");
    let err_x_neg = scanner::parse_tile_batch("CHUNK\tworld\t-1\t-1\t0.0\t0.0\t0.0\nTILE\t-17\t64\t-1\n").unwrap_err();
    assert!(err_x_neg.contains("fuera del chunk"), "{err_x_neg}");
    let err_z_pos = scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t0\t64\t16\n").unwrap_err();
    assert!(err_z_pos.contains("fuera del chunk"), "{err_z_pos}");
    let err_z_neg = scanner::parse_tile_batch("CHUNK\tworld\t-1\t-1\t0.0\t0.0\t0.0\nTILE\t-1\t64\t-17\n").unwrap_err();
    assert!(err_z_neg.contains("fuera del chunk"), "{err_z_neg}");
    // TILE sin CHUNK previo
    assert!(scanner::parse_tile_batch("TILE\t0\t64\t0\n").is_err());
    // CHUNK incompleto
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\n").is_err());
    // TILE incompleto
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t1\t2\n").is_err());
    // Números inválidos
    assert!(scanner::parse_tile_batch("CHUNK\tworld\txyz\t0\t0.0\t0.0\t0.0\n").is_err());
    assert!(scanner::parse_tile_batch("CHUNK\tworld\t0\t0\t0.0\t0.0\t0.0\nTILE\t1\tmal\t0\n").is_err());
}

#[test]
fn scanner_stats_batch_custom_weights_multi_world_ties_and_errors() {
    let mut cfg = EngineConfig::default();
    cfg.entity_weight = 2.0;
    cfg.tile_weight = 3.0;
    cfg.hopper_weight = 10.0;
    cfg.spawner_weight = 8.0;

    // world (1,0): 5 ent (10) + 2 tiles (6) + 1 hopper (10) + 1 spawner (8) = 34.0
    // world (0,0): 17 ent (34) = 34.0 -> empate con (1,0), gana (0,0) por x ascendente
    // world_nether (-1,0): 17 ent (34) -> empate con world, gana "world" antes que "world_nether"
    // world (0,-1): 17 ent (34) -> empate con (0,0), gana (0,-1) por z ascendente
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

    // TSV malformado
    assert!(scanner::analyze_stats_batch("CHUNK\tworld\t0\t0\n", &cfg).is_err());
    assert!(scanner::analyze_stats_batch("ENTITY\tworld\t0\t0\tZOMBIE\n", &cfg).is_err());
    assert!(scanner::analyze_stats_batch("TILE\tworld\t0\t0\tHOPPER\tno_num\n", &cfg).is_err());
}

// ============================================================================
// 3. analysis.rs
// ============================================================================

#[test]
fn analysis_diff_positive_negative_appear_disappear_modes_and_identical() {
    // Modo LAG: chunk (0,0) sube, (1,0) baja, (2,0) desaparece, (3,0) aparece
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
    // Ordenado por |delta| descendente: (0,0) +15, (3,0) +12, (1,0) -10, (2,0) -5
    assert_eq!((diff.chunk_deltas[0].x, diff.chunk_deltas[0].delta), (0, 15.0));
    assert_eq!((diff.chunk_deltas[1].x, diff.chunk_deltas[1].delta), (3, 12.0));
    assert_eq!((diff.chunk_deltas[2].x, diff.chunk_deltas[2].delta), (1, -10.0));
    assert_eq!((diff.chunk_deltas[3].x, diff.chunk_deltas[3].delta), (2, -5.0));

    // Escaneos idénticos
    let same = analysis::diff_records(&a, &a).unwrap();
    assert!(same.chunk_deltas.is_empty());
    assert_eq!(same.delta_total, 0);
    let formatted_same = analysis::format_diff_output(&a, &a, &same, 10);
    assert!(formatted_same.contains("Sin cambios relevantes"));

    // Modo BLOCKS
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

    // Tipos incompatibles
    assert!(analysis::diff_records(&ba, &b).is_err());
}

#[test]
fn analysis_clusters_world_isolation_4_connected_u_shape_blocks_and_min_value() {
    // Forma en U de 7 chunks en "world":
    // (0,0)-(0,1)-(0,2)-(1,2)-(2,2)-(2,1)-(2,0)
    // Más un chunk diagonal en (3,-1) que NO debe unirse (solo adyacente en diagonal a (2,0))
    // Más (0,0) en "world_nether" que NO debe mezclarse con "world"
    let scan = ScanRecord {
        scan_id: "clust001".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 1, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 0, z: 2, score: 2.0, entities: 2, ..Default::default() }, // puente débil
            ChunkRecord { world: "world".into(), x: 1, z: 2, score: 2.0, entities: 2, ..Default::default() }, // puente débil
            ChunkRecord { world: "world".into(), x: 2, z: 2, score: 5.0, entities: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 1, score: 12.0, entities: 10, tiles: 1, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 2, z: 0, score: 5.0, entities: 5, ..Default::default() },
            // Diagonal a (2,0) -> debe ser cluster independiente
            ChunkRecord { world: "world".into(), x: 3, z: -1, score: 8.0, entities: 8, ..Default::default() },
            // Mismas coords (0,0) en otro mundo -> debe ser cluster independiente
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 20.0, entities: 20, ..Default::default() },
        ],
        ..Default::default()
    };

    let clusters = analysis::find_clusters(&scan, 0.0001);
    assert_eq!(clusters.len(), 3);
    // Cluster 0: la U de 7 chunks en world (total 5+5+2+2+5+12+5 = 36.0)
    assert_eq!(clusters[0].world, "world");
    assert_eq!(clusters[0].chunk_count, 7);
    assert!((clusters[0].total_value - 36.0).abs() < 1e-9);
    assert_eq!((clusters[0].peak_x, clusters[0].peak_z), (2, 1));
    assert_eq!((clusters[0].min_x, clusters[0].max_x, clusters[0].min_z, clusters[0].max_z), (0, 2, 0, 2));
    // Cluster 1: world_nether (0,0) score 20.0
    assert_eq!(clusters[1].world, "world_nether");
    assert_eq!(clusters[1].chunk_count, 1);
    assert!((clusters[1].total_value - 20.0).abs() < 1e-9);
    // Cluster 2: diagonal (3,-1) score 8.0
    assert_eq!(clusters[2].world, "world");
    assert_eq!(clusters[2].chunk_count, 1);
    assert_eq!((clusters[2].peak_x, clusters[2].peak_z), (3, -1));

    // Filtro min_value = 3.0 elimina el puente (0,2) y (1,2), partiendo la U en 2 clusters!
    let filtered = analysis::find_clusters(&scan, 3.0);
    assert_eq!(filtered.len(), 4);
    assert_eq!(filtered[0].chunk_count, 3); // brazo derecho (2,2),(2,1),(2,0) = 22.0
    assert!((filtered[0].total_value - 22.0).abs() < 1e-9);

    // Modo blocks (L de 5 chunks)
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

    // Las 4 diagonales (+1,+1), (+1,-1), (-1,+1), (-1,-1) NO deben unirse con el centro (10,10)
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
    // 1. Grilla 21x21 con pico en el centro (10,10) y max_size=5 -> ventana 8..=12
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
    // Verifica filas ASCII, niveles CSV y CELL del pico (50.0 -> nivel 4 '█', 1.0 -> nivel 1 '░')
    assert!(hm_center.contains("ROW\t8\t░░░░░\t1,1,1,1,1\n"), "{hm_center}");
    assert!(hm_center.contains("ROW\t10\t░░█░░\t1,1,4,1,1\n"), "{hm_center}");
    assert!(hm_center.contains("CELL\t10\t10\t4\t50.00\t0\t0\n"), "{hm_center}");

    // 1b. Grilla con los 5 niveles exactos: 0 (.), 1 (░ <0.25), 2 (▒ 0.25..0.5), 3 (▓ 0.5..0.8), 4 (█ >=0.8)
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

    // 2. Pico en el borde máximo (20,20) con max_size=5 -> debe recortar ventana completa 16..=20 (ancho 5!)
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

    // 3. Mapa todo en cero (max_val == 0)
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

    // 4. Mundo inexistente -> Err
    assert!(analysis::render_heatmap(&zero_scan, Some("no_existe"), 15).is_err());

    // 5. Sin chunks -> Err
    let empty_scan = ScanRecord::default();
    assert!(analysis::render_heatmap(&empty_scan, None, 15).is_err());

    // 6. Selección automática del mundo más activo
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

// ============================================================================
// 4. history.rs
// ============================================================================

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
        ("aa11", "entities"), // exact match que también es prefijo de aa110001 y aa110002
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

    // Exacto (case-insensitive)
    assert_eq!(store.find("BB220003").unwrap().scan_id, "bb220003");
    // Exacto incluso si hay otros IDs con ese prefijo
    assert_eq!(store.find("aa11").unwrap().scan_id, "aa11");
    // Prefijo único
    assert_eq!(store.find("bb22").unwrap().scan_id, "bb220003");
    // Prefijo ambiguo (coincide con aa110001, aa110002, aa11)
    assert!(store.find("aa").is_none());
    assert!(store.find("aa1100").is_none());
    // Inexistente y vacío
    assert!(store.find("zzzz").is_none());
    assert!(store.find("   ").is_none());

    // find_latest_pair: último es "entities" (único) -> None
    assert!(store.find_latest_pair().is_none());

    // Añadimos otro "lag" con un "blocks" y "entities" en medio -> debe emparejar bb220003 y cc330004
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

    // Los 3 primeros deben haberse borrado físicamente del disco
    for i in 0..3 {
        let evicted = tmp.path().join(format!("id00000{i}.tsv"));
        assert!(!evicted.exists(), "el archivo viejo {:?} debería haberse eliminado", evicted);
    }
    for i in 3..5 {
        let kept = tmp.path().join(format!("id00000{i}.tsv"));
        assert!(kept.exists(), "el archivo retenido {:?} debería existir", kept);
    }

    let index_text = fs::read_to_string(tmp.path().join("index.tsv")).unwrap();
    let lines: Vec<&str> = index_text.lines().collect();
    assert_eq!(lines, vec!["id000003", "id000004"]);

    // Al recargar con max_entries = 1, debe borrar id000003.tsv y actualizar index.tsv
    let mut smaller = HistoryStore::default();
    smaller.load(tmp.path(), 1);
    assert_eq!(smaller.ids(), vec!["id000004"]);
    assert!(!tmp.path().join("id000003.tsv").exists());
    assert_eq!(
        fs::read_to_string(tmp.path().join("index.tsv")).unwrap().trim(),
        "id000004"
    );
}

// ============================================================================
// 5. exporter.rs
// ============================================================================

#[test]
fn exporter_json_and_csv_escaping_disk_write_and_invalid_format() {
    let tmp = TempDir::new("export");
    let rec = ScanRecord {
        scan_id: "exp001".into(),
        scan_type: "blocks".into(),
        target_label: "mat\"quote\\slash\nline\ttab\x07bell".into(),
        timestamp_ms: 42,
        worlds: vec!["world,1".into(), "world\"2".into()],
        radius: 2,
        chunks_scanned: 2,
        total: 3,
        nearest: Some(NearestBlock {
            world: "world,1".into(),
            x: 1,
            y: 64,
            z: -2,
            distance: 2.24,
        }),
        entity_totals: BTreeMap::from([("MOB\"A".into(), 2)]),
        tile_totals: BTreeMap::from([("TILE\\B".into(), 1)]),
        chunks: vec![
            ChunkRecord {
                world: "world,1".into(),
                x: 0,
                z: 0,
                count: 2,
                score: 4.5,
                entities: 1,
                tiles: 2,
                hoppers: 1,
                spawners: 0,
            },
            ChunkRecord {
                world: "world\"2".into(),
                x: -1,
                z: 3,
                count: 1,
                score: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let json_path = exporter::export_record(&rec, "json", tmp.path()).unwrap();
    assert_eq!(json_path.file_name().unwrap(), "exp001-blocks.json");
    let json = fs::read_to_string(&json_path).unwrap();
    assert!(json.starts_with('{') && json.ends_with('}'), "JSON no cerrado: {json}");
    assert_valid_json_structure(&json);
    assert!(json.contains(r#""target":"mat\"quote\\slash\nline\ttab\u0007bell""#));
    assert!(json.contains(r#""worlds":["world,1","world\"2"]"#));
    assert!(json.contains(r#""entityTotals":{"MOB\"A":2}"#));
    assert!(json.contains(r#""tileTotals":{"TILE\\B":1}"#));
    assert!(json.contains(r#""nearest":{"world":"world,1","x":1,"y":64,"z":-2}"#));
    assert!(json.contains(
        r#""chunks":[{"world":"world,1","chunkX":0,"chunkZ":0,"count":2,"score":4.50,"entities":1,"tiles":2,"hoppers":1,"spawners":0},{"world":"world\"2","chunkX":-1,"chunkZ":3,"count":1,"score":0.00,"entities":0,"tiles":0,"hoppers":0,"spawners":0}]"#
    ));

    let csv_path = exporter::export_record(&rec, "csv", tmp.path()).unwrap();
    assert_eq!(csv_path.file_name().unwrap(), "exp001-blocks.csv");
    let csv = fs::read_to_string(&csv_path).unwrap();
    let csv_lines: Vec<&str> = csv.lines().collect();
    assert_eq!(
        csv_lines[0],
        "world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners"
    );
    assert_eq!(csv_lines[1], "\"world,1\",0,0,2,4.50,1,2,1,0");
    assert_eq!(csv_lines[2], "\"world\"\"2\",-1,3,1,0.00,0,0,0,0");

    // Formato no soportado rechazado
    assert!(exporter::export_record(&rec, "xml", tmp.path()).is_err());
}

// ============================================================================
// 6. watch.rs
// ============================================================================

#[test]
fn watch_alert_types_healthy_and_cooldown_auto_vs_manual() {
    let mut cfg = EngineConfig::default();
    cfg.watch_lag_threshold = 20.0;
    cfg.watch_delta_threshold = 5.0;
    cfg.watch_cooldown_seconds = 60;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();

    // 1. Ronda sana (manual -> Watch OK, auto -> OK\n)
    let healthy = ScanRecord {
        scan_id: "w001".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 5,
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 5.0,
            entities: 5,
            ..Default::default()
        }],
        ..Default::default()
    };
    let out_healthy_manual = watch.evaluate(&healthy, &cfg, &metrics, true);
    assert!(out_healthy_manual.contains("Watch OK"));
    assert_eq!(watch.alerts_fired, 0);

    let out_healthy_auto = watch.evaluate(&healthy, &cfg, &metrics, false);
    assert_eq!(out_healthy_auto, "OK\n");
    assert_eq!(watch.alerts_fired, 0);

    // 2. Solo pico (lag_spike): score 5 -> 12 (delta +7 >= 5, pero 12 < umbral 20)
    let (port_spike, handle_spike) = spawn_one_shot_http_server("204 No Content");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_spike}/hook");
    let spike_only = ScanRecord {
        scan_id: "w002".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 12,
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 12.0,
            entities: 12,
            ..Default::default()
        }],
        ..Default::default()
    };
    let out_spike = watch.evaluate(&spike_only, &cfg, &metrics, false);
    assert!(out_spike.contains("Pico de lag +7.0"));
    assert!(out_spike.contains("Webhook enviado (HTTP 204)"));
    assert_eq!(watch.alerts_fired, 1);
    let raw_spike = handle_spike.join().unwrap();
    assert!(raw_spike.contains("\"alertType\":\"lag_spike\""));

    // 3. Cooldown real: ronda automática inmediata con umbral superado DEBE silenciarse
    cfg.watch_webhook_url.clear();
    let over_threshold = ScanRecord {
        scan_id: "w003".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 25,
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 1,
            z: 0,
            score: 25.0,
            entities: 25,
            ..Default::default()
        }],
        ..Default::default()
    };
    let out_silenced = watch.evaluate(&over_threshold, &cfg, &metrics, false);
    assert_eq!(out_silenced, "OK\n");
    assert_eq!(watch.alerts_fired, 1, "el cooldown debió silenciar la alerta automática");

    // 4. Ronda manual dentro del cooldown SÍ dispara alerta (solo umbral: lag_threshold, delta=0)
    let (port_thr, handle_thr) = spawn_one_shot_http_server("204 No Content");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_thr}/hook");
    let out_thr = watch.evaluate(&over_threshold, &cfg, &metrics, true);
    assert!(out_thr.contains("Umbral de lag superado"));
    assert_eq!(watch.alerts_fired, 2);
    let raw_thr = handle_thr.join().unwrap();
    assert!(raw_thr.contains("\"alertType\":\"lag_threshold\""));

    // 5. Combinada (lag_threshold_and_spike): score sube +10 (25 -> 35)
    let (port_both, handle_both) = spawn_one_shot_http_server("204 No Content");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_both}/hook");
    let combined = ScanRecord {
        scan_id: "w004".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 35,
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 1,
            z: 0,
            score: 35.0,
            entities: 35,
            ..Default::default()
        }],
        ..Default::default()
    };
    let out_both = watch.evaluate(&combined, &cfg, &metrics, true);
    assert!(out_both.contains("Pico de lag +10.0"));
    assert_eq!(watch.alerts_fired, 3);
    let raw_both = handle_both.join().unwrap();
    assert!(raw_both.contains("\"alertType\":\"lag_threshold_and_spike\""));
    assert!(raw_both.contains("\"deltaScore\":10.00"));

    // Status y toggle
    assert!(watch.set_enabled(true, &cfg).contains("Watch activado"));
    assert!(watch.format_status(&cfg).contains("ACTIVO"));
    assert!(watch.set_enabled(false, &cfg).contains("Watch desactivado"));
    assert!(watch.format_status(&cfg).contains("inactivo"));
}

// ============================================================================
// 7. metrics.rs (red real + concurrencia)
// ============================================================================

#[test]
fn metrics_real_http_endpoints_values_and_clean_stop() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/metrics".into();

    let mut runtime = MetricsRuntime::default();
    assert!(runtime.format_status().contains("desactivadas"));
    let msg = runtime.configure(&cfg).expect("debe iniciar servidor HTTP");
    assert!(msg.contains("Métricas Prometheus activas"), "msg: {msg}");
    assert!(runtime.format_status().contains("ACTIVAS"));

    runtime.update_server(19.25, 11.50);
    let scan_rec = ScanRecord {
        scan_id: "m001".into(),
        scan_type: "blocks".into(),
        worlds: vec!["world".into()],
        chunks_scanned: 25,
        duration_ms: 88,
        ..Default::default()
    };
    runtime.record_scan(&scan_rec);
    let watch_rec = ScanRecord {
        scan_id: "m002".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 42.5,
            entities: 30,
            tiles: 6,
            ..Default::default()
        }],
        ..Default::default()
    };
    runtime.record_watch(&watch_rec, true);

    // GET /metrics -> 200 OK
    let resp_metrics = send_raw_http(
        port,
        "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_metrics.starts_with("HTTP/1.1 200 OK\r\n"), "{resp_metrics}");
    assert!(resp_metrics.contains("rustscan_server_tps 19.25"));
    assert!(resp_metrics.contains("rustscan_server_mspt 11.50"));
    assert!(resp_metrics.contains("rustscan_scans_total{type=\"blocks\"} 1"));
    assert!(resp_metrics.contains("rustscan_last_scan_duration_ms{type=\"blocks\"} 88"));
    assert!(resp_metrics.contains("rustscan_last_scan_chunks{type=\"blocks\"} 25"));
    assert!(resp_metrics.contains("rustscan_watch_runs_total 1"));
    assert!(resp_metrics.contains("rustscan_watch_alerts_total 1"));
    assert!(resp_metrics.contains("rustscan_watch_max_chunk_score{world=\"world\"} 42.50"));
    assert!(resp_metrics.contains("rustscan_watch_total_entities{world=\"world\"} 30"));
    assert!(resp_metrics.contains("rustscan_watch_total_tiles{world=\"world\"} 6"));

    // GET /metrics?foo=bar -> 200 OK (ignora query string)
    let resp_qs = send_raw_http(
        port,
        "GET /metrics?debug=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_qs.starts_with("HTTP/1.1 200 OK\r\n"));

    // GET /health -> 200 OK + JSON
    let resp_health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_health.starts_with("HTTP/1.1 200 OK\r\n"), "{resp_health}");
    assert!(resp_health.contains("\"status\":\"ok\""));
    assert!(resp_health.contains("\"engine\":\"rust\""));
    assert!(resp_health.contains("\"tps\":19.25"));
    assert!(resp_health.contains("\"mspt\":11.50"));
    assert!(resp_health.contains("\"watchRuns\":1"));
    assert!(resp_health.contains("\"watchAlerts\":1"));

    // GET /noexiste -> 404
    let resp_404 = send_raw_http(
        port,
        "GET /noexiste HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_404.starts_with("HTTP/1.1 404 Not Found\r\n"), "{resp_404}");

    // POST /metrics -> 405
    let resp_405 = send_raw_http(
        port,
        "POST /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_405.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"), "{resp_405}");

    // NaN / valores extremos en update_server no corrompen /metrics
    runtime.update_server(f64::NAN, f64::INFINITY);
    let resp_nan = send_raw_http(
        port,
        "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_nan.contains("rustscan_server_tps 20.00"));
    assert!(resp_nan.contains("rustscan_server_mspt 0.00"));

    // Parada limpia: el puerto queda libre inmediatamente tras stop()
    runtime.stop();
    assert!(runtime.format_status().contains("desactivadas"));
    let rebind = TcpListener::bind(("127.0.0.1", port));
    assert!(rebind.is_ok(), "el puerto {port} debería quedar libre tras stop()");
}

#[test]
fn metrics_concurrent_scrapes_and_updates() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;

    let mut runtime = MetricsRuntime::default();
    let msg = runtime.configure(&cfg).expect("debe reportar servidor activo");
    assert!(msg.contains("Métricas Prometheus activas"), "{msg}");
    let data = Arc::clone(&runtime.data);

    let writer = thread::spawn(move || {
        let mut fake = MetricsRuntime::default();
        fake.data = data;
        for i in 0..30 {
            fake.update_server(20.0 - (i as f64) * 0.05, 5.0 + (i as f64) * 0.1);
            fake.record_scan(&ScanRecord {
                scan_id: format!("conc{i}"),
                scan_type: "lag".into(),
                chunks_scanned: 5,
                duration_ms: 10,
                ..Default::default()
            });
            thread::sleep(Duration::from_millis(2));
        }
    });

    let mut readers = Vec::new();
    for _ in 0..4 {
        readers.push(thread::spawn(move || {
            for i in 0..5 {
                let path = if i % 2 == 0 { "/metrics" } else { "/health" };
                let req = format!(
                    "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
                );
                let resp = send_raw_http(port, &req);
                assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
                let (_, body) = resp.split_once("\r\n\r\n").expect("cuerpo HTTP");
                if path == "/metrics" {
                    assert!(body.contains("rustscan_server_tps "), "{body}");
                    assert!(!body.contains("NaN"), "{body}");
                } else {
                    assert_valid_json_structure(body);
                    assert!(body.contains("\"status\":\"ok\""), "{body}");
                }
            }
        }));
    }

    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    runtime.stop();
}

// ============================================================================
// 8. webhook.rs (red real)
// ============================================================================

#[test]
fn webhook_real_http_post_204_500_headers_body_and_closed_port() {
    let payload = webhook::build_alert_payload(
        "lag_threshold_and_spike",
        "Pico detectado",
        &ScanRecord {
            scan_id: "wh001".into(),
            scan_type: "lag".into(),
            worlds: vec!["world".into()],
            total: 30,
            chunks_scanned: 25,
            ..Default::default()
        },
        Some(&ChunkRecord {
            world: "world".into(),
            x: 2,
            z: -3,
            score: 14.0,
            tiles: 2,
            hoppers: 2,
            ..Default::default()
        }),
        Some(7.0),
    );
    assert!(payload.contains("\"alertType\":\"lag_threshold_and_spike\""));
    assert!(payload.contains("\"deltaScore\":7.00"));
    assert!(payload.contains("\"chunkX\":2,\"chunkZ\":-3"));

    // 204 No Content: verificar método, path, headers y body exacto
    let (port_204, handle_204) = spawn_one_shot_http_server("204 No Content");
    let url_204 = format!("http://127.0.0.1:{port_204}/alerts/rustscan?v=1");
    let code_204 = webhook::send_http_post(&url_204, &payload).unwrap();
    assert_eq!(code_204, 204);

    let raw_req = handle_204.join().unwrap();
    let (headers_part, body_part) = raw_req
        .split_once("\r\n\r\n")
        .expect("request HTTP debe tener separador header/body");
    let mut header_lines = headers_part.lines();
    assert_eq!(
        header_lines.next().unwrap(),
        "POST /alerts/rustscan?v=1 HTTP/1.1"
    );
    assert!(headers_part.contains("Content-Type: application/json\r\n"));
    assert!(headers_part.contains(&format!("User-Agent: RustScan/{}\r\n", env!("CARGO_PKG_VERSION"))));
    assert_eq!(body_part, payload);

    // 500 Internal Server Error
    let (port_500, handle_500) = spawn_one_shot_http_server("500 Internal Server Error");
    let url_500 = format!("http://127.0.0.1:{port_500}/hook");
    let code_500 = webhook::send_http_post(&url_500, "{}").unwrap();
    assert_eq!(code_500, 500);
    let _ = handle_500.join().unwrap();

    // Puerto cerrado -> Err
    let closed_port = pick_free_port();
    let err = webhook::send_http_post(&format!("http://127.0.0.1:{closed_port}/hook"), "{}");
    assert!(err.is_err(), "enviar a puerto cerrado debe devolver Err");

    // Esquema no http:// -> Err
    assert!(webhook::send_http_post("https://example.com/hook", "{}").is_err());
}

// ============================================================================
// 9. state.rs (end-to-end del motor)
// ============================================================================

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

    // 1. Escaneo blocks completo: record_empty_chunks + feed_block_section + finish_scan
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
    sec[0] = 42; // (0, -64, 0)
    sec[16 + 1] = 42; // (1, -64, 1)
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
    nether_sec[0] = 42; // (0, 80, 0)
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

    // Export explícito JSON y CSV
    let exp_json = eng.export_scan(&id_blocks, "json").unwrap();
    let exp_csv = eng.export_scan(&id_blocks, "csv").unwrap();
    assert!(exp_json.contains(".json"));
    assert!(exp_csv.contains(".csv"));
    assert!(tmp.path().join("exports").join(format!("{id_blocks}-blocks.json")).exists());
    assert!(tmp.path().join("exports").join(format!("{id_blocks}-blocks.csv")).exists());

    // 2. Dos escaneos lag para clusters, heatmap y diff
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

    // 3. Escaneo cancelado: NO debe guardarse en historial, NO debe sobrescribir last_scan,
    //    NO debe romper el último par ni auto-exportar.
    let history_before = eng.history.ids();
    let last_before = eng.last_scan.as_ref().unwrap().scan_id.clone();

    let id_cancelled = eng.begin_scan("blocks".into(), "minecraft:dirt".into(), "world", 8, 289);
    eng.record_empty_chunks(&id_cancelled, "world\t0\t0\n").unwrap();
    let cancel_out = eng
        .finish_scan(&id_cancelled, 12, 0, 0, true, true, false, false)
        .unwrap();
    assert!(cancel_out.contains("Escaneo cancelado"));
    assert!(!cancel_out.contains("Exportado:"));
    assert!(
        !tmp.path()
            .join("exports")
            .join(format!("{id_cancelled}-blocks.json"))
            .exists(),
        "un escaneo cancelado no debe exportarse"
    );
    assert_eq!(
        eng.history.ids(),
        history_before,
        "un escaneo cancelado no debe entrar en historial"
    );
    assert_eq!(
        eng.last_scan.as_ref().unwrap().scan_id,
        last_before,
        "un escaneo cancelado no debe sobrescribir last_scan"
    );
    let pair = eng.history.find_latest_pair().unwrap();
    assert_eq!((pair.0.scan_id.as_str(), pair.1.scan_id.as_str()), (id_lag1.as_str(), id_lag2.as_str()));
    let diff_after_cancel = eng.diff_scans(&id_lag1, "").unwrap();
    assert!(diff_after_cancel.contains(&id_lag2));

    // 4. Reconfigure activando métricas en puerto real -> probar /health -> shutdown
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

// ============================================================================
// 10. Estrés / volumen (100 secciones x 4096 = 409,600 bloques)
// ============================================================================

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

    // 100 secciones de 16x16x16 = 409,600 bloques totales en una grilla 10x10 de chunks (-5..4)
    // En cada sección colocamos 3 targets en posiciones deterministas;
    // en el chunk (0, 0) colocamos además un bloque justo en (2, -62, 3) muy cerca del origen (0, -62, 0)
    for idx in 0..100i32 {
        let cx = (idx % 10) - 5;
        let cz = (idx / 10) - 5;
        let mut buf = vec![1i32; 4096];

        // 3 bloques objetivo por sección
        buf[0] = TARGET_ID; // (cx*16 + 0, -64, cz*16 + 0)
        buf[5 * 256 + 7 * 16 + 9] = TARGET_ID;
        buf[15 * 256 + 15 * 16 + 15] = TARGET_ID;
        expected_total += 3;

        if cx == 0 && cz == 0 {
            // ly = 2 -> y = -62, lz = 3 -> z = 3, lx = 2 -> x = 2
            // distancia a (0.0, -62.0, 0.0) = sqrt(4 + 0 + 9) = sqrt(13) ≈ 3.60555
            // (0, -64, 0) está a distancia sqrt(0 + 4 + 0) = 2.0 -> ¡ese es el más cercano!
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
fn watch_https_and_http_error_webhook_handling() {
    let mut cfg = EngineConfig::default();
    cfg.watch_lag_threshold = 10.0;
    cfg.watch_cooldown_seconds = 0;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();
    let hot = ScanRecord {
        scan_id: "wherr1".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 15,
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 15.0,
            entities: 15,
            ..Default::default()
        }],
        ..Default::default()
    };

    // HTTPS delega a Java mediante línea HTTPS_WEBHOOK
    cfg.watch_webhook_url = "https://hooks.example.test/rustscan".into();
    let out_https = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_https.contains("HTTPS_WEBHOOK\thttps://hooks.example.test/rustscan\t{"));

    // Esquema inválido emite WARN
    cfg.watch_webhook_url = "ftp://invalid/hook".into();
    let out_bad_scheme = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_bad_scheme.contains("WARN\twatch.webhook-url debe comenzar con http:// o https://"));

    // HTTP 500 emite WARN
    let (port_500, handle_500) = spawn_one_shot_http_server("500 Internal Server Error");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_500}/hook");
    let out_500 = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_500.contains("WARN\tWebhook respondió HTTP 500"));
    let _ = handle_500.join().unwrap();

    // Puerto cerrado emite WARN
    let closed = pick_free_port();
    cfg.watch_webhook_url = format!("http://127.0.0.1:{closed}/hook");
    let out_closed = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_closed.contains("WARN\tWebhook falló:"));
}

#[test]
fn webhook_payload_without_hotspot_or_delta() {
    let rec = ScanRecord {
        scan_id: "wh002".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        total: 0,
        chunks_scanned: 1,
        ..Default::default()
    };
    let json = webhook::build_alert_payload("lag_threshold", "sin \"comillas\"", &rec, None, None);
    assert!(json.contains("\"hotspot\":null"));
    assert!(!json.contains("\"deltaScore\""));
    assert!(json.contains(r#""content":"sin \"comillas\"""#));
}

#[test]
fn state_feed_tiles_and_unknown_session_errors() {
    let tmp = TempDir::new("engine-tiles-err");
    let mut eng = EngineState::default();
    eng.init(tmp.path().to_str().unwrap(), "metrics_enabled\tfalse\n");

    // Errores con historial vacío / sesión desconocida
    assert!(eng.record_empty_chunks("no_existe", "world\t0\t0\n").is_err());
    assert!(eng
        .feed_block_section("no_existe", "world", 0, 0, &[], &[1], 0, 0, 0.0, 0.0, 0.0, true, 0)
        .is_err());
    assert!(eng.feed_tiles("no_existe", "CHUNK\tworld\t0\t0\t0\t0\t0\n").is_err());
    assert!(eng.feed_stats("no_existe", "CHUNK\tworld\t0\t0\t1\t0\n").is_err());
    assert!(eng.finish_scan("no_existe", 1, 0, 0, false, false, false, false).is_err());
    assert!(eng.export_scan("", "json").is_err());
    assert!(eng.diff_scans("", "").is_err());
    assert!(eng.diff_scans("id_inexistente", "").is_err());
    assert!(eng.get_clusters("").is_err());
    assert!(eng.get_clusters("id_inexistente").is_err());
    assert!(eng.get_heatmap("", "").is_err());
    assert!(eng.get_heatmap("id_inexistente", "").is_err());

    // Flujo feed_tiles exitoso con coordenadas negativas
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
    let out = eng.finish_scan(&id, 7, 0, 0, false, false, false, false).unwrap();
    assert!(out.contains("2 × §eminecraft:hopper §fen 2 chunks"));
    let nearest = eng.last_scan.as_ref().unwrap().nearest.as_ref().unwrap();
    assert_eq!((nearest.x, nearest.y, nearest.z), (-2, 64, -2));
}

#[test]
fn analysis_heatmap_blocks_entities_and_min_edge_crop() {
    // Grilla 15x15 en -7..=7 con pico en esquina mínima (-7,-7) y max_size=5 -> -7..=-3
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

/// Validador sintáctico JSON (RFC 8259) sin dependencias externas para asegurar
/// que el exportador y los webhooks emitan JSON estrictamente válido.
fn assert_valid_json_structure(s: &str) {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
            {
                self.pos += 1;
            }
        }
        fn parse_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("EOF inesperado".into());
            }
            match self.bytes[self.pos] {
                b'{' => self.parse_object(),
                b'[' => self.parse_array(),
                b'"' => self.parse_string(),
                b't' => self.expect_lit(b"true"),
                b'f' => self.expect_lit(b"false"),
                b'n' => self.expect_lit(b"null"),
                b'-' | b'0'..=b'9' => self.parse_number(),
                c => Err(format!("token inválido '{}' en pos {}", c as char, self.pos)),
            }
        }
        fn expect_lit(&mut self, lit: &[u8]) -> Result<(), String> {
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("literal inválido en pos {}", self.pos))
            }
        }
        fn parse_string(&mut self) -> Result<(), String> {
            self.pos += 1; // '"'
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b'"' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    b'\\' => {
                        self.pos += 1;
                        if self.pos >= self.bytes.len() {
                            return Err("escape truncado".into());
                        }
                        if self.bytes[self.pos] == b'u' {
                            if self.pos + 4 >= self.bytes.len() {
                                return Err("escape \\u truncado".into());
                            }
                            self.pos += 5;
                        } else {
                            self.pos += 1;
                        }
                    }
                    0x00..=0x1F => return Err(format!("char de control sin escapar en pos {}", self.pos)),
                    _ => self.pos += 1,
                }
            }
            Err("string sin cerrar".into())
        }
        fn parse_number(&mut self) -> Result<(), String> {
            if self.bytes[self.pos] == b'-' {
                self.pos += 1;
            }
            let start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == start {
                return Err(format!("número inválido en pos {}", self.pos));
            }
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
                self.pos += 1;
                let fstart = self.pos;
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                if self.pos == fstart {
                    return Err(format!("fracción inválida en pos {}", self.pos));
                }
            }
            Ok(())
        }
        fn parse_array(&mut self) -> Result<(), String> {
            self.pos += 1; // '['
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.parse_value()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    return Err("array sin cerrar".into());
                }
                match self.bytes[self.pos] {
                    b',' => self.pos += 1,
                    b']' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    c => return Err(format!("esperaba ',' o ']', encontré '{}' en pos {}", c as char, self.pos)),
                }
            }
        }
        fn parse_object(&mut self) -> Result<(), String> {
            self.pos += 1; // '{'
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
                    return Err(format!("esperaba clave string en pos {}", self.pos));
                }
                self.parse_string()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                    return Err(format!("esperaba ':' en pos {}", self.pos));
                }
                self.pos += 1;
                self.parse_value()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    return Err("objeto sin cerrar".into());
                }
                match self.bytes[self.pos] {
                    b',' => self.pos += 1,
                    b'}' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    c => return Err(format!("esperaba ',' o '}}', encontré '{}' en pos {}", c as char, self.pos)),
                }
            }
        }
    }

    let mut p = Parser {
        bytes: s.as_bytes(),
        pos: 0,
    };
    p.parse_value()
        .unwrap_or_else(|e| panic!("JSON inválido ({e}): {s}"));
    p.skip_ws();
    assert_eq!(p.pos, p.bytes.len(), "bytes sobrantes tras JSON: {s}");
}

#[test]
fn model_config_rejects_negative_nan_and_non_numeric_weights() {
    let tsv = "\
        entity_weight\t-5.0\n\
        tile_weight\tNaN\n\
        hopper_weight\tinf\n\
        spawner_weight\tno_es_numero\n";
    let cfg = EngineConfig::parse_tsv(tsv);
    assert!((cfg.entity_weight - 0.0).abs() < 1e-9);
    assert!((cfg.tile_weight - 2.0).abs() < 1e-9);
    assert!((cfg.hopper_weight - 5.0).abs() < 1e-9);
    assert!((cfg.spawner_weight - 3.0).abs() < 1e-9);
}

#[test]
fn history_skips_corrupt_tsv_files_gracefully() {
    let tmp = TempDir::new("hist-corrupt");
    fs::write(tmp.path().join("index.tsv"), "bad001\ngood001\nmissing001\n").unwrap();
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
fn metrics_port_conflict_returns_warn_and_rebinds_cleanly() {
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = busy.local_addr().unwrap().port();
    let free_port = pick_free_port();

    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = busy_port;

    let mut rt = MetricsRuntime::default();
    let warn = rt.configure(&cfg).expect("debe avisar conflicto de puerto");
    assert!(warn.starts_with("WARN\t"), "{warn}");

    cfg.metrics_port = free_port;
    let ok = rt.configure(&cfg).expect("debe enlazar en puerto libre");
    assert!(ok.contains("Métricas Prometheus activas"), "{ok}");
    let resp = send_raw_http(
        free_port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
    rt.stop();
    drop(busy);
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

    // Dos escaneos blocks para verificar format_diff_output en modo blocks
    let b1 = eng.begin_scan("blocks".into(), "minecraft:diamond_block".into(), "world", 1, 1);
    let mut ids1 = vec![0i32; 256];
    ids1[0] = 7;
    eng.feed_block_section(&b1, "world", 0, 0, &ids1, &[7], 0, 1, 0.0, 0.0, 0.0, true, 0)
        .unwrap();
    let _ = eng.finish_scan(&b1, 5, 0, 0, false, false, false, false).unwrap();

    let b2 = eng.begin_scan("blocks".into(), "minecraft:diamond_block".into(), "world", 1, 1);
    let mut ids2 = vec![0i32; 256];
    ids2[0] = 7;
    ids2[1] = 7;
    ids2[2] = 7;
    eng.feed_block_section(&b2, "world", 0, 0, &ids2, &[7], 0, 1, 0.0, 0.0, 0.0, true, 0)
        .unwrap();
    let _ = eng.finish_scan(&b2, 5, 0, 0, false, false, false, false).unwrap();

    let bdiff = eng.diff_scans(&b1, &b2).unwrap();
    assert!(bdiff.contains("total: §f1 -> 3 (+2)"), "{bdiff}");
    assert!(bdiff.contains("CLICK_CHUNK\tworld\t0\t0\t"), "{bdiff}");
    assert!(bdiff.contains("(1 -> 3)"), "{bdiff}");
}
