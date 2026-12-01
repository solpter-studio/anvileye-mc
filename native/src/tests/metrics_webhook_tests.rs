use super::{
    assert_valid_json_structure, pick_free_port, send_raw_http, spawn_one_shot_http_server,
};
use crate::metrics::{self, MetricsRuntime};
use crate::model::{ChunkRecord, EngineConfig, ScanRecord};
use crate::webhook;
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[test]
fn metrics_real_http_endpoints_values_and_clean_stop() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/metrics".into();
    cfg.metrics_auth_token = "test-token".into();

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

    let resp_metrics = send_raw_http(
        port,
        "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
    );
    assert!(
        resp_metrics.starts_with("HTTP/1.1 200 OK\r\n"),
        "{resp_metrics}"
    );
    assert!(resp_metrics.contains("anvileye_server_tps 19.25"));
    assert!(resp_metrics.contains("anvileye_server_mspt 11.50"));
    assert!(resp_metrics.contains("anvileye_scans_total{type=\"blocks\"} 1"));
    assert!(resp_metrics.contains("anvileye_last_scan_duration_ms{type=\"blocks\"} 88"));
    assert!(resp_metrics.contains("anvileye_last_scan_chunks{type=\"blocks\"} 25"));
    assert!(resp_metrics.contains("anvileye_watch_runs_total 1"));
    assert!(resp_metrics.contains("anvileye_watch_alerts_total 1"));
    assert!(resp_metrics.contains("anvileye_watch_max_chunk_score{world=\"world\"} 42.50"));
    assert!(resp_metrics.contains("anvileye_watch_total_entities{world=\"world\"} 30"));
    assert!(resp_metrics.contains("anvileye_watch_total_tiles{world=\"world\"} 6"));

    let resp_qs = send_raw_http(
        port,
        "GET /metrics?debug=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_qs.starts_with("HTTP/1.1 200 OK\r\n"));

    let resp_health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
    );
    assert!(
        resp_health.starts_with("HTTP/1.1 200 OK\r\n"),
        "{resp_health}"
    );
    assert!(resp_health.contains("\"status\":\"ok\""));
    assert!(resp_health.contains("\"engine\":\"rust\""));
    assert!(resp_health.contains("\"tps\":19.25"));
    assert!(resp_health.contains("\"mspt\":11.50"));
    assert!(resp_health.contains("\"watchRuns\":1"));
    assert!(resp_health.contains("\"watchAlerts\":1"));

    let resp_404 = send_raw_http(
        port,
        "GET /noexiste HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(
        resp_404.starts_with("HTTP/1.1 404 Not Found\r\n"),
        "{resp_404}"
    );

    let resp_405 = send_raw_http(
        port,
        "POST /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    assert!(
        resp_405.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"),
        "{resp_405}"
    );

    runtime.update_server(f64::NAN, f64::INFINITY);
    let resp_nan = send_raw_http(
        port,
        "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
    );
    assert!(resp_nan.contains("anvileye_server_tps 20.00"));
    assert!(resp_nan.contains("anvileye_server_mspt 0.00"));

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
    cfg.metrics_auth_token = "test-token".into();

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
                    "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n"
                );
                let resp = send_raw_http(port, &req);
                assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
                let (_, body) = resp.split_once("\r\n\r\n").expect("cuerpo HTTP");
                if path == "/metrics" {
                    assert!(body.contains("anvileye_server_tps "), "{body}");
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
    assert_valid_json_structure(&payload);
    assert!(payload.contains("\"alertType\":\"lag_threshold_and_spike\""));
    assert!(payload.contains("\"deltaScore\":7.00"));
    assert!(payload.contains("\"chunkX\":2,\"chunkZ\":-3"));

    let (port_204, handle_204) = spawn_one_shot_http_server("204 No Content");
    let url_204 = format!("http://127.0.0.1:{port_204}/alerts/anvileye?v=1");
    let code_204 = webhook::send_http_post(&url_204, &payload).unwrap();
    assert_eq!(code_204, 204);

    let raw_req = handle_204.join().unwrap();
    let (headers_part, body_part) = raw_req
        .split_once("\r\n\r\n")
        .expect("request HTTP debe tener separador header/body");
    let mut header_lines = headers_part.lines();
    assert_eq!(
        header_lines.next().unwrap(),
        "POST /alerts/anvileye?v=1 HTTP/1.1"
    );
    assert!(headers_part.contains("Content-Type: application/json\r\n"));
    assert!(headers_part.contains(&format!(
        "User-Agent: AnvilEye/{}\r\n",
        env!("CARGO_PKG_VERSION")
    )));
    assert_eq!(body_part, payload);

    let (port_500, handle_500) = spawn_one_shot_http_server("500 Internal Server Error");
    let url_500 = format!("http://127.0.0.1:{port_500}/hook");
    let code_500 = webhook::send_http_post(&url_500, "{}").unwrap();
    assert_eq!(code_500, 500);
    let _ = handle_500.join().unwrap();

    let closed_port = pick_free_port();
    let err = webhook::send_http_post(&format!("http://127.0.0.1:{closed_port}/hook"), "{}");
    assert!(err.is_err(), "enviar a puerto cerrado debe devolver Err");
    assert!(webhook::send_http_post("https://example.com/hook", "{}").is_err());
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
    assert_valid_json_structure(&json);
    assert!(json.contains("\"hotspot\":null"));
    assert!(!json.contains("\"deltaScore\""));
    assert!(json.contains(r#""content":"sin \"comillas\"""#));
}

#[test]
fn metrics_configure_disabled_stops_active_server_and_frees_port() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;

    let mut rt = MetricsRuntime::default();
    assert!(rt.configure(&cfg).is_some());
    assert!(rt.format_status().contains("ACTIVAS"));

    cfg.metrics_enabled = false;
    assert!(rt.configure(&cfg).is_none());
    assert!(rt.format_status().contains("desactivadas"));
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[test]
fn metrics_configure_idempotent_same_config_and_status_toggle() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/custom".into();
    cfg.metrics_auth_token = "test-token".into();

    let mut rt = MetricsRuntime::default();
    assert!(rt.format_status().contains("desactivadas"));

    let first = rt.configure(&cfg).unwrap();
    rt.update_server(18.5, 14.0);
    let second = rt.configure(&cfg).unwrap();
    assert_eq!(first, second);
    assert!(first.contains(&format!("http://127.0.0.1:{port}/custom")));

    let status = rt.format_status();
    assert!(status.contains("ACTIVAS"));
    assert!(status.contains("TPS: §f18.50"));
    assert!(status.contains("MSPT: §f14.00"));

    let resp = send_raw_http(
        port,
        "GET /custom HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(resp.contains("anvileye_server_tps 18.50"));
    rt.stop();
}

#[test]
fn metrics_record_watch_multi_world_and_replaces_gauges_across_rounds() {
    let rt = MetricsRuntime::default();

    let round1 = ScanRecord {
        scan_id: "r1".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into(), "world_nether".into()],
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 40.0, entities: 20, tiles: 5, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 15.0, entities: 10, tiles: 2, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 12.5, entities: 8, tiles: 1, ..Default::default() },
        ],
        ..Default::default()
    };
    rt.record_watch(&round1, true);

    let prom1 = metrics::render_prometheus(&rt.data);
    assert!(prom1.contains("anvileye_watch_max_chunk_score{world=\"world\"} 40.00"));
    assert!(prom1.contains("anvileye_watch_total_entities{world=\"world\"} 30"));
    assert!(prom1.contains("anvileye_watch_total_tiles{world=\"world\"} 7"));
    assert!(prom1.contains("anvileye_watch_max_chunk_score{world=\"world_nether\"} 12.50"));

    // Ronda 2 reemplaza valores de world y world_nether (bajan/suben) y añade world_the_end en 0
    let round2 = ScanRecord {
        scan_id: "r2".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into(), "world_nether".into(), "world_the_end".into()],
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 9.0, entities: 4, tiles: 1, ..Default::default() },
            ChunkRecord { world: "world_nether".into(), x: 0, z: 0, score: 55.0, entities: 35, tiles: 9, ..Default::default() },
        ],
        ..Default::default()
    };
    rt.record_watch(&round2, false);

    let prom2 = metrics::render_prometheus(&rt.data);
    assert!(prom2.contains("anvileye_watch_runs_total 2"));
    assert!(prom2.contains("anvileye_watch_alerts_total 1"));
    assert!(prom2.contains("anvileye_watch_max_chunk_score{world=\"world\"} 9.00"));
    assert!(prom2.contains("anvileye_watch_total_entities{world=\"world\"} 4"));
    assert!(prom2.contains("anvileye_watch_max_chunk_score{world=\"world_nether\"} 55.00"));
    assert!(prom2.contains("anvileye_watch_max_chunk_score{world=\"world_the_end\"} 0.00"));
}

#[test]
fn metrics_watch_evicts_disappeared_world_gauges() {
    let rt = MetricsRuntime::default();
    let r1 = ScanRecord {
        scan_id: "ev1".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into(), "temp_event".into()],
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "temp_event".into(), x: 0, z: 0, score: 45.0, entities: 45, ..Default::default() },
        ],
        ..Default::default()
    };
    rt.record_watch(&r1, true);
    assert!(metrics::render_prometheus(&rt.data).contains("world=\"temp_event\""));

    let r2 = ScanRecord {
        scan_id: "ev2".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 12.0, entities: 12, ..Default::default() },
        ],
        ..Default::default()
    };
    rt.record_watch(&r2, false);
    let prom = metrics::render_prometheus(&rt.data);
    assert!(prom.contains("anvileye_watch_max_chunk_score{world=\"world\"} 12.00"));
    assert!(!prom.contains("temp_event"), "mundo desaparecido no debe quedarse congelado:\n{prom}");
}

#[test]
fn webhook_send_http_post_invalid_port_scheme_and_implicit_root_path() {
    let err_port = webhook::send_http_post("http://127.0.0.1:abc/hook", "{}").unwrap_err();
    assert!(err_port.contains("puerto inválido"), "{err_port}");

    let err_scheme = webhook::send_http_post("127.0.0.1:8080/hook", "{}").unwrap_err();
    assert!(err_scheme.contains("solo http://"), "{err_scheme}");

    let (port, handle) = spawn_one_shot_http_server("200 OK");
    let url_no_slash = format!("http://127.0.0.1:{port}");
    let code = webhook::send_http_post(&url_no_slash, "{\"ok\":true}").unwrap();
    assert_eq!(code, 200);
    let raw = handle.join().unwrap();
    assert!(raw.starts_with("POST / HTTP/1.1\r\n"), "{raw}");
    assert!(raw.ends_with("{\"ok\":true}"), "{raw}");
}

#[test]
fn metrics_render_prometheus_escapes_quotes_backslashes_and_newlines_in_labels() {
    let rt = MetricsRuntime::default();
    rt.record_scan(&ScanRecord {
        scan_id: "esc1".into(),
        scan_type: "lag\"\\type\nx".into(),
        chunks_scanned: 3,
        duration_ms: 12,
        ..Default::default()
    });
    rt.record_watch(
        &ScanRecord {
            scan_id: "esc2".into(),
            scan_type: "lag".into(),
            worlds: vec!["w\"o\\r\nld".into()],
            chunks: vec![ChunkRecord {
                world: "w\"o\\r\nld".into(),
                x: 0,
                z: 0,
                score: 5.0,
                entities: 2,
                tiles: 1,
                ..Default::default()
            }],
            ..Default::default()
        },
        false,
    );

    let out = metrics::render_prometheus(&rt.data);
    assert!(
        out.contains(r#"anvileye_scans_total{type="lag\"\\type\nx"} 1"#),
        "{out}"
    );
    assert!(
        out.contains(r#"anvileye_watch_max_chunk_score{world="w\"o\\r\nld"} 5.00"#),
        "{out}"
    );
}

#[test]
fn web_dashboard_api_endpoints_csv_clusters_diff_and_bearer_token_auth() {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_web_enabled = true;
    cfg.metrics_auth_token = "secret123".into();

    let mut rt = MetricsRuntime::default();
    rt.configure(&cfg);
    rt.update_server(19.8, 12.4);

    let s1 = ScanRecord {
        scan_id: "web00001".into(),
        scan_type: "lag".into(),
        target_label: "lag".into(),
        worlds: vec!["world".into()],
        chunks_scanned: 2,
        total: 10,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 10.0, entities: 10, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 5.0, entities: 5, ..Default::default() },
        ],
        ..Default::default()
    };
    let s2 = ScanRecord {
        scan_id: "web00002".into(),
        scan_type: "lag".into(),
        target_label: "lag".into(),
        worlds: vec!["world".into()],
        chunks_scanned: 2,
        total: 25,
        chunks: vec![
            ChunkRecord { world: "world".into(), x: 0, z: 0, score: 25.0, entities: 25, ..Default::default() },
            ChunkRecord { world: "world".into(), x: 1, z: 0, score: 5.0, entities: 5, ..Default::default() },
        ],
        ..Default::default()
    };
    rt.record_scan(&s1);
    rt.record_scan(&s2);

    // 1) Sin token -> 401 Unauthorized en /api/overview; /health sigue 200 OK
    let unauth = send_raw_http(port, "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(unauth.starts_with("HTTP/1.1 401 Unauthorized"), "{unauth}");
    let health = send_raw_http(port, "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");

    // 2) Con ?token= -> 200 OK en HTML dashboard
    let html = send_raw_http(port, "GET /?token=secret123 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(html.starts_with("HTTP/1.1 200 OK"), "{html}");
    assert!(html.contains("<title>AnvilEye — Dashboard</title>"), "{html}");

    // 3) Con Authorization: Bearer -> /api/overview, /api/history, /api/scan/latest, .csv, /api/clusters/latest, /api/diff
    let auth = "Authorization: Bearer secret123\r\nConnection: close\r\n\r\n";
    for ep in [
        "/api/overview",
        "/api/history",
        "/api/scan/latest",
        "/api/clusters/latest",
        "/api/diff?a=web00001&b=web00002",
    ] {
        let resp = send_raw_http(port, &format!("GET {ep} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"));
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{ep}: {resp}");
        let body = resp.split("\r\n\r\n").nth(1).unwrap();
        assert_valid_json_structure(body);
    }

    let diff_resp = send_raw_http(
        port,
        &format!("GET /api/diff?a=web00001&b=web00002 HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"),
    );
    assert!(diff_resp.contains("\"deltaTotal\":15"), "{diff_resp}");

    let csv_resp = send_raw_http(
        port,
        &format!("GET /api/scan/web00002.csv HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"),
    );
    assert!(csv_resp.starts_with("HTTP/1.1 200 OK"), "{csv_resp}");
    assert!(csv_resp.contains("Content-Disposition: attachment; filename=\"web00002-lag.csv\""));
    assert!(csv_resp.contains("world,chunkX,chunkZ,count,score"));

    // 4) Bug #3: /metrics también exige auth_token
    let metrics_unauth = send_raw_http(
        port,
        "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(metrics_unauth.starts_with("HTTP/1.1 401 Unauthorized"), "{metrics_unauth}");
    assert!(metrics_unauth.contains("WWW-Authenticate: Bearer"), "{metrics_unauth}");
    let metrics_auth = send_raw_http(
        port,
        &format!("GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"),
    );
    assert!(metrics_auth.starts_with("HTTP/1.1 200 OK"), "{metrics_auth}");

    // 5) Bug #4: /api/scan/ vacío -> 404 y /api/diff?a=&b= -> 400 (sin fallback silencioso)
    let empty_scan = send_raw_http(
        port,
        &format!("GET /api/scan/ HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"),
    );
    assert!(empty_scan.starts_with("HTTP/1.1 404 Not Found"), "{empty_scan}");
    let empty_diff = send_raw_http(
        port,
        &format!("GET /api/diff?a=&b= HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}"),
    );
    assert!(empty_diff.starts_with("HTTP/1.1 400 Bad Request"), "{empty_diff}");

    rt.stop();
}

#[test]
fn http_hardening_slowloris_large_cookies_fragmented_tcp_and_url_encoded_token() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Instant;

    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_web_enabled = true;
    cfg.metrics_auth_token = "s3cr+t/tok=1%2".into();

    let mut rt = MetricsRuntime::default();
    rt.configure(&cfg);

    // 1) Bug #1: 2 sockets Slowloris 0-byte abiertos NO deben bloquear /health (<300 ms)
    let _idle1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _idle2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let t0 = Instant::now();
    let health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");
    assert!(
        elapsed_ms < 500,
        "Slowloris bloqueó /health durante {elapsed_ms} ms"
    );

    // 2) Bug #2a: Cookie > 2.5 KiB antes de Authorization: Bearer -> 200 OK
    let big_cookie = "x".repeat(2600);
    let big_req = format!(
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nCookie: session={big_cookie}\r\nAuthorization: Bearer s3cr+t/tok=1%2\r\nConnection: close\r\n\r\n"
    );
    let big_resp = send_raw_http(port, &big_req);
    assert!(big_resp.starts_with("HTTP/1.1 200 OK"), "{big_resp}");

    // 3) Bug #2b: Headers divididos en 2 segmentos TCP -> 200 OK
    let mut split = TcpStream::connect(("127.0.0.1", port)).unwrap();
    split.set_nodelay(true).unwrap();
    split.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    split
        .write_all(b"GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .unwrap();
    split.flush().unwrap();
    thread::sleep(Duration::from_millis(60));
    split
        .write_all(b"Authorization: Bearer s3cr+t/tok=1%2\r\nConnection: close\r\n\r\n")
        .unwrap();
    split.flush().unwrap();
    let mut split_resp = String::new();
    split.read_to_string(&mut split_resp).unwrap();
    assert!(split_resp.starts_with("HTTP/1.1 200 OK"), "{split_resp}");

    // 4) Bug #2c: Headers > 16 KiB -> 431 Request Header Fields Too Large
    let huge_req = format!(
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\n\r\n",
        "A".repeat(17 * 1024)
    );
    let huge_resp = send_raw_http(port, &huge_req);
    assert!(
        huge_resp.starts_with("HTTP/1.1 431 Request Header Fields Too Large"),
        "{huge_resp}"
    );

    // 5) Query token rechazado (se filtra en URL/historial/logs) -> 401
    let enc_resp = send_raw_http(
        port,
        "GET /api/overview?token=s3cr%2Bt%2Ftok%3D1%252 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(enc_resp.starts_with("HTTP/1.1 401"), "{enc_resp}");

    // 6) Ronda 2 #7: Authorization: bearer (minúsculas, RFC 7235) -> 200 OK + headers de seguridad anti-fuga
    let lower_bearer = send_raw_http(
        port,
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: bearer s3cr+t/tok=1%2\r\nConnection: close\r\n\r\n",
    );
    assert!(lower_bearer.starts_with("HTTP/1.1 200 OK"), "{lower_bearer}");
    assert!(lower_bearer.contains("Referrer-Policy: no-referrer"), "{lower_bearer}");
    assert!(lower_bearer.contains("Cache-Control: no-store"), "{lower_bearer}");

    // 6b) Token incorrecto -> 401; línea vacía -> 400
    let wrong_tok = send_raw_http(
        port,
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong-token\r\nConnection: close\r\n\r\n",
    );
    assert!(wrong_tok.starts_with("HTTP/1.1 401"), "{wrong_tok}");
    let empty_req = send_raw_http(port, "\r\n\r\n");
    assert!(empty_req.starts_with("HTTP/1.1 400"), "{empty_req}");

    // 7) Ronda 2 #9a: HEAD /health -> 200 sin body, POST -> 405 con Allow: GET, HEAD
    let head_resp = send_raw_http(
        port,
        "HEAD /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(head_resp.starts_with("HTTP/1.1 200 OK"), "{head_resp}");
    assert_eq!(head_resp.split("\r\n\r\n").nth(1).unwrap_or("x"), "");
    let post_resp = send_raw_http(
        port,
        "POST /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(post_resp.starts_with("HTTP/1.1 405 Method Not Allowed"), "{post_resp}");
    assert!(post_resp.contains("Allow: GET, HEAD\r\n"), "{post_resp}");

    // 8) Ronda 2 #1: Security headers + esc() contra DOM XSS en HTML del dashboard
    let html_resp = send_raw_http(
        port,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer s3cr+t/tok=1%2\r\nConnection: close\r\n\r\n",
    );
    assert!(html_resp.contains("X-Content-Type-Options: nosniff\r\n"), "{html_resp}");
    assert!(html_resp.contains("X-Frame-Options: DENY\r\n"), "{html_resp}");
    assert!(html_resp.contains("Content-Security-Policy:"), "{html_resp}");
    assert!(crate::web::DASHBOARD_JS.contains("function esc(s)"), "debe definir esc() contra DOM XSS");
    assert!(crate::web::DASHBOARD_JS.contains("${esc(c.kind)}"), "c.kind debe escaparse en HTML");
    assert!(crate::web::DASHBOARD_JS.contains("${esc(x.detail)}"), "x.detail debe escaparse en HTML");

    // 9) Ronda 2 #6: petición incompleta (EOF sin \r\n\r\n) -> 400 Bad Request, NO 200 OK
    let mut partial = TcpStream::connect(("127.0.0.1", port)).unwrap();
    partial.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    partial.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n").unwrap();
    partial.shutdown(std::net::Shutdown::Write).unwrap();
    let mut partial_resp = String::new();
    partial.read_to_string(&mut partial_resp).unwrap();
    assert!(partial_resp.starts_with("HTTP/1.1 400 Bad Request"), "{partial_resp}");

    drop(_idle1);
    drop(_idle2);
    rt.stop();
}
