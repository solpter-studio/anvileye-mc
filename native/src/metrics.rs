use crate::model::{finite_or_zero, now_millis, EngineConfig, ScanRecord};
use crate::web;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Últimas muestras lock-free de TPS/MSPT escritas desde el hilo principal de Paper
/// para que `updateServerMetrics` nunca bloquee esperando ningún mutex.
static LIVE_TPS_BITS: AtomicU64 = AtomicU64::new(0x4034_0000_0000_0000); // 20.0f64
static LIVE_MSPT_BITS: AtomicU64 = AtomicU64::new(0);
static LIVE_SAMPLE_SET: AtomicBool = AtomicBool::new(false);

pub fn store_live_server_sample(tps: f64, mspt: f64) {
    let t = if tps.is_finite() {
        tps.clamp(0.0, 20.0)
    } else {
        0.0
    };
    let m = if mspt.is_finite() {
        mspt.max(0.0)
    } else {
        0.0
    };
    LIVE_TPS_BITS.store(t.to_bits(), Ordering::Relaxed);
    LIVE_MSPT_BITS.store(m.to_bits(), Ordering::Relaxed);
    LIVE_SAMPLE_SET.store(true, Ordering::Release);
}
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_CONCURRENT_HTTP: usize = 16;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const HTTP_READ_DEADLINE: Duration = Duration::from_secs(2);
const AUTH_MAX_FAILURES: u32 = 20;
const AUTH_WINDOW_MS: u64 = 60_000;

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
    pub allowed_host: String,
    pub auth_failures: HashMap<String, (u32, u64)>,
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
        {
            let mut d = lock_data(&self.data);
            d.web_enabled = cfg.metrics_web_enabled;
            d.auth_token = cfg.metrics_auth_token.clone();
            d.allowed_host = cfg.metrics_bind.clone();
            d.max_history = cfg.history_max_entries.max(1);
            while d.recent_scans.len() > d.max_history {
                d.recent_scans.remove(0);
            }
        }
        if !cfg.metrics_enabled {
            self.stop();
            return None;
        }

        let host_fmt = if cfg.metrics_bind.contains(':') && !cfg.metrics_bind.starts_with('[') {
            format!("[{}]", cfg.metrics_bind)
        } else {
            cfg.metrics_bind.clone()
        };

        if self.handle.is_some()
            && self.active_bind == host_fmt
            && self.active_port == cfg.metrics_port
            && self.active_path == cfg.metrics_path
        {
            return Some(format!(
                "Métricas Prometheus activas en {} (motor Rust)",
                self.bound_endpoint
            ));
        }

        self.stop();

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
            .name("AnvilEye-Metrics".to_string())
            .spawn(move || serve_loop(listener, stop_clone, data_clone, path))
            .ok();

        if let Some(h) = handle {
            self.stop_flag = Some(stop);
            self.handle = Some(h);
            self.active_bind = host_fmt.clone();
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
            Some("WARN\tNo se pudo iniciar hilo AnvilEye-Metrics".to_string())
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
        let mut d = lock_data(&self.data);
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
        let mut d = lock_data(&self.data);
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

    pub fn record_watch(&self, rec: &ScanRecord, alerted: bool) {
        let mut d = lock_data(&self.data);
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

    pub fn format_status(&self) -> String {
        if self.handle.is_none() {
            return "OK\nLINE\t§b[AnvilEye] §fMétricas Prometheus: §7desactivadas (activa metrics.enabled en config.yml)\n"
                .to_string();
        }
        let d = lock_data(&self.data);
        let total_scans: u64 = d.scans_by_type.values().sum();
        let mut out = String::from("OK\n");
        out.push_str(&format!(
            "LINE\t§b[AnvilEye] §fMétricas Prometheus: §aACTIVAS §7en §f{} §7(motor Rust)\n",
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
                    .name("AnvilEye-Http".to_string())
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
                let prev_len = buf.len();
                let take = n.min(MAX_HEADER_BYTES.saturating_sub(prev_len));
                buf.extend_from_slice(&chunk[..take]);
                let start = prev_len.saturating_sub(3);
                if buf[start..].windows(4).any(|w| w == b"\r\n\r\n") {
                    return ReadHeaderOutcome::Complete(buf);
                }
                // Aceptar LF-only permite desincronización con proxies (request smuggling).
                if buf[start..].windows(2).any(|w| w == b"\n\n") {
                    return ReadHeaderOutcome::Incomplete;
                }
                if prev_len + n > MAX_HEADER_BYTES {
                    return ReadHeaderOutcome::TooLarge;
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
    if method.is_empty() || raw_path.is_empty() {
        write_response(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            "bad request\n",
        );
        return;
    }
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

    // Host allowlist: mitiga DNS rebinding (un dominio atacante que re-resuelve a 127.0.0.1).
    let peer_ip = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    let allowed_host = { lock_data(data).allowed_host.clone() };
    if !host_allowed(&req, &allowed_host) {
        write_response_ext(
            &mut stream,
            "421 Misdirected Request",
            "text/plain",
            SEC_HEADERS_API,
            "misdirected request\n",
            false,
        );
        return;
    }

    // JS estático del dashboard (público, sin datos) para permitir CSP strict `script-src 'self'`.
    if path == "/dashboard.js" {
        let web_enabled = lock_data(data).web_enabled;
        if !web_enabled {
            write_response_ext(&mut stream, "404 Not Found", "text/plain", "", "not found\n", is_head);
            return;
        }
        write_response_ext(
            &mut stream,
            "200 OK",
            "application/javascript; charset=utf-8",
            SEC_HEADERS_API,
            web::DASHBOARD_JS,
            is_head,
        );
        return;
    }

    if path == "/health" {
        let auth_token = { lock_data(data).auth_token.clone() };
        let minimal = || {
            format!(
                "{{\"status\":\"ok\",\"engine\":\"rust\",\"version\":\"{}\"}}",
                env!("CARGO_PKG_VERSION")
            )
        };
        let body = if auth_token.is_empty() {
            // Sin token configurado, /health solo expone estado mínimo no sensible.
            minimal()
        } else if is_authorized(&req, &auth_token) {
            render_health(data)
        } else {
            // Liveness público: nunca 401/429 para no romper load balancers ni contar como fuerza bruta.
            minimal()
        };
        write_response_ext(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            SEC_HEADERS_API,
            &body,
            is_head,
        );
        return;
    }

    if path == metrics_path {
        match auth_gate(data, &peer_ip, &req, query) {
            AuthGate::Allowed => {}
            AuthGate::Denied => {
                write_unauthorized(&mut stream, is_head);
                return;
            }
            AuthGate::TooMany => {
                write_too_many(&mut stream, is_head);
                return;
            }
        }
        let body = render_prometheus(data);
        write_response_ext(
            &mut stream,
            "200 OK",
            "text/plain; version=0.0.4; charset=utf-8",
            SEC_HEADERS_API,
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
        let web_enabled = lock_data(data).web_enabled;
        if !web_enabled {
            write_response_ext(&mut stream, "404 Not Found", "text/plain", "", "not found\n", is_head);
            return;
        }
        // El shell HTML estático (sin datos) se entrega en / para soportar recarga (F5) y modal de token;
        // todas las rutas de datos /api/* y /metrics exigen autenticación estricta.
        if path == "/" || path == "/dashboard" {
            write_response_ext(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                SEC_HEADERS_HTML,
                web::DASHBOARD_HTML,
                is_head,
            );
            return;
        }
        match auth_gate(data, &peer_ip, &req, query) {
            AuthGate::Allowed => {}
            AuthGate::Denied => {
                write_unauthorized(&mut stream, is_head);
                return;
            }
            AuthGate::TooMany => {
                write_too_many(&mut stream, is_head);
                return;
            }
        }
        if path == "/api/overview" {
            let body = {
                let d = lock_data(data);
                web::render_overview_json(&d)
            };
            write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", SEC_HEADERS_API, &body, is_head);
            return;
        }
        if path == "/api/history" {
            let body = {
                let d = lock_data(data);
                web::render_history_json(&d.recent_scans)
            };
            write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", SEC_HEADERS_API, &body, is_head);
            return;
        }
        if let Some(rest) = path.strip_prefix("/api/scan/") {
            if rest.is_empty() {
                write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    SEC_HEADERS_API,
                    "{\"error\":\"scan not found\"}",
                    is_head,
                );
                return;
            }
            if let Some(id) = rest.strip_suffix(".csv") {
                let rec_opt = {
                    let d = lock_data(data);
                    web::find_scan(&d.recent_scans, id).cloned()
                };
                match rec_opt {
                    Some(rec) => {
                        let body = web::render_scan_csv(&rec);
                        let safe_sid: String = rec
                            .scan_id
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                            .collect();
                        let safe_type: String = rec
                            .scan_type
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                            .collect();
                        let extra = format!(
                            "{SEC_HEADERS_API}Content-Disposition: attachment; filename=\"{}-{}.csv\"\r\n",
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
                        SEC_HEADERS_API,
                        "{\"error\":\"scan not found\"}",
                        is_head,
                    ),
                }
                return;
            }
            let rec_opt = {
                let d = lock_data(data);
                web::find_scan(&d.recent_scans, rest).cloned()
            };
            match rec_opt {
                Some(rec) => {
                    let body = web::render_scan_json(&rec);
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", SEC_HEADERS_API, &body, is_head)
                }
                None => write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    SEC_HEADERS_API,
                    "{\"error\":\"scan not found\"}",
                    is_head,
                ),
            }
            return;
        }
        if let Some(id) = path.strip_prefix("/api/clusters/") {
            let rec_opt = {
                let d = lock_data(data);
                web::find_scan(&d.recent_scans, id).cloned()
            };
            match rec_opt {
                Some(rec) => {
                    let body = web::render_clusters_json(&rec);
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", SEC_HEADERS_API, &body, is_head)
                }
                None => write_response_ext(
                    &mut stream,
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    SEC_HEADERS_API,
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
                    SEC_HEADERS_API,
                    "{\"error\":\"parámetros 'a' y 'b' requeridos\"}",
                    is_head,
                );
                return;
            }
            let pair = {
                let d = lock_data(data);
                (
                    web::find_scan(&d.recent_scans, &id_a).cloned(),
                    web::find_scan(&d.recent_scans, &id_b).cloned(),
                )
            };
            let result = match pair {
                (Some(ra), Some(rb)) => web::render_diff_json(&ra, &rb),
                _ => Err("escaneo no encontrado".to_string()),
            };
            match result {
                Ok(body) => {
                    write_response_ext(&mut stream, "200 OK", "application/json; charset=utf-8", SEC_HEADERS_API, &body, is_head)
                }
                Err(msg) => write_response_ext(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    SEC_HEADERS_API,
                    &format!("{{\"error\":\"{}\"}}", crate::model::json_escape(&msg)),
                    is_head,
                ),
            }
            return;
        }
    }

    write_response_ext(&mut stream, "404 Not Found", "text/plain", "", "not found\n", is_head);
}

const SEC_HEADERS_HTML: &str = "X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'self'; script-src 'self'; style-src 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'\r\n";
const SEC_HEADERS_API: &str = "X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\n";

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = (a.len() ^ b.len()) as usize;
    for i in 0..max_len {
        let xa = *a.get(i).unwrap_or(&0);
        let xb = *b.get(i).unwrap_or(&0);
        diff |= std::hint::black_box((xa ^ xb) as usize);
    }
    std::hint::black_box(diff) == 0
}

fn header_value<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    for line in req.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case(name) {
                return Some(v.trim());
            }
        }
    }
    None
}

fn normalize_host(host: &str) -> String {
    let h = host.trim();
    if let Some(rest) = h.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return format!("[{}]", &rest[..end]).to_ascii_lowercase();
        }
    }
    if let Some((base, port)) = h.rsplit_once(':') {
        if !base.contains(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            return base.to_ascii_lowercase();
        }
    }
    h.to_ascii_lowercase()
}

/// Allowlist de Host: mitiga DNS rebinding. Solo loopback, localhost y el bind configurado.
fn host_allowed(req: &str, allowed_bind: &str) -> bool {
    let Some(host) = header_value(req, "host") else {
        return false;
    };
    let h = normalize_host(host);
    if h == "127.0.0.1" || h == "localhost" || h == "[::1]" || h == "::1" {
        return true;
    }
    let bind = normalize_host(allowed_bind);
    if bind.is_empty() || bind == "0.0.0.0" || bind == "[::]" || bind == "::" {
        return false;
    }
    h == bind
}

enum AuthGate {
    Allowed,
    Denied,
    TooMany,
}

fn is_auth_limited(data: &Arc<Mutex<MetricsData>>, peer: &str) -> bool {
    let d = lock_data(data);
    d.auth_failures.get(peer).is_some_and(|(count, start)| {
        now_millis().saturating_sub(*start) < AUTH_WINDOW_MS && *count >= AUTH_MAX_FAILURES
    })
}

fn record_auth_failure(data: &Arc<Mutex<MetricsData>>, peer: &str) {
    let now = now_millis();
    let mut d = lock_data(data);
    match d.auth_failures.get_mut(peer) {
        Some((count, start)) => {
            if now.saturating_sub(*start) >= AUTH_WINDOW_MS {
                *count = 1;
                *start = now;
            } else {
                *count = count.saturating_add(1);
            }
        }
        None => {
            d.auth_failures.insert(peer.to_string(), (1, now));
        }
    }
}

fn clear_auth_failures(data: &Arc<Mutex<MetricsData>>, peer: &str) {
    let mut d = lock_data(data);
    d.auth_failures.remove(peer);
}

fn auth_gate(data: &Arc<Mutex<MetricsData>>, peer: &str, req: &str, query: &str) -> AuthGate {
    // Query-string credentials are intentionally rejected: they leak via URL/history/logs.
    if query_param(query, "token").is_some() {
        record_auth_failure(data, peer);
        return if is_auth_limited(data, peer) {
            AuthGate::TooMany
        } else {
            AuthGate::Denied
        };
    }
    if is_auth_limited(data, peer) {
        return AuthGate::TooMany;
    }
    let expected = { lock_data(data).auth_token.clone() };
    if !expected.is_empty() && is_authorized(req, &expected) {
        clear_auth_failures(data, peer);
        return AuthGate::Allowed;
    }
    record_auth_failure(data, peer);
    if is_auth_limited(data, peer) {
        AuthGate::TooMany
    } else {
        AuthGate::Denied
    }
}

fn is_authorized(req: &str, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let exp = expected.as_bytes();
    let mut authorization_headers = 0usize;
    let mut matched = false;
    for line in req.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                authorization_headers += 1;
                // Duplicate Authorization -> header ambiguity / proxy bypass: reject.
                if authorization_headers > 1 {
                    return false;
                }
                if let Some((scheme, token)) =
                    v.trim().split_once(|c: char| c.is_ascii_whitespace())
                {
                    if scheme.eq_ignore_ascii_case("bearer")
                        && ct_eq(token.trim().as_bytes(), exp)
                    {
                        matched = true;
                    }
                }
            }
        }
    }
    authorization_headers == 1 && matched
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
    let extra = format!("WWW-Authenticate: Bearer\r\n{SEC_HEADERS_API}");
    write_response_ext(
        stream,
        "401 Unauthorized",
        "application/json; charset=utf-8",
        &extra,
        body,
        head_only,
    );
}

fn write_too_many(stream: &mut TcpStream, head_only: bool) {
    let body = "{\"error\":\"too many attempts\"}";
    let extra = format!("Retry-After: 60\r\n{SEC_HEADERS_API}");
    write_response_ext(
        stream,
        "429 Too Many Requests",
        "application/json; charset=utf-8",
        &extra,
        body,
        head_only,
    );
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    write_response_ext(stream, status, content_type, "", body, false);
}

const HTTP_WRITE_DEADLINE: Duration = Duration::from_secs(5);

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
    let bytes = resp.as_bytes();
    let deadline = Instant::now() + HTTP_WRITE_DEADLINE;
    let mut offset = 0usize;
    while offset < bytes.len() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        let _ = stream.set_write_timeout(Some(rem.min(Duration::from_secs(2))));
        match stream.write(&bytes[offset..]) {
            Ok(0) => break,
            Ok(n) => offset += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = stream.flush();
}

fn live_or_data_tps_mspt(d: &MetricsData) -> (f64, f64) {
    if !d.tps_history.is_empty() || !LIVE_SAMPLE_SET.load(Ordering::Acquire) {
        (d.tps, d.mspt)
    } else {
        (
            f64::from_bits(LIVE_TPS_BITS.load(Ordering::Relaxed)),
            f64::from_bits(LIVE_MSPT_BITS.load(Ordering::Relaxed)),
        )
    }
}

pub fn render_prometheus(data: &Arc<Mutex<MetricsData>>) -> String {
    let d = lock_data(data);
    let (tps, mspt) = live_or_data_tps_mspt(&d);
    let mut sb = String::with_capacity(1024);

    sb.push_str("# HELP anvileye_server_tps Paper server 1-minute TPS.\n");
    sb.push_str("# TYPE anvileye_server_tps gauge\n");
    sb.push_str(&format!("anvileye_server_tps {:.2}\n", tps));

    sb.push_str("# HELP anvileye_server_mspt Paper average tick time in milliseconds.\n");
    sb.push_str("# TYPE anvileye_server_mspt gauge\n");
    sb.push_str(&format!("anvileye_server_mspt {:.2}\n", mspt));

    sb.push_str("# HELP anvileye_scans_total Completed AnvilEye operations by type.\n");
    sb.push_str("# TYPE anvileye_scans_total counter\n");
    for (k, v) in &d.scans_by_type {
        sb.push_str(&format!(
            "anvileye_scans_total{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP anvileye_last_scan_duration_ms Duration of the last scan by type.\n");
    sb.push_str("# TYPE anvileye_last_scan_duration_ms gauge\n");
    for (k, v) in &d.last_duration_ms {
        sb.push_str(&format!(
            "anvileye_last_scan_duration_ms{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP anvileye_last_scan_chunks Chunks scanned in the last scan by type.\n");
    sb.push_str("# TYPE anvileye_last_scan_chunks gauge\n");
    for (k, v) in &d.last_chunks {
        sb.push_str(&format!(
            "anvileye_last_scan_chunks{{type=\"{}\"}} {}\n",
            prom_label(k),
            v
        ));
    }

    sb.push_str("# HELP anvileye_watch_runs_total Total watch monitor runs.\n");
    sb.push_str("# TYPE anvileye_watch_runs_total counter\n");
    sb.push_str(&format!("anvileye_watch_runs_total {}\n", d.watch_runs));

    sb.push_str("# HELP anvileye_watch_alerts_total Total watch monitor alerts fired.\n");
    sb.push_str("# TYPE anvileye_watch_alerts_total counter\n");
    sb.push_str(&format!("anvileye_watch_alerts_total {}\n", d.watch_alerts));

    if !d.watch_max_score.is_empty() {
        sb.push_str("# HELP anvileye_watch_max_chunk_score Highest chunk lag score observed by watch per world.\n");
        sb.push_str("# TYPE anvileye_watch_max_chunk_score gauge\n");
        for (k, v) in &d.watch_max_score {
            sb.push_str(&format!(
                "anvileye_watch_max_chunk_score{{world=\"{}\"}} {:.2}\n",
                prom_label(k),
                finite_or_zero(*v)
            ));
        }
    }

    if !d.watch_entities.is_empty() {
        sb.push_str("# HELP anvileye_watch_total_entities Total entities observed by watch per world.\n");
        sb.push_str("# TYPE anvileye_watch_total_entities gauge\n");
        for (k, v) in &d.watch_entities {
            sb.push_str(&format!(
                "anvileye_watch_total_entities{{world=\"{}\"}} {}\n",
                prom_label(k),
                v
            ));
        }
    }

    if !d.watch_tiles.is_empty() {
        sb.push_str("# HELP anvileye_watch_total_tiles Total tile entities observed by watch per world.\n");
        sb.push_str("# TYPE anvileye_watch_total_tiles gauge\n");
        for (k, v) in &d.watch_tiles {
            sb.push_str(&format!(
                "anvileye_watch_total_tiles{{world=\"{}\"}} {}\n",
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
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}
