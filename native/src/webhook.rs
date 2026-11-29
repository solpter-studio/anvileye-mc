use crate::model::{json_escape, ChunkRecord, ScanRecord};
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
        sb.push_str(&format!("\"deltaScore\":{d:.2},"));
    }
    sb.push_str("\"hotspot\":");
    match hotspot {
        None => sb.push_str("null"),
        Some(h) => sb.push_str(&format!(
            "{{\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"score\":{:.2},\"entities\":{},\"tiles\":{},\"hoppers\":{},\"spawners\":{}}}",
            json_escape(&h.world),
            h.x,
            h.z,
            h.score,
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
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "solo http:// se envía directo por TcpStream".to_string())?;

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    let (host, port): (&str, u16) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h,
            p.parse::<u16>()
                .map_err(|_| format!("puerto inválido en URL: {authority}"))?,
        ),
        None => (authority, 80),
    };

    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS/dirección inválida ({host}:{port}): {e}"))?
        .next()
        .ok_or_else(|| format!("sin direcciones para {host}:{port}"))?;

    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .map_err(|e| format!("conexión fallida a {host}:{port}: {e}"))?;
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

    let mut resp = [0u8; 512];
    let n = stream
        .read(&mut resp)
        .map_err(|e| format!("error leyendo respuesta: {e}"))?;
    let head = String::from_utf8_lossy(&resp[..n]);
    let status_line = head.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("respuesta HTTP inválida: {status_line}"))?;

    Ok(code)
}
