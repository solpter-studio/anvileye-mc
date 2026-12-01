// Attack-surface tests for RustScan's web dashboard, JSON/CSV exposure and browser-side security.
// Security auditor subagent: add deterministic, local-only attack tests here.
// Tests may intentionally fail when they demonstrate a real vulnerability; do not weaken them.
//
// Convention used in this file:
//   * A test that PASSES means the defensive property holds.
//   * A test that FAILS is a demonstrable vulnerability (the message starts with "VULN:").
// All tests are local (127.0.0.1), deterministic and use no external network.

use super::{assert_valid_json_structure, pick_free_port, send_raw_http};
use crate::exporter;
use crate::metrics::{self, MetricsData, MetricsRuntime};
use crate::model::{json_escape, ChunkRecord, ContainerHit, EngineConfig, HealthFinding, ScanRecord};
use crate::web::{DASHBOARD_HTML, DASHBOARD_JS};
use std::sync::{Arc, Mutex};

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

struct WebServer {
    port: u16,
    rt: MetricsRuntime,
}

impl Drop for WebServer {
    fn drop(&mut self) {
        self.rt.stop();
    }
}

fn start_web(token: &str, records: &[ScanRecord]) -> WebServer {
    let port = pick_free_port();
    let mut cfg = EngineConfig::default();
    cfg.metrics_enabled = true;
    cfg.metrics_bind = "127.0.0.1".into();
    cfg.metrics_port = port;
    cfg.metrics_path = "/metrics".into();
    cfg.metrics_web_enabled = true;
    cfg.metrics_auth_token = token.to_string();

    let mut rt = MetricsRuntime::default();
    let msg = rt.configure(&cfg).expect("debe iniciar el servidor HTTP");
    assert!(
        msg.contains("Métricas Prometheus activas"),
        "el servidor no arrancó: {msg}"
    );
    for r in records {
        rt.record_scan(r);
    }
    WebServer { port, rt }
}

fn get(port: u16, path: &str, extra_headers: &str) -> String {
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{extra_headers}Connection: close\r\n\r\n"
    );
    send_raw_http(port, &req)
}

fn get_auth(port: u16, path: &str, token: &str) -> String {
    let hdr = if token.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {token}\r\n")
    };
    get(port, path, &hdr)
}

fn header_value(resp: &str, name: &str) -> Option<String> {
    let head = resp.split_once("\r\n\r\n").map(|(h, _)| h).unwrap_or(resp);
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case(name) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn body_of(resp: &str) -> &str {
    resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("")
}

/// Status line only, without the trailing CRLF (e.g. "HTTP/1.1 200 OK").
fn first_line(resp: &str) -> &str {
    resp.split("\r\n").next().unwrap_or("")
}

fn benign_record(id: &str) -> ScanRecord {
    ScanRecord {
        scan_id: id.into(),
        scan_type: "items".into(),
        target_label: "world".into(),
        timestamp_ms: 1_700_000_000_000,
        worlds: vec!["world".into()],
        chunks_scanned: 4,
        duration_ms: 12,
        total: 3,
        ..Default::default()
    }
}

/// Record carrying payloads in every field that reaches the browser or an export.
fn malicious_record() -> ScanRecord {
    let world = "world\"><svg/onload=alert(1)>".to_string();
    ScanRecord {
        scan_id: "scan-0001".into(),
        scan_type: "items".into(),
        target_label: "<img src=x onerror=alert(document.domain)>".into(),
        timestamp_ms: 1_700_000_000_001,
        worlds: vec![world.clone()],
        chunks_scanned: 1,
        duration_ms: 5,
        total: 9,
        chunks: vec![ChunkRecord {
            world: world.clone(),
            x: 1,
            z: 2,
            count: 3,
            score: 1.5,
            entities: 1,
            tiles: 1,
            hoppers: 1,
            spawners: 1,
        }],
        containers: vec![ContainerHit {
            world: world.clone(),
            cx: 1,
            cz: 2,
            x: 3,
            y: 4,
            z: 5,
            kind: "=HYPERLINK(\"http://evil/\",\"x\")".into(),
            count: 2,
            nested_count: 0,
        }],
        findings: vec![HealthFinding {
            severity: "CRITICAL".into(),
            category: "<svg/onload=alert(1)>".into(),
            world: world.clone(),
            cx: 1,
            cz: 2,
            x: Some(3),
            y: Some(4),
            z: Some(5),
            nbt_bytes: 1,
            risk_score: 9.0,
            detail: "=cmd|' /C calc'!A0".into(),
        }],
        ..Default::default()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Static browser-side analysis: every data field interpolated into innerHTML
// must go through esc().
// ─────────────────────────────────────────────────────────────────────────────

/// Extract the right-hand side of every `...innerHTML = <expr>;` assignment.
fn innerhtml_expressions(html: &str) -> Vec<String> {
    let b = html.as_bytes();
    let needle = b"innerHTML";
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + needle.len() <= b.len() {
        if &b[i..i + needle.len()] != needle {
            i += 1;
            continue;
        }
        let mut j = i + needle.len();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || b[j] != b'=' {
            i += needle.len();
            continue;
        }
        j += 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let start = j;
        let mut depth: i32 = 0;
        let mut quote: Option<u8> = None;
        let mut escaped = false;
        let mut end = b.len();
        while j < b.len() {
            let c = b[j];
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            } else {
                match c {
                    b'\'' | b'"' | b'`' => quote = Some(c),
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b';' if depth <= 0 => {
                        end = j;
                        break;
                    }
                    _ => {}
                }
            }
            j += 1;
        }
        out.push(html[start..end].to_string());
        i = end;
    }
    out
}

/// Extract the expression inside every `${ ... }` of a template/JS expression.
fn interpolations(expr: &str) -> Vec<String> {
    let b = expr.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < b.len() {
        if !(b[i] == b'$' && b[i + 1] == b'{') {
            i += 1;
            continue;
        }
        let start = i + 2;
        let mut depth = 1i32;
        let mut j = start;
        let mut quote: Option<u8> = None;
        let mut escaped = false;
        let mut end = b.len();
        while j < b.len() {
            let c = b[j];
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            } else {
                match c {
                    b'\'' | b'"' | b'`' => quote = Some(c),
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            j += 1;
        }
        if end > start {
            out.push(expr[start..end].to_string());
        }
        i = end.saturating_add(1);
    }
    out
}

const UNTRUSTED_FIELDS: &[&str] = &[
    ".world", ".kind", ".detail", ".target", ".scanId", ".category", ".severity", ".type",
    ".title", ".idA", ".idB",
];

fn unescaped_sink_violations(html: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for expr in innerhtml_expressions(html) {
        for interp in interpolations(&expr) {
            let references_untrusted = UNTRUSTED_FIELDS.iter().any(|f| interp.contains(f));
            if references_untrusted && !interp.contains("esc(") {
                violations.push(format!("${{{interp}}} en innerHTML expr: {expr}"));
            }
        }
    }
    violations
}

#[test]
fn attack_dashboard_innerhtml_sinks_escape_every_data_field() {
    // Self-test: the scanner must catch a deliberately unescaped sink.
    let fake = "el.innerHTML = `<td>${c.world}</td>`;";
    let fake_hits = unescaped_sink_violations(fake);
    assert_eq!(
        fake_hits.len(),
        1,
        "el escáner de sinks no detecta una interpolación sin esc(): {fake_hits:?}"
    );

    let exprs = innerhtml_expressions(DASHBOARD_JS);
    assert!(
        exprs.len() >= 8,
        "se esperaban varios sinks innerHTML, encontrados {}",
        exprs.len()
    );

    let violations = unescaped_sink_violations(DASHBOARD_JS);
    assert!(
        violations.is_empty(),
        "VULN: campo controlado por datos interpolado en innerHTML sin esc(): {violations:#?}"
    );
}

#[test]
fn attack_dashboard_esc_escapes_all_html_metacharacters() {
    for mapping in [
        r#"'&':'&amp;'"#,
        r#"'<':'&lt;'"#,
        r#"'>':'&gt;'"#,
        r#""':'&quot;'"#,
        r#""'":'&#39;'"#,
    ] {
        assert!(
            DASHBOARD_JS.contains(mapping),
            "esc() no contiene el mapeo {mapping:?}"
        );
    }
    // No dangerous script-execution primitives in the shipped JS.
    for forbidden in ["eval(", "new Function", "document.write", "insertAdjacentHTML"] {
        assert!(
            !DASHBOARD_JS.contains(forbidden),
            "VULN: el dashboard usa {forbidden:?}"
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Browser security headers / CSP / clickjacking / cache
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_html_shell_sets_baseline_security_headers() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/", "");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");

    assert_eq!(
        header_value(&resp, "x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(&resp, "x-frame-options").as_deref(),
        Some("DENY")
    );
    assert_eq!(
        header_value(&resp, "referrer-policy").as_deref(),
        Some("no-referrer")
    );
    assert_eq!(
        header_value(&resp, "cache-control").as_deref(),
        Some("no-store")
    );
}

#[test]
fn attack_csp_disallows_unsafe_inline_and_restricts_framing() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/", "");
    let csp = header_value(&resp, "content-security-policy").expect("CSP ausente");
    let lower = csp.to_ascii_lowercase();

    // The app's only XSS defense is esc(); allowing arbitrary inline script turns
    // any missed escape into full token theft via sessionStorage.
    assert!(
        !lower.contains("script-src 'unsafe-inline'"),
        "VULN: CSP permite script inline arbitrario (script-src 'unsafe-inline'): {csp}"
    );
    for required in ["frame-ancestors 'none'", "object-src 'none'", "base-uri"] {
        assert!(
            lower.contains(required),
            "VULN: CSP sin directiva {required:?}: {csp}"
        );
    }
}

#[test]
fn attack_api_sets_nosniff_and_no_store() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get_auth(srv.port, "/api/history", "s3cr3t-token");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    assert_eq!(
        header_value(&resp, "x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(&resp, "cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(
        header_value(&resp, "referrer-policy").as_deref(),
        Some("no-referrer")
    );
}

#[test]
fn attack_cors_does_not_allow_cross_origin_reads() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get_auth(srv.port, "/api/history", "s3cr3t-token");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    let acao = header_value(&resp, "access-control-allow-origin");
    assert!(
        acao.is_none() || acao.as_deref() == Some("null"),
        "VULN: CORS permite leer datos cross-origin: {acao:?}"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// Token handling: query-string credential, brute force, fail-open, URL leakage
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_api_rejects_missing_or_wrong_bearer_token() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let missing = get(srv.port, "/api/history", "");
    assert_eq!(first_line(&missing), "HTTP/1.1 401 Unauthorized", "{missing}");
    assert_eq!(
        header_value(&missing, "www-authenticate").as_deref(),
        Some("Bearer")
    );
    let wrong = get_auth(srv.port, "/api/history", "nope");
    assert_eq!(first_line(&wrong), "HTTP/1.1 401 Unauthorized", "{wrong}");
    let ok = get_auth(srv.port, "/api/history", "s3cr3t-token");
    assert_eq!(first_line(&ok), "HTTP/1.1 200 OK", "{ok}");
}

#[test]
fn attack_token_must_not_be_accepted_from_url_query() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/api/history?token=s3cr3t-token", "");
    // A token in the URL leaks through browser history, screenshots, shell history,
    // reverse-proxy logs and monitoring; the panel itself encourages this usage.
    assert_eq!(
        first_line(&resp),
        "HTTP/1.1 401 Unauthorized",
        "VULN: el token se acepta por query string (?token=), filtrándose en URLs/historial/logs: {resp}"
    );
}

#[test]
fn attack_auth_has_bruteforce_protection() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let mut mitigated = false;
    for i in 0..64 {
        let resp = get_auth(srv.port, "/api/history", &format!("guess-{i}"));
        let status = first_line(&resp);
        if status.contains("429") || header_value(&resp, "retry-after").is_some() {
            mitigated = true;
        }
    }
    assert!(
        mitigated,
        "VULN: 64 intentos de token fallidos sin rate-limit, backoff ni bloqueo"
    );
}

#[test]
fn attack_data_api_fails_closed_when_no_token_configured() {
    let srv = start_web("", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/api/history", "");
    // metrics_auth_token defaults to empty -> all data endpoints answer unauthenticated.
    assert_eq!(
        first_line(&resp),
        "HTTP/1.1 401 Unauthorized",
        "VULN: sin token configurado la API de datos falla abierta (200 con datos): {resp}"
    );
}

#[test]
fn attack_rejects_dns_rebinding_via_untrusted_host_header() {
    let srv = start_web("", &[benign_record("scan-0001")]);
    // No Host allow-list: an attacker domain re-resolving to 127.0.0.1 becomes same-origin
    // and can read the panel when no token is configured (the default).
    let resp = send_raw_http(
        srv.port,
        "GET /api/history HTTP/1.1\r\nHost: attacker.example\r\nConnection: close\r\n\r\n",
    );
    let status = first_line(&resp);
    assert!(
        status.contains("421") || status.contains("400") || status.contains("403"),
        "VULN: Host no validado (DNS rebinding); respuesta a Host ajeno: {status}"
    );
}

#[test]
fn attack_root_shell_is_static_and_leaks_no_scan_data() {
    let srv = start_web("s3cr3t-token", &[malicious_record()]);
    let resp = get(srv.port, "/", "");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    assert_eq!(
        header_value(&resp, "content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    let body = body_of(&resp);
    assert_eq!(body, DASHBOARD_HTML, "el shell servido no es el HTML embebido");
    assert!(
        !body.contains("scan-0001") && !body.contains("onerror=alert(document.domain)"),
        "VULN: el shell sin autenticación incluye datos de escaneos"
    );
    assert!(
        !body.contains("s3cr3t-token"),
        "VULN: el shell incluye el token de autenticación"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// /health public endpoint
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_health_does_not_expose_scan_or_telemetry_without_auth() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/health", "");
    // /health es un liveness público: 200 minimal, sin TPS/MSPT/watch ni datos de escaneos.
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    let body = body_of(&resp);
    assert!(body.contains("\"status\":\"ok\""), "{body}");
    for sensitive in ["\"tps\"", "\"mspt\"", "\"watchRuns\"", "scan-0001"] {
        assert!(
            !body.contains(sensitive),
            "VULN: /health público expone {sensitive}: {body}"
        );
    }
}

#[test]
fn attack_health_response_sets_security_headers() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    let resp = get(srv.port, "/health", "");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    assert_eq!(
        header_value(&resp, "x-content-type-options").as_deref(),
        Some("nosniff"),
        "VULN: /health sin X-Content-Type-Options: nosniff"
    );
    assert_eq!(
        header_value(&resp, "cache-control").as_deref(),
        Some("no-store"),
        "VULN: /health sin Cache-Control: no-store (cacheable por intermediarios)"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// Data exposure: scan lookup / enumeration / exports
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_scan_lookup_supports_prefix_and_latest_enumeration() {
    let two = [
        benign_record("scan-0001"),
        benign_record("scan-0002"),
        benign_record("alpha-9"),
    ];
    let srv = start_web("s3cr3t-token", &two);

    let full = get_auth(srv.port, "/api/scan/scan-0001", "s3cr3t-token");
    assert_eq!(first_line(&full), "HTTP/1.1 200 OK", "{full}");

    // Any prefix unique enough resolves: allows blind id enumeration by any token holder.
    let prefix = get_auth(srv.port, "/api/scan/alph", "s3cr3t-token");
    assert_eq!(first_line(&prefix), "HTTP/1.1 200 OK", "{prefix}");

    // `latest` is a special alias, not an id.
    let latest = get_auth(srv.port, "/api/scan/latest", "s3cr3t-token");
    assert_eq!(first_line(&latest), "HTTP/1.1 200 OK", "{latest}");

    // Ambiguous prefixes are rejected (no data leak by ambiguity).
    let ambiguous = get_auth(srv.port, "/api/scan/scan-000", "s3cr3t-token");
    assert_eq!(
        first_line(&ambiguous),
        "HTTP/1.1 404 Not Found",
        "{ambiguous}"
    );

    // Unauthenticated lookup is refused.
    let anon = get(srv.port, "/api/scan/scan-0001", "");
    assert_eq!(first_line(&anon), "HTTP/1.1 401 Unauthorized", "{anon}");
}

#[test]
fn attack_scan_data_endpoints_emit_valid_escaped_json() {
    let two = [malicious_record(), {
        let mut r = benign_record("scan-0002");
        r.scan_type = "items".into();
        r
    }];
    let srv = start_web("s3cr3t-token", &two);
    for path in [
        "/api/overview",
        "/api/history",
        "/api/scan/scan-0001",
        "/api/clusters/scan-0001",
        "/api/diff?a=scan-0001&b=scan-0002",
    ] {
        let resp = get_auth(srv.port, path, "s3cr3t-token");
        assert_eq!(
            first_line(&resp),
            "HTTP/1.1 200 OK",
            "{path} -> {resp}"
        );
        let body = body_of(&resp);
        assert_valid_json_structure(body);
    }

    let scan = get_auth(srv.port, "/api/scan/scan-0001", "s3cr3t-token");
    let body = body_of(&scan);
    // Quotes/backslashes in data must be JSON-escaped, never break the document.
    assert!(body.contains(r#""scanId":"scan-0001""#), "{body}");
    assert!(
        body.contains(r#""detail":"=cmd|' /C calc'!A0""#),
        "detail no se serializó como string JSON: {body}"
    );
    assert!(body.contains(r#""target":"<img src=x onerror=alert(document.domain)>""#));
}

#[test]
fn attack_json_escape_keeps_control_bytes_inside_strings() {
    let payload = "a\u{0}b\u{1f}\"\\\n\r\t</script><img src=x onerror=alert(1)>";
    let escaped = json_escape(payload);
    assert!(
        !escaped.chars().any(|c| (c as u32) < 0x20),
        "VULN: json_escape deja bytes de control crudos: {escaped:?}"
    );
    let doc = format!("{{\"v\":\"{escaped}\"}}");
    assert_valid_json_structure(&doc);
    // `</script>` is not special in application/json, but must not break JSON either.
    assert!(doc.ends_with("\"}"), "documento JSON truncado: {doc}");
}

// ─────────────────────────────────────────────────────────────────────────────
// CSV export: formula injection, quoting, Content-Disposition
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_csv_neutralizes_formula_injection_variants() {
    let formulas = [
        "=1+1",
        "+1+1",
        "-1+1",
        "@SUM(A1)",
        "\t=1+1",
        "   =1+1",
        "\n=1+1",
        "\r=1+1",
    ];
    let findings: Vec<HealthFinding> = formulas
        .iter()
        .enumerate()
        .map(|(i, f)| HealthFinding {
            severity: "CRITICAL".into(),
            category: "cat".into(),
            world: "world".into(),
            cx: i as i32,
            cz: 0,
            x: Some(0),
            y: Some(0),
            z: Some(0),
            nbt_bytes: 1,
            risk_score: 1.0,
            detail: (*f).to_string(),
        })
        .collect();
    let rec = ScanRecord {
        scan_id: "csv-0001".into(),
        scan_type: "health".into(),
        findings,
        ..Default::default()
    };
    let csv = exporter::to_csv(&rec);

    // Each neutralized detail must be prefixed with an apostrophe (then quoted if
    // it contains a newline). What must never happen is a cell starting with a
    // formula trigger.
    assert!(csv.contains("'=1+1"), "sin neutralizar '=': {csv}");
    assert!(csv.contains("'+1+1"), "sin neutralizar '+': {csv}");
    assert!(csv.contains("'-1+1"), "sin neutralizar '-': {csv}");
    assert!(csv.contains("'@SUM(A1)"), "sin neutralizar '@': {csv}");
    assert!(csv.contains("'\t=1+1"), "sin neutralizar TAB+'=': {csv}");
    assert!(csv.contains("'   =1+1"), "sin neutralizar espacios+'=': {csv}");
    assert!(csv.contains("'\n=1+1"), "sin neutralizar \\n+'=': {csv}");
    assert!(csv.contains("'\r=1+1"), "sin neutralizar \\r+'=': {csv}");

    // No raw formula trigger right after the `riskScore,` column separator.
    for raw in ["=1+1", "+1+1", "-1+1", "@SUM(A1)"] {
        assert!(
            !csv.contains(&format!(",{raw}")),
            "VULN: celda CSV comienza con fórmula: {raw} en {csv}"
        );
    }
}

#[test]
fn attack_csv_export_via_http_is_attachment_and_quotes_cells() {
    let srv = start_web("s3cr3t-token", &[malicious_record()]);
    let resp = get_auth(srv.port, "/api/scan/scan-0001.csv", "s3cr3t-token");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");
    assert_eq!(
        header_value(&resp, "content-type").as_deref(),
        Some("text/csv; charset=utf-8")
    );
    let cd = header_value(&resp, "content-disposition").expect("Content-Disposition ausente");
    assert!(
        cd.starts_with("attachment;"),
        "VULN: CSV servido inline (XSS/navegación si se confía en el tipo): {cd}"
    );
    let body = body_of(&resp);
    // Malicious kind starts with '=' and contains commas/quotes: must be neutralized+quoted.
    assert!(
        body.contains("'=HYPERLINK(\"\"http://evil/\"\",\"\"x\"\")"),
        "VULN: inyección de fórmula CSV no neutralizada: {body}"
    );
}

#[test]
fn attack_content_disposition_resists_header_injection() {
    let mut rec = malicious_record();
    rec.scan_id = "evil-name".into();
    rec.scan_type = "t\"\r\nX-Injected: yes".into();
    let srv = start_web("s3cr3t-token", &[rec]);

    let resp = get_auth(srv.port, "/api/scan/evil-name.csv", "s3cr3t-token");
    assert_eq!(first_line(&resp), "HTTP/1.1 200 OK", "{resp}");

    let head = resp.split_once("\r\n\r\n").map(|(h, _)| h).unwrap_or("");
    assert!(
        !head
            .lines()
            .any(|l| l.to_ascii_lowercase().starts_with("x-injected:")),
        "VULN: inyección de cabecera vía scan_type en Content-Disposition: {head}"
    );

    let cd = header_value(&resp, "content-disposition").expect("Content-Disposition ausente");
    let name = cd
        .split_once("filename=\"")
        .and_then(|(_, rest)| rest.split_once('"').map(|(n, _)| n))
        .expect("filename ausente");
    assert!(
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
        "VULN: filename con caracteres peligrosos: {name:?}"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// Prometheus label injection (shared world names also reach /metrics)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_prometheus_labels_reject_carriage_return() {
    let mut d = MetricsData::default();
    d.watch_max_score.insert("world\rX-Evil: yes".into(), 1.0);
    let data = Arc::new(Mutex::new(d));
    let out = metrics::render_prometheus(&data);
    assert!(
        !out.contains('\r'),
        "VULN: prom_label no escapa '\\r' (inyección de línea/etiqueta): {out:?}"
    );
}

#[test]
fn attack_prometheus_labels_escape_newline_quote_backslash() {
    let mut d = MetricsData::default();
    d.watch_max_score
        .insert("a\"b\\c\nd".into(), 1.0);
    let data = Arc::new(Mutex::new(d));
    let out = metrics::render_prometheus(&data);
    assert!(out.contains("world=\"a\\\"b\\\\c\\nd\""), "{out}");
}

// ─────────────────────────────────────────────────────────────────────────────
// CSRF / method surface
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn attack_api_is_get_only_and_rejects_state_changing_methods() {
    let srv = start_web("s3cr3t-token", &[benign_record("scan-0001")]);
    for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        let req = format!(
            "{method} /api/history HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(srv.port, &req);
        assert!(
            first_line(&resp).starts_with("HTTP/1.1 405 "),
            "VULN: {method} no rechazado: {}",
            first_line(&resp)
        );
    }
}
