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
fn model_clean_tsv_and_json_escape() {
    assert_eq!(clean_tsv("a\tb\nc\rd"), "a b c d");
    let escaped = json_escape("a\"b\\c\nd\re\tf\x01\x1f");
    assert_eq!(escaped, r#"a\"b\\c\nd\re\tf\u0001\u001f"#);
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
fn model_config_empty_whitespace_and_comments_returns_defaults() {
    let def = EngineConfig::default();
    let cfg_empty = EngineConfig::parse_tsv("");
    let cfg_comments = EngineConfig::parse_tsv("   \n\t\n# comentario\n# metrics_port\t4000\n\n");

    for cfg in [cfg_empty, cfg_comments] {
        assert!((cfg.entity_weight - def.entity_weight).abs() < 1e-9);
        assert!((cfg.tile_weight - def.tile_weight).abs() < 1e-9);
        assert!((cfg.hopper_weight - def.hopper_weight).abs() < 1e-9);
        assert!((cfg.spawner_weight - def.spawner_weight).abs() < 1e-9);
        assert_eq!(cfg.top_chunks, def.top_chunks);
        assert_eq!(cfg.history_max_entries, def.history_max_entries);
        assert_eq!(cfg.history_dir, def.history_dir);
        assert_eq!(cfg.export_dir, def.export_dir);
        assert_eq!(cfg.watch_enabled, def.watch_enabled);
        assert_eq!(cfg.watch_interval_seconds, def.watch_interval_seconds);
        assert_eq!(cfg.watch_radius, def.watch_radius);
        assert!((cfg.watch_lag_threshold - def.watch_lag_threshold).abs() < 1e-9);
        assert!((cfg.watch_delta_threshold - def.watch_delta_threshold).abs() < 1e-9);
        assert_eq!(cfg.watch_cooldown_seconds, def.watch_cooldown_seconds);
        assert_eq!(cfg.watch_webhook_url, def.watch_webhook_url);
        assert_eq!(cfg.metrics_enabled, def.metrics_enabled);
        assert_eq!(cfg.metrics_bind, def.metrics_bind);
        assert_eq!(cfg.metrics_port, def.metrics_port);
        assert_eq!(cfg.metrics_path, def.metrics_path);
    }
}

#[test]
fn model_config_metrics_path_with_slash_without_slash_and_empty() {
    let with_slash = EngineConfig::parse_tsv("metrics_path\t/custom/prom\n");
    assert_eq!(with_slash.metrics_path, "/custom/prom");

    let without_slash = EngineConfig::parse_tsv("metrics_path\tstats/v1\n");
    assert_eq!(without_slash.metrics_path, "/stats/v1");

    let empty = EngineConfig::parse_tsv("metrics_path\t   \n");
    assert_eq!(empty.metrics_path, "/metrics");
}

#[test]
fn model_config_metrics_port_boundaries_overflow_and_invalid() {
    assert_eq!(
        EngineConfig::parse_tsv("metrics_port\t1024\n").metrics_port,
        1024
    );
    assert_eq!(
        EngineConfig::parse_tsv("metrics_port\t65535\n").metrics_port,
        65535
    );
    assert_eq!(
        EngineConfig::parse_tsv("metrics_port\t1023\n").metrics_port,
        1024
    );
    assert_eq!(
        EngineConfig::parse_tsv("metrics_port\t70000\n").metrics_port,
        9125
    );
    assert_eq!(
        EngineConfig::parse_tsv("metrics_port\tnot_a_port\n").metrics_port,
        9125
    );
}

#[test]
fn model_config_history_max_entries_boundaries() {
    assert_eq!(
        EngineConfig::parse_tsv("history_max_entries\t0\n").history_max_entries,
        1
    );
    assert_eq!(
        EngineConfig::parse_tsv("history_max_entries\t1\n").history_max_entries,
        1
    );
    assert_eq!(
        EngineConfig::parse_tsv("history_max_entries\t200\n").history_max_entries,
        200
    );
    assert_eq!(
        EngineConfig::parse_tsv("history_max_entries\t201\n").history_max_entries,
        200
    );
    assert_eq!(
        EngineConfig::parse_tsv("history_max_entries\tinvalido\n").history_max_entries,
        20
    );
}

#[test]
fn model_config_boolean_flags_strict_lowercase_true_only() {
    for raw in ["TRUE", "True", "1", "yes", "false", ""] {
        let tsv = format!("watch_enabled\t{raw}\nmetrics_enabled\t{raw}\n");
        let cfg = EngineConfig::parse_tsv(&tsv);
        assert!(
            !cfg.watch_enabled,
            "watch_enabled no debería activarse con '{raw}'"
        );
        assert!(
            !cfg.metrics_enabled,
            "metrics_enabled no debería activarse con '{raw}'"
        );
    }
    let active = EngineConfig::parse_tsv("watch_enabled\ttrue\nmetrics_enabled\ttrue\n");
    assert!(active.watch_enabled);
    assert!(active.metrics_enabled);
}

#[test]
fn model_json_escape_unicode_multibyte_and_all_control_chars() {
    let input = "áéíóúñ 日本語 🦀🔥 \"\\ \r\n\t \x00\x08\x1f ";
    let escaped = json_escape(input);
    assert_eq!(
        escaped,
        r#"áéíóúñ 日本語 🦀🔥 \"\\ \r\n\t \u0000\u0008\u001f "#
    );
}
