use super::{pick_free_port, spawn_one_shot_http_server};
use crate::metrics::MetricsRuntime;
use crate::model::{ChunkRecord, EngineConfig, ScanRecord};
use crate::watch::WatchEngine;

#[test]
fn watch_alert_types_healthy_and_cooldown_auto_vs_manual() {
    let mut cfg = EngineConfig::default();
    cfg.watch_lag_threshold = 20.0;
    cfg.watch_delta_threshold = 5.0;
    cfg.watch_cooldown_seconds = 60;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();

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
    assert_eq!(
        watch.alerts_fired, 1,
        "el cooldown debió silenciar la alerta automática"
    );

    let (port_thr, handle_thr) = spawn_one_shot_http_server("204 No Content");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_thr}/hook");
    let out_thr = watch.evaluate(&over_threshold, &cfg, &metrics, true);
    assert!(out_thr.contains("Umbral de lag superado"));
    assert_eq!(watch.alerts_fired, 2);
    let raw_thr = handle_thr.join().unwrap();
    assert!(raw_thr.contains("\"alertType\":\"lag_threshold\""));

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

    cfg.watch_webhook_url = "https://hooks.example.test/rustscan".into();
    let out_https = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_https.contains("HTTPS_WEBHOOK\thttps://hooks.example.test/rustscan\t{"));

    cfg.watch_webhook_url = "ftp://invalid/hook".into();
    let out_bad_scheme = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_bad_scheme.contains("WARN\twatch.webhook-url debe comenzar con http:// o https://"));

    let (port_500, handle_500) = spawn_one_shot_http_server("500 Internal Server Error");
    cfg.watch_webhook_url = format!("http://127.0.0.1:{port_500}/hook");
    let out_500 = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_500.contains("WARN\tWebhook respondió HTTP 500"));
    let _ = handle_500.join().unwrap();

    let closed = pick_free_port();
    cfg.watch_webhook_url = format!("http://127.0.0.1:{closed}/hook");
    let out_closed = watch.evaluate(&hot, &cfg, &metrics, true);
    assert!(out_closed.contains("WARN\tWebhook falló:"));
}

#[test]
fn watch_set_enabled_and_format_status_fields() {
    let mut cfg = EngineConfig::default();
    cfg.watch_interval_seconds = 120;
    cfg.watch_radius = 4;
    cfg.watch_lag_threshold = 30.0;
    cfg.watch_delta_threshold = 8.0;
    cfg.watch_cooldown_seconds = 45;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();

    let s_off = watch.format_status(&cfg);
    assert!(s_off.contains("inactivo"));
    assert!(s_off.contains("webhook: no"));
    assert!(s_off.contains("Rondas: §f0 §7· alertas: §f0"));
    assert!(!s_off.contains("último id:"));

    let msg_on = watch.set_enabled(true, &cfg);
    assert!(msg_on.contains("Watch activado"));
    assert!(watch.enabled);

    cfg.watch_webhook_url = "http://127.0.0.1:9999/hook".into();
    let hot = ScanRecord {
        scan_id: "st999999".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 5.0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let _ = watch.evaluate(&hot, &cfg, &metrics, true);

    let s_on = watch.format_status(&cfg);
    assert!(s_on.contains("ACTIVO"));
    assert!(s_on.contains("webhook: sí"));
    assert!(s_on.contains("Rondas: §f1 §7· alertas: §f0"));
    assert!(s_on.contains("último id: §fst999999"));

    let msg_off = watch.set_enabled(false, &cfg);
    assert!(msg_off.contains("Watch desactivado"));
    assert!(!watch.enabled);
}

#[test]
fn watch_cooldown_expires_and_allows_subsequent_auto_alert() {
    let mut cfg = EngineConfig::default();
    cfg.watch_lag_threshold = 10.0;
    cfg.watch_delta_threshold = 50.0;
    cfg.watch_cooldown_seconds = 30;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();
    let rec = ScanRecord {
        scan_id: "cd01".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        chunks: vec![ChunkRecord {
            world: "world".into(),
            x: 0,
            z: 0,
            score: 25.0,
            entities: 25,
            ..Default::default()
        }],
        ..Default::default()
    };

    // Primera alerta automática dispara
    let out1 = watch.evaluate(&rec, &cfg, &metrics, false);
    assert!(out1.contains("ALERT\tworld\t0\t0\t"), "{out1}");
    assert_eq!(watch.alerts_fired, 1);

    // Inmediatamente después queda silenciada por cooldown
    let out2 = watch.evaluate(&rec, &cfg, &metrics, false);
    assert_eq!(out2, "OK\n");
    assert_eq!(watch.alerts_fired, 1);

    // Tras expirar los 30s de cooldown, la siguiente alerta automática vuelve a disparar
    watch.last_alert_at = watch
        .last_alert_at
        .and_then(|t| t.checked_sub(std::time::Duration::from_secs(31)));
    let out3 = watch.evaluate(&rec, &cfg, &metrics, false);
    assert!(out3.contains("ALERT\tworld\t0\t0\t"), "{out3}");
    assert_eq!(watch.alerts_fired, 2);
}

#[test]
fn watch_zero_cooldown_allows_consecutive_auto_alerts() {
    let mut cfg = EngineConfig::default();
    cfg.watch_lag_threshold = 10.0;
    cfg.watch_delta_threshold = 50.0;
    cfg.watch_cooldown_seconds = 0;

    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();
    let rec = ScanRecord {
        scan_id: "zc01".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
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

    let out1 = watch.evaluate(&rec, &cfg, &metrics, false);
    let out2 = watch.evaluate(&rec, &cfg, &metrics, false);
    assert!(out1.contains("ALERT\tworld\t0\t0\t"), "{out1}");
    assert!(out2.contains("ALERT\tworld\t0\t0\t"), "{out2}");
    assert_eq!(watch.alerts_fired, 2);
    assert_eq!(watch.runs_completed, 2);
}

#[test]
fn watch_empty_chunks_manual_vs_auto_output() {
    let cfg = EngineConfig::default();
    let metrics = MetricsRuntime::default();
    let mut watch = WatchEngine::default();

    let empty = ScanRecord {
        scan_id: "emptyw01".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        chunks: vec![],
        ..Default::default()
    };

    let manual = watch.evaluate(&empty, &cfg, &metrics, true);
    assert_eq!(
        manual,
        "OK\nLINE\t§a[RustScan] Watch OK §7(sin actividad, id emptyw01)\n"
    );

    let auto = watch.evaluate(&empty, &cfg, &metrics, false);
    assert_eq!(auto, "OK\n");
    assert_eq!(watch.alerts_fired, 0);
    assert_eq!(watch.runs_completed, 2);
}
