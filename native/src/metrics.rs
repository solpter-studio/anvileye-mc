use crate::model::{finite_or_zero, EngineConfig, ScanRecord};
use crate::web;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_CONCURRENT_HTTP: usize = 16;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const HTTP_READ_DEADLINE: Duration = Duration::from_secs(2);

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

fn lock_data(m: &Mutex<MetricsData>) -> std::sync::MutexGuard<'_, MetricsData> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

        let host_fmt = if cfg.metrics_bind.contains(':') && !cfg.metrics_bind.starts_with('[') {
            format!("[{}]", cfg.metrics_bind)
        } else {
            cfg.metrics_bind.clone()
        };
        let addr = format!("{host_fmt}:{}", cfg.metrics_port);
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
                "http://{host_fmt}:{}{}",
                cfg.metrics_port, cfg.metrics_path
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
        let mut d = lock_data(&self.data);
        d.recent_scans = records;
        let cap = d.max_history.max(1);
        if d.recent_scans.len() > cap {
            let extra = d.recent_scans.len() - cap;
            d.recent_scans.drain(0..extra);
        }
        if d.scans_by_type.is_empty() {
            let mut counts: BTreeMap<String, u64> = BTreeMap::new();
            let mut last_dur: BTreeMap<String, i64> = BTreeMap::new();
            let mut last_ch: BTreeMap<String, i32> = BTreeMap::new();
            for r in &d.recent_scans {
                *counts.entry(r.scan_type.clone()).or_insert(0) += 1;
                last_dur.insert(r.scan_type.clone(), r.duration_ms);
                last_ch.insert(r.scan_type.clone(), r.chunks_scanned);
            }
            d.scans_by_type = counts;
            d.last_duration_ms = last_dur;
            d.last_chunks = last_ch;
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
        let d = lock_data(&self.data);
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

struct SlotGuard(Arc<AtomicUsize>);

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_slot(in_flight: &Arc<AtomicUsize>) -> Option<SlotGuard> {
    let mut cur = in_flight.load(Ordering::Relaxed);
    loop {
        if cur >= MAX_CONCURRENT_HTTP {
            return None;
        }
        match in_flight.compare_exchange_weak(
            cur,
            cur + 1,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return Some(SlotGuard(Arc::clone(in_flight))),
            Err(actual) => cur = actual,
        }
    }
}

fn serve_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    data: Arc<Mutex<MetricsData>>,
    metrics_path: String,
) {
    let in_flight = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let Some(guard) = try_acquire_slot(&in_flight) else {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                    write_response(
                        &mut stream,
                        "503 Service Unavailable",
                        "text/plain",
                        "busy\n",
                    );
                    continue;
                };
                let data_c = Arc::clone(&data);
                let path_c = metrics_path.clone();
                let _ = thread::Builder::new()
                    .name("RustScan-Http".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_connection(stream, &data_c, &path_c);
                    });
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

enum ReadHeaderOutcome {
    Complete(Vec<u8>),
    TooLarge,
    TimedOut,
    Incomplete,
    Closed,
}

fn read_http_headers(stream: &mut TcpStream) -> ReadHeaderOutcome {
    let deadline = Instant::now() + HTTP_READ_DEADLINE;
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    loop {
        let now = Instant::now();
        if now >= deadline {
            return if buf.is_empty() {
                ReadHeaderOutcome::Closed
            } else {
                ReadHeaderOutcome::TimedOut
            };
        }
        let rem = deadline.saturating_duration_since(now).max(Duration::from_millis(10));
        let _ = stream.set_read_timeout(Some(rem));

        match stream.read(&mut chunk) {
            Ok(0) => {
                return if buf.is_empty() {
                    ReadHeaderOutcome::Closed
                } else {
                    ReadHeaderOutcome::Incomplete
                };
            }
            Ok(n) => {
                if buf.len() + n > MAX_HEADER_BYTES {
                    return ReadHeaderOutcome::TooLarge;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n")
                    || buf.windows(2).any(|w| w == b"\n\n")
                {
                    return ReadHeaderOutcome::Complete(buf);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return if buf.is_empty() {
                    ReadHeaderOutcome::Closed
                } else {
                    ReadHeaderOutcome::TimedOut
                };
            }
        }
    }
}

fn handle_connection(mut stream: TcpStream, data: &Arc<Mutex<MetricsData>>, metrics_path: &str) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let raw = match read_http_headers(&mut stream) {
        ReadHeaderOutcome::Complete(b) => b,
        ReadHeaderOutcome::TooLarge => {
            write_response_ext(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain",
                "",
                "headers too large\n",
                false,
            );
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
            let mut drain = [0u8; 2048];
            for _ in 0..8 {
                match stream.read(&mut drain) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            return;
        }
        ReadHeaderOutcome::TimedOut => {
            write_response(
                &mut stream,
                "408 Request Timeout",
                "text/plain",
                "request timeout\n",
            );
            return;
        }
        ReadHeaderOutcome::Incomplete => {
            write_response(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                "incomplete request\n",
            );
            return;
        }
        ReadHeaderOutcome::Closed => return,
    };

    let req = String::from_utf8_lossy(&raw);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("");
    let mut pq = raw_path.splitn(2, '?');
    let path = pq.next().unwrap_or(raw_path);
    let query = pq.next().unwrap_or("");

    let is_head = method == "HEAD";
    if method != "GET" && !is_head {
        write_response_ext(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            "Allow: GET, HEAD\r\n",
            "",
            false,
        );
        return;
    }

    if path == "/health" {
        let body = render_health(data);
        write_response_ext(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            "",
            &body,
            is_head,
        );
        return;
    }

    if path == metrics_path {
        let auth_token = { lock_data(data).auth_token.clone() };
        if !auth_token.is_empty() && !is_authorized(&req, query, &auth_token) {
            write_unauthorized(&mut stream, is_head);
            return;
        }
        let body = render_prometheus(data);
        write_response_ext(
            &mut stream,
            "200 OK",
            "text/plain; version=0.0.4; charset=utf-8",
            "",
            &body,
            is_head,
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
            let d = lock_data(data);
            (d.web_enabled, d.auth_token.clone())
        };
        if !web_enabled {
            write_response_ext(&mut stream, "404 Not Found", "text/plain", "", "not found\n", is_head);
            return;
        }
        if !auth_token.is_empty() && !is_authorized(&req, query, &auth_token) {
            write_unauthorized(&mut stream, is_head);
            return;
        }

        if path == "/" || path == "/dashboard" {
            write_response_ext(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                "X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'\r\n",
                web::DASHBOARD_HTML,
                is_head,
            );
            return;
        }
        if path == "/api/overview" {
            let body = {
                let d = lock_data(data);
                web::render_overview_json(&d)
            };
            write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", "", &body, is_head);
            return;
        }
        if path == "/api/history" {
            let body = {
                let d = lock_data(data);
                web::render_history_json(&d.recent_scans)
            };
            write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", "", &body, is_head);
            return;
        }
        if let Some(rest) = path.strip_prefix("/api/scan/") {
            if rest.is_empty() {
                write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    "",
                    "{\"error\":\"scan not found\"}",
                    is_head,
                );
                return;
            }
            if let Some(id) = rest.strip_suffix(".csv") {
                let csv_opt = {
                    let d = lock_data(data);
                    web::find_scan(&d.recent_scans, id)
                        .map(|r| (r.scan_id.clone(), r.scan_type.clone(), web::render_scan_csv(r)))
                };
                match csv_opt {
                    Some((sid, stype, body)) => {
                        let safe_sid: String = sid
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                            .collect();
                        let safe_type: String = stype
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                            .collect();
                        let extra = format!(
                            "Content-Disposition: attachment; filename=\"{}-{}.csv\"\r\n",
                            if safe_sid.is_empty() { "scan" } else { &safe_sid },
                            if safe_type.is_empty() { "data" } else { &safe_type }
                        );
                        write_response_ext(
                            &mut stream,
                            "200 OK",
                            "text/csv; charset=utf-8",
                            &extra,
                            &body,
                            is_head,
                        );
                    }
                    None => write_response_ext(
                        &mut stream,
                        "404 Not Found",
                        "application/json; charset=utf-8",
                        "",
                        "{\"error\":\"scan not found\"}",
                        is_head,
                    ),
                }
                return;
            }
            let json_opt = {
                let d = lock_data(data);
                web::find_scan(&d.recent_scans, rest).map(web::render_scan_json)
            };
            match json_opt {
                Some(body) => {
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", "", &body, is_head)
                }
                None => write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    "",
                    "{\"error\":\"scan not found\"}",
                    is_head,
                ),
            }
            return;
        }
        if let Some(id) = path.strip_prefix("/api/clusters/") {
            let json_opt = {
                let d = lock_data(data);
                web::find_scan(&d.recent_scans, id).map(web::render_clusters_json)
            };
            match json_opt {
                Some(body) => {
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", "", &body, is_head)
                }
                None => write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    "",
                    "{\"error\":\"scan not found\"}",
                    is_head,
                ),
            }
            return;
        }
        if path == "/api/diff" {
            let id_a = query_param(query, "a").unwrap_or_default();
            let id_b = query_param(query, "b").unwrap_or_default();
            if id_a.trim().is_empty() || id_b.trim().is_empty() {
                write_response_ext(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    "",
                    "{\"error\":\"parámetros 'a' y 'b' requeridos\"}",
                    is_head,
                );
                return;
            }
            let result = {
                let d = lock_data(data);
                let a = web::find_scan(&d.recent_scans, &id_a);
                let b = web::find_scan(&d.recent_scans, &id_b);
                match (a, b) {
                    (Some(ra), Some(rb)) => web::render_diff_json(ra, rb),
                    _ => Err("escaneo no encontrado".to_string()),
                }
            };
            match result {
                Ok(body) => {
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", "", &body, is_head)
                }
                Err(msg) => write_response_ext(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    "",
                    &format!("{{\"error\":\"{}\"}}", crate::model::json_escape(&msg)),
                    is_head,
                ),
            }
            return;
        }
    }

    write_response_ext(&mut stream, "404 Not Found", "text/plain", "", "not found\n", is_head);
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_authorized(req: &str, query: &str, expected: &str) -> bool {
    let exp = expected.as_bytes();
    if let Some(tok) = query_param(query, "token") {
        let decoded = percent_decode(&tok);
        if ct_eq(decoded.as_bytes(), exp) {
            return true;
        }
    }
    for line in req.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                if let Some((scheme, token)) = v.trim().split_once(|c: char| c.is_ascii_whitespace()) {
                    if scheme.eq_ignore_ascii_case("bearer") && ct_eq(token.trim().as_bytes(), exp) {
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

fn write_unauthorized(stream: &mut TcpStream, head_only: bool) {
    let body = "{\"error\":\"unauthorized\"}";
    write_response_ext(
        stream,
        "401 Unauthorized",
        "application/json; charset=utf-8",
        "WWW-Authenticate: Bearer\r\n",
        body,
        head_only,
    );
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    write_response_ext(stream, status, content_type, "", body, false);
}

fn write_response_ext(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &str,
    body: &str,
    head_only: bool,
) {
    let out_body = if head_only { "" } else { body };
    let resp = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out_body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

pub fn render_prometheus(data: &Arc<Mutex<MetricsData>>) -> String {
    let d = lock_data(data);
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
                finite_or_zero(*v)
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
    let d = lock_data(data);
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
