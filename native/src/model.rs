use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct ChunkRecord {
    pub world: String,
    pub x: i32,
    pub z: i32,
    pub count: i64,
    pub score: f64,
    pub entities: i64,
    pub tiles: i64,
    pub hoppers: i64,
    pub spawners: i64,
}

#[derive(Clone, Debug)]
pub struct NearestBlock {
    pub world: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub distance: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ScanRecord {
    pub scan_id: String,
    pub scan_type: String,
    pub target_label: String,
    pub timestamp_ms: u64,
    pub worlds: Vec<String>,
    pub radius: i32,
    pub chunks_scanned: i32,
    pub chunks_skipped: i32,
    pub palette_skipped: i32,
    pub empty_sections_skipped: i64,
    pub duration_ms: i64,
    pub total: i64,
    pub nearest: Option<NearestBlock>,
    pub entity_totals: BTreeMap<String, i64>,
    pub tile_totals: BTreeMap<String, i64>,
    pub chunks: Vec<ChunkRecord>,
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub entity_weight: f64,
    pub tile_weight: f64,
    pub hopper_weight: f64,
    pub spawner_weight: f64,
    pub top_chunks: usize,
    pub history_max_entries: usize,
    pub history_dir: String,
    pub export_dir: String,
    pub watch_enabled: bool,
    pub watch_interval_seconds: i32,
    pub watch_radius: i32,
    pub watch_lag_threshold: f64,
    pub watch_delta_threshold: f64,
    pub watch_cooldown_seconds: i64,
    pub watch_webhook_url: String,
    pub metrics_enabled: bool,
    pub metrics_bind: String,
    pub metrics_port: u16,
    pub metrics_path: String,
    pub offline_threads: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            entity_weight: 1.0,
            tile_weight: 2.0,
            hopper_weight: 5.0,
            spawner_weight: 3.0,
            top_chunks: 10,
            history_max_entries: 20,
            history_dir: "history".to_string(),
            export_dir: "exports".to_string(),
            watch_enabled: false,
            watch_interval_seconds: 300,
            watch_radius: 6,
            watch_lag_threshold: 50.0,
            watch_delta_threshold: 15.0,
            watch_cooldown_seconds: 60,
            watch_webhook_url: String::new(),
            metrics_enabled: false,
            metrics_bind: "127.0.0.1".to_string(),
            metrics_port: 9125,
            metrics_path: "/metrics".to_string(),
            offline_threads: 4,
        }
    }
}

impl EngineConfig {
    pub fn parse_tsv(tsv: &str) -> Self {
        let mut cfg = Self::default();
        for line in tsv.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.splitn(2, '\t');
            let key = match parts.next() {
                Some(k) => k,
                None => continue,
            };
            let val = parts.next().unwrap_or("").trim();
            match key {
                "entity_weight" => cfg.entity_weight = parse_non_neg(val, cfg.entity_weight),
                "tile_weight" => cfg.tile_weight = parse_non_neg(val, cfg.tile_weight),
                "hopper_weight" => cfg.hopper_weight = parse_non_neg(val, cfg.hopper_weight),
                "spawner_weight" => cfg.spawner_weight = parse_non_neg(val, cfg.spawner_weight),
                "top_chunks" => {
                    cfg.top_chunks = val.parse::<usize>().unwrap_or(cfg.top_chunks).max(1)
                }
                "history_max_entries" => {
                    cfg.history_max_entries = val
                        .parse::<usize>()
                        .unwrap_or(cfg.history_max_entries)
                        .clamp(1, 200)
                }
                "history_dir" if !val.is_empty() => cfg.history_dir = val.to_string(),
                "export_dir" if !val.is_empty() => cfg.export_dir = val.to_string(),
                "watch_enabled" => cfg.watch_enabled = val == "true",
                "watch_interval_seconds" => {
                    cfg.watch_interval_seconds = val
                        .parse::<i32>()
                        .unwrap_or(cfg.watch_interval_seconds)
                        .max(5)
                }
                "watch_radius" => {
                    cfg.watch_radius = val.parse::<i32>().unwrap_or(cfg.watch_radius).max(0)
                }
                "watch_lag_threshold" => {
                    cfg.watch_lag_threshold = parse_min_finite(val, cfg.watch_lag_threshold, 0.1)
                }
                "watch_delta_threshold" => {
                    cfg.watch_delta_threshold =
                        parse_min_finite(val, cfg.watch_delta_threshold, 0.1)
                }
                "watch_cooldown_seconds" => {
                    cfg.watch_cooldown_seconds =
                        val.parse::<i64>().unwrap_or(cfg.watch_cooldown_seconds).max(0)
                }
                "watch_webhook_url" => cfg.watch_webhook_url = val.to_string(),
                "metrics_enabled" => cfg.metrics_enabled = val == "true",
                "metrics_bind" if !val.is_empty() => cfg.metrics_bind = val.to_string(),
                "metrics_port" => {
                    cfg.metrics_port = val
                        .parse::<u16>()
                        .unwrap_or(cfg.metrics_port)
                        .clamp(1024, 65535)
                }
                "metrics_path" if !val.is_empty() => {
                    cfg.metrics_path = if val.starts_with('/') {
                        val.to_string()
                    } else {
                        format!("/{val}")
                    };
                }
                "offline_threads" => {
                    cfg.offline_threads = val
                        .parse::<usize>()
                        .unwrap_or(cfg.offline_threads)
                        .clamp(1, 32);
                }
                _ => {}
            }
        }
        cfg
    }
}

pub fn clean_tsv(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

fn parse_non_neg(val: &str, default: f64) -> f64 {
    parse_min_finite(val, default, 0.0)
}

fn parse_min_finite(val: &str, default: f64, min: f64) -> f64 {
    match val.parse::<f64>() {
        Ok(v) if v.is_finite() => v.max(min),
        _ => default,
    }
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
