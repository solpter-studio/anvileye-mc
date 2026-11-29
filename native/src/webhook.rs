use crate::model::{finite_or_zero, json_escape, ChunkRecord, ScanRecord};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub fn build_alert_payload(
    alert_type: &str,
    summary: &str,
    result: &ScanRecord,
    hotspot: Option<&ChunkRecord>,
    delta_score: Option<f64>,
) -> String {
    let mut sb = String::with_capacity(384);
    sb.push('{');
    sb.push_str(&format!("\"content\":\"{}\",", json_escape(summary)));
    sb.push_str("\"source\":\"RustScan\",");
    sb.push_str(&format!("\"alertType\":\"{}\",", json_escape(alert_type)));
    sb.push_str(&format!("\"scanId\":\"{}\",", json_escape(&result.scan_id)));
    sb.push_str("\"worlds\":[");
    for (i, w) in result.worlds.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push('"');
        sb.push_str(&json_escape(w));
        sb.push('"');
    }
    sb.push_str("],");
    sb.push_str(&format!("\"totalEntities\":{},", result.total));
    sb.push_str(&format!("\"chunksScanned\":{},", result.chunks_scanned));
    if let Some(d) = delta_score {
        sb.push_str(&format!("\"deltaScore\":{:.2},", finite_or_zero(d)));
    }
    sb.push_str("\"hotspot\":");
    match hotspot {
        None => sb.push_str("null"),
        Some(h) => sb.push_str(&format!(
            "{{\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"score\":{:.2},\"entities\":{},\"tiles\":{},\"hoppers\":{},\"spawners\":{}}}",
            json_escape(&h.world),
            h.x,
            h.z,
            finite_or_zero(h.score),
            h.entities,
            h.tiles,
            h.hoppers,
            h.spawners
        )),
    }
    sb.push('}');
    sb
}

/// Envía un HTTP/1.1 POST JSON directamente desde Rust (std::net::TcpStream)
/// para URLs `http://`. Devuelve el código HTTP recibido.
pub fn send_http_post(url: &str, json_body: &str) -> Result<u16, String> {
    if url.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err("URL de webhook contiene espacios o caracteres de control".to_string());
    }
    let no_frag = url.split('#').next().unwrap_or(url);
    if no_frag.len() < 7 || !no_frag[..7].eq_ignore_ascii_case("http://") {
        return Err("solo http:// se envía directo por TcpStream".to_string());
    }
    let rest = &no_frag[7..];

    let (authority, path): (&str, String) = match rest.find(['/', '?']) {
        Some(idx) if rest.as_bytes()[idx] == b'?' => (&rest[..idx], format!("/{}", &rest[idx..])),
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("autoridad inválida en URL de webhook".to_string());
    }

    let (host, port): (&str, u16) = if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .ok_or_else(|| format!("IPv6 inválido en URL: {authority}"))?;
        let ipv6_host = &after_open[..close];
        let tail = &after_open[close + 1..];
        let p = if let Some(pstr) = tail.strip_prefix(':') {
            pstr.parse::<u16>()
                .map_err(|_| format!("puerto inválido en URL: {authority}"))?
        } else if tail.is_empty() {
            80
        } else {
            return Err(format!("autoridad IPv6 inválida en URL: {authority}"));
        };
        (ipv6_host, p)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (
            h,
            p.parse::<u16>()
                .map_err(|_| format!("puerto inválido en URL: {authority}"))?,
        )
    } else {
        (authority, 80)
    };
    if host.is_empty() {
        return Err("host vacío en URL de webhook".to_string());
    }

    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS/dirección inválida ({host}:{port}): {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("sin direcciones para {host}:{port}"));
    }

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut stream_opt = None;
    let mut last_err = String::new();
    for addr in addrs {
        let rem = deadline.saturating_duration_since(std::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&addr, rem.min(Duration::from_secs(2))) {
            Ok(s) => {
                stream_opt = Some(s);
                break;
            }
            Err(e) => last_err = format!("{addr}: {e}"),
        }
    }
    let mut stream = stream_opt
        .ok_or_else(|| format!("conexión fallida a {host}:{port}: {last_err}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let req = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: {authority}\r\n\
         User-Agent: RustScan/{}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {json_body}",
        env!("CARGO_PKG_VERSION"),
        json_body.len()
    );

    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("error escribiendo request: {e}"))?;
    let _ = stream.flush();

    let mut resp_buf = Vec::with_capacity(256);
    let mut chunk = [0u8; 256];
    let read_deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if resp_buf.contains(&b'\n') || resp_buf.len() >= 1024 {
            break;
        }
        let rem = read_deadline.saturating_duration_since(std::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        let _ = stream.set_read_timeout(Some(rem));
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => resp_buf.extend_from_slice(&chunk[..n]),
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("error leyendo respuesta: {e}")),
        }
    }
    let head = String::from_utf8_lossy(&resp_buf);
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.starts_with("HTTP/") {
        return Err(format!("respuesta HTTP inválida: {status_line}"));
    }
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|c| (100..=599).contains(c))
        .ok_or_else(|| format!("respuesta HTTP inválida: {status_line}"))?;

    Ok(code)
}

/// Formatea la línea TSV de resultado tras ejecutar `send_http_post` fuera del mutex `ENGINE`.
pub fn format_http_delivery(url: &str, payload: &str) -> String {
    match send_http_post(url, payload) {
        Ok(code) if (200..300).contains(&code) => {
            format!("INFO\tWebhook enviado (HTTP {code})\n")
        }
        Ok(code) => format!("WARN\tWebhook respondió HTTP {code}\n"),
        Err(e) => format!(
            "WARN\tWebhook falló: {}\n",
            crate::model::clean_tsv(&e)
        ),
    }
}
