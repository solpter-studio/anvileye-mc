use crate::model::{EngineConfig, ScanRecord};
use crate::web;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Default)]
pub struct MetricsData {
    pub tps: f64,
    pub mspt: f64,
    pub tps_history: Vec<(f64, f64)>,
    pub scans_by_type: BTreeMap<String, u64>,
    pub last_duration_ms: BTreeMap<String, i64>,
    pub last_chunks: BTreeMap<String, i32>,
    pub watch_runs: u64,
    pub watch_alerts: u64,
    pub watch_max_score: BTreeMap<String, f64>,
    pub watch_entities: BTreeMap<String, i64>,
    pub watch_tiles: BTreeMap<String, i64>,
    pub recent_scans: Vec<ScanRecord>,
    pub max_history: usize,
    pub web_enabled: bool,
    pub auth_token: String,
}

/// Servidor HTTP embebido en Rust (std::net::TcpListener, cero dependencias)
/// que expone métricas Prometheus (/metrics) y salud (/health).
pub struct MetricsRuntime {
    pub data: Arc<Mutex<MetricsData>>,
    stop_flag: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
    bound_endpoint: String,
    active_bind: String,
    active_port: u16,
    active_path: String,
}

impl Default for MetricsRuntime {
    fn default() -> Self {
        let data = MetricsData {
            tps: 20.0,
            max_history: 20,
            web_enabled: true,
            ..Default::default()
        };
        Self {
            data: Arc::new(Mutex::new(data)),
            stop_flag: None,
            handle: None,
            bound_endpoint: String::new(),
            active_bind: String::new(),
            active_port: 0,
            active_path: String::new(),
        }
    }
}

impl MetricsRuntime {
    pub fn configure(&mut self, cfg: &EngineConfig) -> Option<String> {
        if let Ok(mut d) = self.data.lock() {
            d.web_enabled = cfg.metrics_web_enabled;
            d.auth_token = cfg.metrics_auth_token.clone();
            d.max_history = cfg.history_max_entries.max(1);
        }
        if !cfg.metrics_enabled {
            self.stop();
            return None;
        }

        if self.handle.is_some()
            && self.active_bind == cfg.metrics_bind
            && self.active_port == cfg.metrics_port
            && self.active_path == cfg.metrics_path
        {
            return Some(format!(
                "Métricas Prometheus activas en {} (motor Rust)",
                self.bound_endpoint
            ));
        }

        self.stop();

        let addr = format!("{}:{}", cfg.metrics_bind, cfg.metrics_port);
        let listener = match TcpListener::bind(&addr) {
            Ok(l) => l,
            Err(e) => {
                return Some(format!(
                    "WARN\tNo se pudo iniciar el servidor de métricas en {addr}: {e}"
                ));
            }
        };
        if listener.set_nonblocking(true).is_err() {
            return Some("WARN\tNo se pudo configurar TcpListener non-blocking".to_string());
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let data_clone = Arc::clone(&self.data);
        let path = cfg.metrics_path.clone();

        let handle = thread::Builder::new()
            .name("RustScan-Metrics".to_string())
            .spawn(move || serve_loop(listener, stop_clone, data_clone, path))
            .ok();

        if let Some(h) = handle {
            self.stop_flag = Some(stop);
            self.handle = Some(h);
            self.active_bind = cfg.metrics_bind.clone();
            self.active_port = cfg.metrics_port;
            self.active_path = cfg.metrics_path.clone();
            self.bound_endpoint = format!(
                "http://{}:{}{}",
                cfg.metrics_bind, cfg.metrics_port, cfg.metrics_path
            );
            Some(format!(
                "Métricas Prometheus activas en {} (motor Rust)",
                self.bound_endpoint
            ))
        } else {
            Some("WARN\tNo se pudo iniciar hilo RustScan-Metrics".to_string())
        }
    }

    pub fn stop(&mut self) {
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.bound_endpoint.clear();
        self.active_bind.clear();
        self.active_port = 0;
        self.active_path.clear();
    }

    pub fn update_server(&self, tps: f64, mspt: f64) {
        if let Ok(mut d) = self.data.lock() {
            let clean_tps = if tps.is_finite() {
                tps.clamp(0.0, 20.0)
            } else {
                20.0
            };
            let clean_mspt = if mspt.is_finite() {
                mspt.max(0.0)
            } else {
                0.0
            };
            d.tps = clean_tps;
            d.mspt = clean_mspt;
            d.tps_history.push((clean_tps, clean_mspt));
            if d.tps_history.len() > 60 {
                let extra = d.tps_history.len() - 60;
                d.tps_history.drain(0..extra);
            }
        }
    }

    pub fn sync_history(&self, records: Vec<ScanRecord>) {
        if let Ok(mut d) = self.data.lock() {
            d.recent_scans = records;
            let cap = d.max_history.max(1);
            if d.recent_scans.len() > cap {
                let extra = d.recent_scans.len() - cap;
                d.recent_scans.drain(0..extra);
            }
        }
    }

    pub fn record_scan(&self, rec: &ScanRecord) {
        if let Ok(mut d) = self.data.lock() {
            *d.scans_by_type.entry(rec.scan_type.clone()).or_insert(0) += 1;
            d.last_duration_ms
                .insert(rec.scan_type.clone(), rec.duration_ms);
            d.last_chunks
                .insert(rec.scan_type.clone(), rec.chunks_scanned);
            d.recent_scans.push(rec.clone());
            let cap = d.max_history.max(1);
            if d.recent_scans.len() > cap {
                let extra = d.recent_scans.len() - cap;
                d.recent_scans.drain(0..extra);
            }
        }
    }

    pub fn record_watch(&self, rec: &ScanRecord, alerted: bool) {
        if let Ok(mut d) = self.data.lock() {
            d.watch_runs += 1;
            if alerted {
                d.watch_alerts += 1;
            }
            let mut max_score: BTreeMap<String, f64> = BTreeMap::new();
            let mut ents: BTreeMap<String, i64> = BTreeMap::new();
            let mut tiles: BTreeMap<String, i64> = BTreeMap::new();
            for w in &rec.worlds {
                max_score.insert(w.clone(), 0.0);
                ents.insert(w.clone(), 0);
                tiles.insert(w.clone(), 0);
            }
            for c in &rec.chunks {
                let e = max_score.entry(c.world.clone()).or_insert(0.0);
                if c.score > *e {
                    *e = c.score;
                }
                *ents.entry(c.world.clone()).or_insert(0) += c.entities;
                *tiles.entry(c.world.clone()).or_insert(0) += c.tiles;
            }
            d.watch_max_score = max_score;
            d.watch_entities = ents;
            d.watch_tiles = tiles;
        }
    }

    pub fn format_status(&self) -> String {
        if self.handle.is_none() {
            return "OK\nLINE\t§b[RustScan] §fMétricas Prometheus: §7desactivadas (activa metrics.enabled en config.yml)\n"
                .to_string();
        }
        let d = self.data.lock().unwrap();
        let total_scans: u64 = d.scans_by_type.values().sum();
        let mut out = String::from("OK\n");
        out.push_str(&format!(
            "LINE\t§b[RustScan] §fMétricas Prometheus: §aACTIVAS §7en §f{} §7(motor Rust)\n",
            self.bound_endpoint
        ));
        if d.web_enabled {
            let auth_note = if d.auth_token.is_empty() {
                "sin token"
            } else {
                "protegido con token"
            };
            out.push_str(&format!(
                "LINE\t§7Panel Web interactivo: §bhttp://{}:{}/ §7({})\n",
                self.active_bind, self.active_port, auth_note
            ));
        }
        out.push_str(&format!(
            "LINE\t§7Escaneos: §f{} §7· watch rondas: §f{} §7· alertas: §f{} §7· TPS: §f{:.2} §7· MSPT: §f{:.2}\n",
            total_scans, d.watch_runs, d.watch_alerts, d.tps, d.mspt
        ));
        out
    }
}

fn serve_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    data: Arc<Mutex<MetricsData>>,
    metrics_path: String,
) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                handle_connection(stream, &data, &metrics_path);
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn handle_connection(mut stream: TcpStream, data: &Arc<Mutex<MetricsData>>, metrics_path: &str) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut buf = [0u8; 2048];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };

    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("");
    let mut pq = raw_path.splitn(2, '?');
    let path = pq.next().unwrap_or(raw_path);
    let query = pq.next().unwrap_or("");

    if method != "GET" {
        write_response(&mut stream, "405 Method Not Allowed", "text/plain", "");
        return;
    }

    if path == metrics_path {
        let body = render_prometheus(data);
        write_response(
            &mut stream,
            "200 OK",
            "text/plain; version=0.0.4; charset=utf-8",
            &body,
        );
        return;
    }
    if path == "/health" {
        let body = render_health(data);
        write_response(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            &body,
        );
        return;
    }

    // Rutas del Panel Web interactivo y su API JSON
    let is_web_route = path == "/"
        || path == "/dashboard"
        || path == "/api/overview"
        || path == "/api/history"
        || path == "/api/diff"
        || path.starts_with("/api/scan/")
        || path.starts_with("/api/clusters/");

    if is_web_route {
        let (web_enabled, auth_token) = {
            let d = data.lock().unwrap();
            (d.web_enabled, d.auth_token.clone())
        };
        if !web_enabled {
            write_response(&mut stream, "404 Not Found", "text/plain", "not found\n");
            return;
        }
        if !auth_token.is_empty() && !is_authorized(&req, query, &auth_token) {
            write_response(
                &mut stream,
                "401 Unauthorized",
                "application/json; charset=utf-8",
                "{\"error\":\"unauthorized\"}",
            );
            return;
        }

        if path == "/" || path == "/dashboard" {
            write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                web::DASHBOARD_HTML,
            );
            return;
        }
        if path == "/api/overview" {
            let body = {
                let d = data.lock().unwrap();
                web::render_overview_json(&d)
            };
            write_response(&mut stream, "200 OK", "application/json; charset=utf-8", &body);
            return;
        }
        if path == "/api/history" {
            let body = {
                let d = data.lock().unwrap();
                web::render_history_json(&d.recent_scans)
            };
            write_response(&mut stream, "200 OK", "application/json; charset=utf-8", &body);
            return;
        }
        if let Some(rest) = path.strip_prefix("/api/scan/") {
            if let Some(id) = rest.strip_suffix(".csv") {
                let csv_opt = {
                    let d = data.lock().unwrap();
                    web::find_scan(&d.recent_scans, id)
                        .map(|r| (r.scan_id.clone(), r.scan_type.clone(), web::render_scan_csv(r)))
                };
                match csv_opt {
                    Some((sid, stype, body)) => {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/csv; charset=utf-8\r\nContent-Disposition: attachment; filename=\"{sid}-{stype}.csv\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    None => write_response(
                        &mut stream,
                        "404 Not Found",
                        "application/json; charset=utf-8",
                        "{\"error\":\"scan not found\"}",
                    ),
                }
                return;
            }
            let json_opt = {
                let d = data.lock().unwrap();
                web::find_scan(&d.recent_scans, rest).map(web::render_scan_json)
            };
            match json_opt {
                Some(body) => {
                    write_response(&mut stream, "200 OK", "application/json; charset=utf-8", &body)
                }
                None => write_response(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    "{\"error\":\"scan not found\"}",
                ),
            }
            return;
        }
        if let Some(id) = path.strip_prefix("/api/clusters/") {
            let json_opt = {
                let d = data.lock().unwrap();
                web::find_scan(&d.recent_scans, id).map(web::render_clusters_json)
            };
            match json_opt {
                Some(body) => {
                    write_response(&mut stream, "200 OK", "application/json; charset=utf-8", &body)
                }
                None => write_response(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    "{\"error\":\"scan not found\"}",
                ),
            }
            return;
        }
        if path == "/api/diff" {
            let id_a = query_param(query, "a").unwrap_or_default();
            let id_b = query_param(query, "b").unwrap_or_default();
            let result = {
                let d = data.lock().unwrap();
                let a = web::find_scan(&d.recent_scans, &id_a);
                let b = web::find_scan(&d.recent_scans, &id_b);
                match (a, b) {
                    (Some(ra), Some(rb)) => web::render_diff_json(ra, rb),
                    _ => Err("escaneo no encontrado".to_string()),
                }
            };
            match result {
                Ok(body) => {
                    write_response(&mut stream, "200 OK", "application/json; charset=utf-8", &body)
                }
                Err(msg) => write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    &format!("{{\"error\":\"{}\"}}", crate::model::json_escape(&msg)),
                ),
            }
            return;
        }
    }

    write_response(&mut stream, "404 Not Found", "text/plain", "not found\n");
}

fn is_authorized(req: &str, query: &str, expected: &str) -> bool {
    if let Some(tok) = query_param(query, "token") {
        if tok == expected {
            return true;
        }
    }
    for line in req.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                if let Some(bearer) = v.trim().strip_prefix("Bearer ") {
                    if bearer.trim() == expected {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

pub fn render_prometheus(data: &Arc<Mutex<MetricsData>>) -> String {
    let d = data.lock().unwrap();
    let mut sb = String::with_capacity(1024);

    sb.push_str("# HELP rustscan_server_tps Paper server 1-minute TPS.\n");
    sb.push_str("# TYPE rustscan_server_tps gauge\n");
    sb.push_str(&format!("rustscan_server_tps {:.2}\n", d.tps));

    sb.push_str("# HELP rustscan_server_mspt Paper average tick time in milliseconds.\n");
    sb.push_str("# TYPE rustscan_server_mspt gauge\n");
    sb.push_str(&format!("rustscan_server_mspt {:.2}\n", d.mspt));

    sb.push_str("# HELP rustscan_scans_total Completed RustScan operations by type.\n");
    sb.push_str("# TYPE rustscan_scans_total counter\n");
    for (k, v) in &d.scans_by_type {
        sb.push_str(&format!(
            "rustscan_scans_total{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP rustscan_last_scan_duration_ms Duration of the last scan by type.\n");
    sb.push_str("# TYPE rustscan_last_scan_duration_ms gauge\n");
    for (k, v) in &d.last_duration_ms {
        sb.push_str(&format!(
            "rustscan_last_scan_duration_ms{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP rustscan_last_scan_chunks Chunks scanned in the last scan by type.\n");
    sb.push_str("# TYPE rustscan_last_scan_chunks gauge\n");
    for (k, v) in &d.last_chunks {
        sb.push_str(&format!(
            "rustscan_last_scan_chunks{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP rustscan_watch_runs_total Total watch monitor runs.\n");
    sb.push_str("# TYPE rustscan_watch_runs_total counter\n");
    sb.push_str(&format!("rustscan_watch_runs_total {}\n", d.watch_runs));

    sb.push_str("# HELP rustscan_watch_alerts_total Total watch monitor alerts fired.\n");
    sb.push_str("# TYPE rustscan_watch_alerts_total counter\n");
    sb.push_str(&format!("rustscan_watch_alerts_total {}\n", d.watch_alerts));

    if !d.watch_max_score.is_empty() {
        sb.push_str("# HELP rustscan_watch_max_chunk_score Highest chunk lag score observed by watch per world.\n");
        sb.push_str("# TYPE rustscan_watch_max_chunk_score gauge\n");
        for (k, v) in &d.watch_max_score {
            sb.push_str(&format!(
                "rustscan_watch_max_chunk_score{{world=\"{}\"}} {:.2}\n",
                prom_label(k),
                v
            ));
        }
    }

    if !d.watch_entities.is_empty() {
        sb.push_str("# HELP rustscan_watch_total_entities Total entities observed by watch per world.\n");
        sb.push_str("# TYPE rustscan_watch_total_entities gauge\n");
        for (k, v) in &d.watch_entities {
            sb.push_str(&format!(
                "rustscan_watch_total_entities{{world=\"{}\"}} {}\n",
                prom_label(k),
                v
            ));
        }
    }

    if !d.watch_tiles.is_empty() {
        sb.push_str("# HELP rustscan_watch_total_tiles Total tile entities observed by watch per world.\n");
        sb.push_str("# TYPE rustscan_watch_total_tiles gauge\n");
        for (k, v) in &d.watch_tiles {
            sb.push_str(&format!(
                "rustscan_watch_total_tiles{{world=\"{}\"}} {}\n",
                prom_label(k),
                v
            ));
        }
    }

    sb
}

pub fn render_health(data: &Arc<Mutex<MetricsData>>) -> String {
    let d = data.lock().unwrap();
    format!(
        "{{\"status\":\"ok\",\"engine\":\"rust\",\"version\":\"{}\",\"tps\":{:.2},\"mspt\":{:.2},\"watchRuns\":{},\"watchAlerts\":{}}}",
        env!("CARGO_PKG_VERSION"),
        d.tps,
        d.mspt,
        d.watch_runs,
        d.watch_alerts
    )
}

fn prom_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}
