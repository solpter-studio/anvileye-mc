// Attack-surface tests for AnvilEye's embedded HTTP server, auth and network layer.
// Security auditor subagent: add deterministic, local-only attack tests here.
// Tests may intentionally fail when they demonstrate a real vulnerability; do not weaken them.
//
// Mapa de vectores cubiertos (todos contra 127.0.0.1 y puerto efímero):
//   - Slowloris / agotamiento de MAX_CONCURRENT_HTTP (16) -> 503 y liberación por deadline.
//   - Header overflow (16 KiB) -> 431, deadline de lectura -> 408, EOF parcial -> 400.
//   - Métodos no permitidos -> 405 + Allow, semántica de HEAD (sin body).
//   - Request smuggling (Content-Length vs Transfer-Encoding, pipelining, LF-only).
//   - Bypass de auth: query/header, +, %2B, %00, %20, doble Authorization, case, esquema,
//     token vacío (fail-open), credenciales en conflicto query vs header.
//   - IDOR/enumeración de scan IDs, prefijos ambiguos, path traversal, .csv.
//   - Fuga de información en /health (público) y / (shell sin auth).
//   - Response splitting vía metadatos de scan y Host/User-Agent.
//   - CORS, bind 0.0.0.0/IPv6, ausencia de TLS/HSTS, token en URL.
//   - Robustez del parser ante líneas/paths/queries malformados (nunca 500).

use super::{pick_free_port, send_raw_http};
use crate::metrics::MetricsRuntime;
use crate::model::{EngineConfig, ScanRecord};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

/// Arranca un panel en 127.0.0.1 con el token dado. Devuelve runtime (para stop) y puerto.
fn start_server(token: &str) -> (MetricsRuntime, u16) {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/metrics".into();
    cfg.metrics_web_enabled = true;
    cfg.metrics_auth_token = token.to_string();

    let mut rt = MetricsRuntime::default();
    let msg = rt.configure(&cfg).expect("configure debe devolver estado");
    assert!(msg.contains("Métricas Prometheus activas"), "configure: {msg}");
    (rt, port)
}

fn connect_raw(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).expect("conectar al panel");
    s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
    s.set_write_timeout(Some(Duration::from_secs(6))).unwrap();
    s
}

fn read_all(s: &mut TcpStream) -> String {
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn get(port: u16, path: &str, token: Option<&str>) -> String {
    let auth = match token {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    send_raw_http(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Connection: close\r\n\r\n"),
    )
}

fn body_of(resp: &str) -> &str {
    resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("")
}

fn record(rt: &MetricsRuntime, id: &str, scan_type: &str, target: &str) {
    rt.record_scan(&ScanRecord {
        scan_id: id.into(),
        scan_type: scan_type.into(),
        target_label: target.into(),
        worlds: vec!["world".into()],
        ..Default::default()
    });
}

// ---------------------------------------------------------------------------
// 1. Slowloris / agotamiento de slots
// ---------------------------------------------------------------------------

#[test]
fn attack_slowloris_exhausts_16_slots_returns_503_then_recovers() {
    // Vector: abrir conexiones TCP sin enviar bytes. Cada una ocupa 1 de los 16 slots hasta el
    // deadline de lectura (2 s). Con 16 ocupados cualquier nueva conexión recibe 503.
    // Se valida también que el deadline libera los slots aunque el cliente siga conectado.
    let (mut rt, port) = start_server("slow-secret");

    let mut idle = Vec::with_capacity(24);
    for _ in 0..24 {
        idle.push(TcpStream::connect(("127.0.0.1", port)).expect("conexión idle"));
    }
    thread::sleep(Duration::from_millis(900));

    // Con los slots llenos el servidor responde 503 de forma preventiva al aceptar; no hace
    // falta enviar request (y enviarla provoca RST por datos sin leer al cerrar).
    let mut busy_sock = TcpStream::connect(("127.0.0.1", port)).expect("conexión de sondeo");
    busy_sock
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let busy = read_all(&mut busy_sock);
    assert!(
        busy.starts_with("HTTP/1.1 503 Service Unavailable"),
        "con 16 slots ocupados se esperaba 503; respuesta: {busy}"
    );

    // El deadline de 2 s debe liberar los slots aunque los sockets sigan abiertos.
    thread::sleep(Duration::from_millis(2600));
    let t0 = Instant::now();
    // Escritura tolerante: si aún quedara un slot ocupado, el 503+close puede dar RST.
    let mut rec = connect_raw(port);
    let _ = rec.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    let _ = rec.flush();
    let health = read_all(&mut rec);
    assert!(
        health.starts_with("HTTP/1.1 200 OK"),
        "los slots no se liberaron tras el deadline: {health}"
    );
    assert!(
        t0.elapsed() < Duration::from_millis(1500),
        "recuperación demasiado lenta: {:?}",
        t0.elapsed()
    );

    drop(idle);
    rt.stop();
}

// ---------------------------------------------------------------------------
// 2. Parser HTTP: 408, 431, 400, 405/Allow y HEAD
// ---------------------------------------------------------------------------

#[test]
fn attack_partial_headers_hit_408_read_deadline() {
    // Vector: Slowloris clásico lento. Se envían cabeceras parciales y se mantiene el socket
    // abierto; el servidor debe cortar por deadline con 408 y liberar el slot.
    let (mut rt, port) = start_server("");
    let mut s = connect_raw(port);
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n").unwrap();
    s.flush().unwrap();
    let resp = read_all(&mut s);
    assert!(
        resp.starts_with("HTTP/1.1 408 Request Timeout"),
        "se esperaba 408 por deadline de lectura: {resp}"
    );
    drop(s);

    // El slot debe quedar libre inmediatamente.
    let health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");
    rt.stop();
}

#[test]
fn attack_header_overflow_431_then_slot_released() {
    // Vector: cabecera > MAX_HEADER_BYTES (16 KiB) -> 431, sin consumir el slot para siempre.
    let (mut rt, port) = start_server("hdr");
    let huge = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\nConnection: close\r\n\r\n",
        "A".repeat(17 * 1024)
    );
    let resp = send_raw_http(port, &huge);
    assert!(
        resp.starts_with("HTTP/1.1 431 Request Header Fields Too Large"),
        "{resp}"
    );

    thread::sleep(Duration::from_millis(150));
    let health = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(
        health.starts_with("HTTP/1.1 200 OK"),
        "slot no liberado tras 431: {health}"
    );
    rt.stop();
}

#[test]
fn attack_incomplete_request_eof_returns_400() {
    // Vector: EOF antes de \r\n\r\n (petición truncada) -> 400, nunca 200.
    let (mut rt, port) = start_server("inc");
    let mut s = connect_raw(port);
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n").unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let resp = read_all(&mut s);
    assert!(
        resp.starts_with("HTTP/1.1 400 Bad Request"),
        "petición incompleta debe ser 400: {resp}"
    );
    rt.stop();
}

#[test]
fn attack_methods_405_allow_and_head_semantics() {
    // Vector: métodos no soportados / HEAD sin body / 401 en HEAD.
    let (mut rt, port) = start_server("m");
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "TRACE", "CONNECT", "PATCH"] {
        let r = send_raw_http(
            port,
            &format!("{method} /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
        );
        assert!(
            r.starts_with("HTTP/1.1 405 Method Not Allowed"),
            "{method}: {r}"
        );
        assert!(r.contains("Allow: GET, HEAD\r\n"), "{method} sin Allow: {r}");
    }

    // Los métodos HTTP son case-sensitive: "get" no es GET.
    let lower = send_raw_http(
        port,
        "get /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(lower.starts_with("HTTP/1.1 405"), "{lower}");

    let head = send_raw_http(
        port,
        "HEAD /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert_eq!(
        body_of(&head),
        "",
        "HEAD no debe incluir body: {head}"
    );

    // HEAD a ruta protegida sin token -> 401 y sin body.
    let head_auth = send_raw_http(
        port,
        "HEAD /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(head_auth.starts_with("HTTP/1.1 401"), "{head_auth}");
    assert_eq!(body_of(&head_auth), "", "{head_auth}");
    rt.stop();
}

// ---------------------------------------------------------------------------
// 3. Request smuggling / framing
// ---------------------------------------------------------------------------

#[test]
fn attack_request_smuggling_cl_te_and_pipelining_ignored() {
    // Vector: Content-Length + Transfer-Encoding conflictivos y segunda request embebida.
    // Sin front-proxy el servidor debe procesar exactamente UNA request y no evaluar el body
    // como una nueva petición.
    let (mut rt, port) = start_server("smuggle");

    let mut s = connect_raw(port);
    let payload = concat!(
        "POST /health HTTP/1.1\r\nHost: 127.0.0.1\r\n",
        "Content-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n",
        "0\r\n\r\n",
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
    );
    let _ = s.write_all(payload.as_bytes());
    let _ = s.flush();
    let resp = read_all(&mut s);
    assert!(
        resp.starts_with("HTTP/1.1 405 Method Not Allowed"),
        "POST /health debe ser 405: {resp}"
    );
    assert_eq!(
        resp.matches("HTTP/1.1 ").count(),
        1,
        "se procesó una request smuggled: {resp}"
    );
    assert!(
        !resp.contains("401"),
        "la segunda request no debe evaluarse (auth): {resp}"
    );

    // Pipelining: solo se atiende la primera y se cierra.
    let mut s2 = connect_raw(port);
    let _ = s2.write_all(
        b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\nGET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    );
    let resp2 = read_all(&mut s2);
    assert!(resp2.starts_with("HTTP/1.1 200 OK"), "{resp2}");
    assert_eq!(
        resp2.matches("HTTP/1.1 ").count(),
        1,
        "pipelining inesperado: {resp2}"
    );
    rt.stop();
}

#[test]
fn attack_bare_lf_header_terminator_must_be_rejected() {
    // Vector: smuggling/desincronización con proxies. RFC 9112 exige CRLF en las líneas de una
    // request HTTP/1.1; aceptar "\n\n" como fin de cabeceras permite que un front-proxy y el
    // origen discrepen sobre dónde acaba la request. Debe rechazarse con 400.
    let (mut rt, port) = start_server("lf");
    let mut s = connect_raw(port);
    let _ = s.write_all(b"GET /health HTTP/1.1\nHost: 127.0.0.1\n\n");
    let resp = read_all(&mut s);
    assert!(
        resp.starts_with("HTTP/1.1 400 Bad Request"),
        "el parser aceptó terminador LF-only (esperado 400): {resp}"
    );
    rt.stop();
}

// ---------------------------------------------------------------------------
// 4. Autenticación
// ---------------------------------------------------------------------------

#[test]
fn attack_empty_auth_token_fails_open_exposes_scan_data() {
    // Vector: auth fail-open. Con metrics.auth-token vacío (valor por defecto de config.yml:54)
    // TODAS las rutas /api/* y /metrics quedan sin autenticación. Si el panel se expone fuera de
    // loopback (o se cambia bind), el historial completo de escaneos queda público.
    let (mut rt, port) = start_server("");
    record(&rt, "leak-open-1", "lag", "prod-world");

    for path in ["/api/overview", "/api/history", "/api/scan/latest", "/metrics"] {
        let r = send_raw_http(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
        );
        assert!(
            r.starts_with("HTTP/1.1 401 Unauthorized"),
            "auth fail-open con token vacío: {path} accesible sin credenciales: {r}"
        );
    }
    rt.stop();
}

#[test]
fn attack_auth_query_and_header_variants_do_not_bypass() {
    // Vector: codificaciones y variantes de Authorization. El token contiene '+', '/', '=' y '%'.
    let token = "s3cr+t/tok=1%2";
    let (mut rt, port) = start_server(token);

    // Query: el token en URL se rechaza (se filtra en historial/logs/Referer), aunque esté bien codificado.
    for path in [
        "/api/overview?token=s3cr%2Bt%2Ftok%3D1%252",
        "/api/overview?token=s3cr+t/tok=1%2",
        "/api/overview?foo=bar&token=s3cr%2Bt%2Ftok%3D1%252",
    ] {
        let r = get(port, path, None);
        assert!(r.starts_with("HTTP/1.1 401"), "{path}: {r}");
    }

    // Header: esquema case-insensitive y OWS con tabs.
    for h in [
        "Authorization: Bearer s3cr+t/tok=1%2\r\n",
        "authorization: bEaReR s3cr+t/tok=1%2\r\n",
        "AUTHORIZATION:\tBearer\ts3cr+t/tok=1%2\r\n",
    ] {
        let r = send_raw_http(
            port,
            &format!("GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n{h}Connection: close\r\n\r\n"),
        );
        assert!(r.starts_with("HTTP/1.1 200 OK"), "{h:?}: {r}");
    }

    // Negativos: NUL, espacio extra, key case-sensitive, key sin '=', token vacío.
    for path in [
        "/api/overview",
        "/api/overview?token=s3cr%2Bt%2Ftok%3D1%252%00",
        "/api/overview?token=s3cr%2Bt%2Ftok%3D1%252%20",
        "/api/overview?Token=s3cr%2Bt%2Ftok%3D1%252",
        "/api/overview?token",
        "/api/overview?token=",
    ] {
        let r = get(port, path, None);
        assert!(r.starts_with("HTTP/1.1 401"), "{path}: {r}");
    }

    // Esquemas/headers no válidos.
    for h in [
        "Authorization: Basic czNjcitzZWNyZXQ=\r\n",
        "X-Authorization: Bearer s3cr+t/tok=1%2\r\n",
        "Authorization: Bearer \r\n",
        "Authorization: Bearer wrong\r\n",
    ] {
        let r = send_raw_http(
            port,
            &format!("GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n{h}Connection: close\r\n\r\n"),
        );
        assert!(r.starts_with("HTTP/1.1 401"), "{h:?}: {r}");
    }
    rt.stop();
}

#[test]
fn attack_duplicate_authorization_header_must_be_rejected() {
    // Vector: ambigüedad de cabeceras. El servidor acepta si CUALQUIER Authorization coincide.
    // Con un proxy que valide solo la primera cabecera, "wrong" pasaría el proxy y "secret"
    // autenticaría en el origen (auth bypass por header smuggling). Debe rechazarse.
    let (mut rt, port) = start_server("dupe-secret");
    let req = concat!(
        "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\n",
        "Authorization: Bearer wrong\r\n",
        "Authorization: Bearer dupe-secret\r\n",
        "Connection: close\r\n\r\n"
    );
    let r = send_raw_http(port, req);
    assert!(
        r.starts_with("HTTP/1.1 400") || r.starts_with("HTTP/1.1 401"),
        "se aceptó Authorization duplicado (header ambiguity): {r}"
    );
    rt.stop();
}

#[test]
fn attack_conflicting_query_and_header_token_must_be_rejected() {
    // Vector: confusión de credenciales. Query con token inválido + header válido -> 200.
    // Si un intermediario valida el query token y el origen el header (o viceversa), hay bypass.
    let (mut rt, port) = start_server("conflict-secret");
    let req = concat!(
        "GET /api/overview?token=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n",
        "Authorization: Bearer conflict-secret\r\n",
        "Connection: close\r\n\r\n"
    );
    let r = send_raw_http(port, req);
    assert!(
        r.starts_with("HTTP/1.1 400") || r.starts_with("HTTP/1.1 401"),
        "se aceptó credencial en conflicto query/header: {r}"
    );
    rt.stop();
}

#[test]
fn attack_auth_response_has_no_value_or_length_oracle() {
    // Vector: oráculo por respuesta. Tokens incorrectos de longitudes muy distintas deben dar
    // exactamente el mismo status y body (no filtran longitud ni valor por la respuesta).
    // Nota de auditoría: ct_eq (metrics.rs:728) itera hasta max(len) -> fuga temporal teórica de
    // longitud (LOW). No se mide aquí para no introducir un test de timing inestable.
    let (mut rt, port) = start_server("timing-secret");
    let probe = |tok: &str| {
        send_raw_http(
            port,
            &format!("GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {tok}\r\nConnection: close\r\n\r\n"),
        )
    };
    let a = probe("x");
    let b = probe("xxxxxxxxxxxxx");
    let c = probe(&"x".repeat(4096));

    for r in [&a, &b, &c] {
        assert!(r.starts_with("HTTP/1.1 401"), "token incorrecto no debe autenticar: {r}");
    }
    assert_eq!(body_of(&a), body_of(&b));
    assert_eq!(body_of(&b), body_of(&c));
    assert_eq!(body_of(&a), "{\"error\":\"unauthorized\"}");
    rt.stop();
}

// ---------------------------------------------------------------------------
// 5. IDOR / enumeración de scans
// ---------------------------------------------------------------------------

#[test]
fn attack_scan_idor_enumeration_and_path_traversal() {
    // Vector: `/api/scan/<id>` acepta prefijos case-insensitive y el alias `latest`; un prefijo
    // ambiguo debe dar 404 (sin revelar candidatos). Path traversal no debe tocar el filesystem.
    let (mut rt, port) = start_server("idor");
    record(&rt, "enum001", "lag", "w");
    record(&rt, "enum002", "lag", "w");

    assert!(get(port, "/api/scan/latest", Some("idor")).starts_with("HTTP/1.1 200 OK"));
    assert!(get(port, "/api/scan/enum001", Some("idor")).contains("enum001"));
    assert!(
        get(port, "/api/scan/ENUM001", Some("idor")).contains("enum001"),
        "búsqueda case-insensitive"
    );

    let ambiguous = get(port, "/api/scan/enum00", Some("idor"));
    assert!(
        ambiguous.starts_with("HTTP/1.1 404"),
        "prefijo ambiguo debe ser 404 (no enumerable): {ambiguous}"
    );

    for p in [
        "/api/scan/../../etc/passwd",
        "/api/scan/%2e%2e%2f%2e%2e%2fetc%2fpasswd",
        "/api/scan/..%2f..%2fetc%2fpasswd.csv",
        "/api/scan/%2Fetc%2Fpasswd",
        "/api/clusters/../../etc/passwd",
    ] {
        let r = get(port, p, Some("idor"));
        assert!(r.starts_with("HTTP/1.1 404"), "{p}: {r}");
        assert!(!r.contains("root:"), "{p} leyó /etc/passwd: {r}");
    }

    let csv = get(port, "/api/scan/enum001.csv", Some("idor"));
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    assert!(
        csv.contains("Content-Disposition: attachment; filename=\"enum001-lag.csv\""),
        "{csv}"
    );

    // Sin token el IDOR ni siquiera es alcanzable.
    let unauth = get(port, "/api/scan/latest", None);
    assert!(unauth.starts_with("HTTP/1.1 401"), "{unauth}");
    rt.stop();
}

// ---------------------------------------------------------------------------
// 6. Fuga de información en rutas públicas
// ---------------------------------------------------------------------------

#[test]
fn attack_health_and_shell_do_not_leak_scan_data() {
    // Vector: /health es público y / sirve el shell sin auth. No deben filtrar datos de escaneo
    // (sí exponen versión/telemetría por diseño -> LOW).
    let (mut rt, port) = start_server("leak-secret");
    record(&rt, "LEAKSCAN42", "lag", "super-secret-world");

    let health = get(port, "/health", None);
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");
    assert!(
        !health.contains("LEAKSCAN42") && !health.contains("super-secret-world"),
        "/health filtra datos de escaneo: {health}"
    );
    assert!(
        health.contains("\"version\"")
            && !health.contains("\"tps\"")
            && !health.contains("\"mspt\"")
            && !health.contains("\"watchRuns\""),
        "health público debe ser minimal (sin telemetría): {health}"
    );

    let shell = get(port, "/", None);
    assert!(shell.starts_with("HTTP/1.1 200 OK"), "{shell}");
    assert!(
        !shell.contains("LEAKSCAN42") && !shell.contains("super-secret-world"),
        "/ sirve datos de escaneo sin auth: {shell}"
    );

    let api = get(port, "/api/overview", None);
    assert!(api.starts_with("HTTP/1.1 401"), "{api}");
    rt.stop();
}

// ---------------------------------------------------------------------------
// 7. Response splitting / inyección de cabeceras
// ---------------------------------------------------------------------------

#[test]
fn attack_response_splitting_via_scan_metadata_and_host_headers() {
    // Vector: CRLF en scan_id/scan_type llega a Content-Disposition; Host/User-Agent podrían
    // reflejarse. Se espera sanitización estricta y cero cabeceras inyectadas.
    let (mut rt, port) = start_server("split");
    rt.record_scan(&ScanRecord {
        scan_id: "id\r\nX-Injected: yes\r\n\r\n".into(),
        scan_type: "lag\r\nSet-Cookie: pwn=1".into(),
        target_label: "w".into(),
        worlds: vec!["world\r\nX-W: 1".into()],
        ..Default::default()
    });

    let r = send_raw_http(
        port,
        concat!(
            "GET /api/scan/latest.csv HTTP/1.1\r\nHost: 127.0.0.1\r\n",
            "User-Agent: attacker\r\nX-Forwarded-Host: evil\r\n",
            "Authorization: Bearer split\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(r.starts_with("HTTP/1.1 200 OK"), "{r}");
    assert_eq!(
        r.matches("HTTP/1.1 ").count(),
        1,
        "response splitting detectado: {r}"
    );

    let head = r.split_once("\r\n\r\n").map(|(h, _)| h).unwrap_or("");
    assert!(
        !head.lines().any(|l| l.trim_start().starts_with("X-Injected")),
        "cabecera X-Injected inyectada: {head}"
    );
    assert!(
        !head.lines().any(|l| l.trim_start().starts_with("Set-Cookie")),
        "cabecera Set-Cookie inyectada: {head}"
    );
    assert!(
        !head.lines().any(|l| l.trim_start().starts_with("X-W")),
        "cabecera X-W inyectada: {head}"
    );

    let cd = head
        .lines()
        .find(|l| l.starts_with("Content-Disposition:"))
        .expect("Content-Disposition");
    let filename = cd.split("filename=\"").nth(1).unwrap_or("").trim_end_matches('"');
    assert!(
        filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'),
        "filename no saneado: {filename:?}"
    );

    // Host/UA no se reflejan en la respuesta.
    assert!(
        !r.contains("evil.example") && !r.contains("attacker"),
        "Host/User-Agent reflejado: {r}"
    );
    rt.stop();
}

// ---------------------------------------------------------------------------
// 8. CORS, transporte y exposición de red
// ---------------------------------------------------------------------------

#[test]
fn attack_cors_posture_and_security_headers() {
    // Vector: CORS abierto permitiría a un sitio externo leer datos con la sesión del operador.
    // Se espera sin ACAO y preflight fallando cerrado; cabeceras anti-cache/anti-sniff presentes.
    let (mut rt, port) = start_server("cors");
    let r = send_raw_http(
        port,
        concat!(
            "GET /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://evil.example\r\n",
            "Authorization: Bearer cors\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(r.starts_with("HTTP/1.1 200 OK"), "{r}");
    let lower = r.to_ascii_lowercase();
    assert!(!lower.contains("access-control-allow-origin"), "CORS abierto: {r}");
    assert!(!lower.contains("access-control-allow-credentials"), "{r}");
    assert!(r.contains("X-Content-Type-Options: nosniff"), "{r}");
    assert!(r.contains("Referrer-Policy: no-referrer"), "{r}");
    assert!(r.contains("Cache-Control: no-store"), "{r}");

    let pre = send_raw_http(
        port,
        concat!(
            "OPTIONS /api/overview HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://evil.example\r\n",
            "Access-Control-Request-Method: GET\r\n",
            "Access-Control-Request-Headers: authorization\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(pre.starts_with("HTTP/1.1 405"), "{pre}");
    assert!(
        !pre.to_ascii_lowercase().contains("access-control-allow-origin"),
        "preflight CORS abierto: {pre}"
    );
    rt.stop();
}

#[test]
fn attack_bind_all_interfaces_serves_plaintext() {
    // Vector: config permite bind 0.0.0.0 (config.yml:48-50 solo lo advierte por comentario) y el
    // servidor no implementa TLS. Un operador que expone el panel sirve token y datos en claro.
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "0.0.0.0".into();
    cfg.metrics_port = port;
    cfg.metrics_auth_token = "bindsecret".into();

    let mut rt = MetricsRuntime::default();
    let msg = rt.configure(&cfg).expect("configure");
    assert!(msg.contains("Métricas Prometheus activas"), "{msg}");

    let r = send_raw_http(
        port,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(r.starts_with("HTTP/1.1 200 OK"), "{r}");
    assert!(
        !r.to_ascii_lowercase().contains("strict-transport-security"),
        "sin TLS/HSTS: {r}"
    );
    rt.stop();
}

#[test]
fn attack_ipv6_loopback_bind_is_reachable_and_bracketed() {
    // Vector: bind IPv6. Se valida el bracketing del endpoint y que `::1` queda en loopback.
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "::1".into();
    cfg.metrics_port = port;

    let mut rt = MetricsRuntime::default();
    let msg = rt.configure(&cfg).expect("configure");
    if msg.starts_with("WARN") {
        eprintln!("IPv6 no disponible en este entorno, se omite: {msg}");
        return;
    }
    assert!(msg.contains("Métricas Prometheus activas"), "{msg}");
    assert!(
        rt.format_status().contains(&format!("http://[::1]:{port}/")),
        "endpoint IPv6 mal formado: {}",
        rt.format_status()
    );

    let mut s = TcpStream::connect(("::1", port)).expect("conectar ::1");
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .unwrap();
    let resp = read_all(&mut s);
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    rt.stop();
}

#[test]
fn attack_token_in_query_url_and_plaintext_transport() {
    // Vector: ?token= filtra credenciales en historial del navegador, logs de proxy y Referer.
    // Debe rechazarse (401) y el shell no debe leer el token de location.search.
    let (mut rt, port) = start_server("urlsecret");
    let r = get(port, "/api/overview?token=urlsecret", None);
    assert!(r.starts_with("HTTP/1.1 401"), "se aceptó token por query: {r}");
    assert!(r.contains("Cache-Control: no-store"), "respuesta cacheable: {r}");

    let shell = get(port, "/", None);
    assert!(
        !shell.contains("location.search"),
        "el panel aún toma el token de la URL"
    );
    assert!(shell.contains("Referrer-Policy: no-referrer"), "{shell}");

    // El token nunca debe aparecer en el estado que se imprime por comandos.
    let status = rt.format_status();
    assert!(!status.contains("urlsecret"), "token filtrado en format_status: {status}");
    rt.stop();
}

// ---------------------------------------------------------------------------
// 9. Robustez del parser: líneas/paths/queries malformados
// ---------------------------------------------------------------------------

#[test]
fn attack_malformed_request_lines_odd_paths_and_query_encoding() {
    // Vector: entradas malformadas no deben producir 500 ni colgar el servidor.
    let (mut rt, port) = start_server("mal");

    for raw in ["\r\n\r\n", "GET\r\n\r\n", "GET  HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"] {
        let r = send_raw_http(port, raw);
        assert!(
            r.starts_with("HTTP/1.1 400") || r.starts_with("HTTP/1.1 404"),
            "{raw:?}: {r}"
        );
    }

    for p in [
        "//health",
        "/health/../health",
        "/health%2f..%2fhealth",
        "/health%00",
        "/api/overview%00",
        "/api/scan",
        "/api/scan/",
        "/api/clusters/",
        "/API/OVERVIEW",
        "/api/overview;x=1",
    ] {
        let r = get(port, p, Some("mal"));
        assert!(r.starts_with("HTTP/1.1 404"), "{p}: {r}");
        assert!(!r.contains("500 Internal"), "{p}: {r}");
    }

    // Percent-encoding inválido o NUL en el token -> 401, sin pánico.
    for q in ["%GG", "%", "%2", "%%%00", "%00", "\u{0}"] {
        let r = send_raw_http(
            port,
            &format!("GET /api/overview?token={q} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
        );
        assert!(r.starts_with("HTTP/1.1 401"), "q={q:?}: {r}");
    }

    // Request line larga pero dentro de 16 KiB -> 404/400, no cuelga.
    let long_path = format!("/{}", "a".repeat(8000));
    let r = send_raw_http(
        port,
        &format!("GET {long_path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
    );
    assert!(
        r.starts_with("HTTP/1.1 404") || r.starts_with("HTTP/1.1 400"),
        "request line larga: {}",
        r.lines().next().unwrap_or("")
    );
    rt.stop();
}

#[test]
fn attack_metrics_path_collision_keeps_auth_first() {
    // Vector: configurar metrics.path sobre una ruta /api/* no debe saltarse la autenticación.
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/api/overview".into();
    cfg.metrics_auth_token = "collide".into();

    let mut rt = MetricsRuntime::default();
    rt.configure(&cfg);

    let no_auth = get(port, "/api/overview", None);
    assert!(
        no_auth.starts_with("HTTP/1.1 401"),
        "colisión de path saltó auth: {no_auth}"
    );
    let with_auth = get(port, "/api/overview", Some("collide"));
    assert!(with_auth.starts_with("HTTP/1.1 200 OK"), "{with_auth}");
    assert!(
        with_auth.contains("# HELP anvileye_server_tps"),
        "la rama /metrics debe responder Prometheus: {with_auth}"
    );
    rt.stop();
}

#[test]
fn attack_web_disabled_hides_routes_but_metrics_stays_guarded() {
    // Vector: web-enabled=false no debe dejar /metrics sin auth ni filtrar 401 en rutas ocultas.
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_web_enabled = false;
    cfg.metrics_auth_token = "wd".into();

    let mut rt = MetricsRuntime::default();
    rt.configure(&cfg);

    let api = get(port, "/api/overview", None);
    assert!(api.starts_with("HTTP/1.1 404"), "{api}");
    let metrics = get(port, "/metrics", None);
    assert!(metrics.starts_with("HTTP/1.1 401"), "{metrics}");
    let health = get(port, "/health", None);
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");
    rt.stop();
}
