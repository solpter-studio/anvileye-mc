use crate::model::{clean_tsv, json_escape, EngineConfig};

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
fn model_clean_tsv_and_json_escape_all_control_chars_and_unicode() {
    assert_eq!(clean_tsv("a\tb\nc\rd"), "a b c d");

    let unicode = "áéíóúñ 日本語 🦀🔥 \"\\ \r\n\t";
    assert_eq!(json_escape(unicode), r#"áéíóúñ 日本語 🦀🔥 \"\\ \r\n\t"#);

    // Verifica explícitamente todos los caracteres de control ASCII 0x00..=0x1F
    for byte in 0x00u8..=0x1Fu8 {
        let s = (byte as char).to_string();
        let escaped = json_escape(&s);
        let expected = match byte {
            b'\n' => "\\n".to_string(),
            b'\r' => "\\r".to_string(),
            b'\t' => "\\t".to_string(),
            b => format!("\\u{b:04x}"),
        };
        assert_eq!(escaped, expected, "fallo en control byte 0x{byte:02x}");
    }
}

#[test]
fn model_config_rejects_negative_nan_and_non_numeric_weights() {
    let tsv = "\
        entity_weight\t-5.0\n\
        tile_weight\tNaN\n\
        hopper_weight\tinf\n\
        spawner_weight\tno_es_numero\n\
        watch_lag_threshold\tNaN\n\
        watch_delta_threshold\tinf\n";
    let cfg = EngineConfig::parse_tsv(tsv);
    assert!((cfg.entity_weight - 0.0).abs() < 1e-9);
    assert!((cfg.tile_weight - 2.0).abs() < 1e-9);
    assert!((cfg.hopper_weight - 5.0).abs() < 1e-9);
    assert!((cfg.spawner_weight - 3.0).abs() < 1e-9);
    assert!((cfg.watch_lag_threshold - 50.0).abs() < 1e-9);
    assert!((cfg.watch_delta_threshold - 15.0).abs() < 1e-9);
}

#[test]
fn model_config_empty_and_unknown_lines_return_defaults() {
    let def = EngineConfig::default();
    for input in ["", "   \n\t\nclave_desconocida\t4000\n\n"] {
        let cfg = EngineConfig::parse_tsv(input);
        assert!((cfg.entity_weight - def.entity_weight).abs() < 1e-9);
        assert_eq!(cfg.top_chunks, def.top_chunks);
        assert_eq!(cfg.history_max_entries, def.history_max_entries);
        assert_eq!(cfg.watch_enabled, def.watch_enabled);
        assert_eq!(cfg.metrics_enabled, def.metrics_enabled);
        assert_eq!(cfg.metrics_port, def.metrics_port);
        assert_eq!(cfg.metrics_path, def.metrics_path);
    }
}

#[test]
fn model_config_port_path_history_and_boolean_boundaries() {
    // metrics_path
    assert_eq!(EngineConfig::parse_tsv("metrics_path\t/custom/prom\n").metrics_path, "/custom/prom");
    assert_eq!(EngineConfig::parse_tsv("metrics_path\tstats/v1\n").metrics_path, "/stats/v1");
    assert_eq!(EngineConfig::parse_tsv("metrics_path\t   \n").metrics_path, "/metrics");

    // metrics_port boundaries + u16 overflow + invalid
    assert_eq!(EngineConfig::parse_tsv("metrics_port\t1023\n").metrics_port, 1024);
    assert_eq!(EngineConfig::parse_tsv("metrics_port\t1024\n").metrics_port, 1024);
    assert_eq!(EngineConfig::parse_tsv("metrics_port\t65535\n").metrics_port, 65535);
    assert_eq!(EngineConfig::parse_tsv("metrics_port\t70000\n").metrics_port, 9125);
    assert_eq!(EngineConfig::parse_tsv("metrics_port\tnot_a_port\n").metrics_port, 9125);

    // history_max_entries boundaries
    assert_eq!(EngineConfig::parse_tsv("history_max_entries\t0\n").history_max_entries, 1);
    assert_eq!(EngineConfig::parse_tsv("history_max_entries\t1\n").history_max_entries, 1);
    assert_eq!(EngineConfig::parse_tsv("history_max_entries\t200\n").history_max_entries, 200);
    assert_eq!(EngineConfig::parse_tsv("history_max_entries\t201\n").history_max_entries, 200);
    assert_eq!(EngineConfig::parse_tsv("history_max_entries\tbad\n").history_max_entries, 20);

    // boolean flags: solo "true" exacto activa
    for raw in ["TRUE", "True", "1", "yes", "false", ""] {
        let cfg = EngineConfig::parse_tsv(&format!("watch_enabled\t{raw}\nmetrics_enabled\t{raw}\n"));
        assert!(!cfg.watch_enabled, "watch_enabled no debe aceptar '{raw}'");
        assert!(!cfg.metrics_enabled, "metrics_enabled no debe aceptar '{raw}'");
    }
    let active = EngineConfig::parse_tsv("watch_enabled\ttrue\nmetrics_enabled\ttrue\n");
    assert!(active.watch_enabled && active.metrics_enabled);
}
