use crate::model::{json_escape, ScanRecord};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Exporta un ScanRecord a JSON o CSV directamente desde Rust.
pub fn export_record(record: &ScanRecord, format: &str, dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("no se pudo crear directorio: {e}"))?;

    let is_csv = if format.eq_ignore_ascii_case("csv") {
        true
    } else if format.is_empty() || format.eq_ignore_ascii_case("json") {
        false
    } else {
        return Err(format!("formato no soportado: {format}"));
    };
    let ext = if is_csv { "csv" } else { "json" };
    let file = dir.join(format!("{}-{}.{}", record.scan_id, record.scan_type, ext));
    let payload = if is_csv {
        to_csv(record)
    } else {
        to_json(record)
    };

    fs::write(&file, payload).map_err(|e| format!("no se pudo escribir archivo: {e}"))?;
    Ok(file)
}

pub fn to_json(r: &ScanRecord) -> String {
    let mut sb = String::with_capacity(512);
    sb.push('{');
    sb.push_str(&format!("\"scanId\":\"{}\",", json_escape(&r.scan_id)));
    sb.push_str(&format!("\"type\":\"{}\",", json_escape(&r.scan_type)));
    sb.push_str(&format!("\"target\":\"{}\",", json_escape(&r.target_label)));
    sb.push_str(&format!("\"timestampMs\":{},", r.timestamp_ms));
    sb.push_str(&format!(
        "\"world\":\"{}\",",
        json_escape(&r.worlds.join(", "))
    ));
    sb.push_str("\"worlds\":[");
    for (i, w) in r.worlds.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push('"');
        sb.push_str(&json_escape(w));
        sb.push('"');
    }
    sb.push_str("],");
    sb.push_str(&format!("\"radius\":{},", r.radius));
    sb.push_str(&format!("\"chunksScanned\":{},", r.chunks_scanned));
    sb.push_str(&format!("\"chunksSkipped\":{},", r.chunks_skipped));
    sb.push_str(&format!("\"durationMs\":{},", r.duration_ms));
    sb.push_str(&format!("\"total\":{},", r.total));

    sb.push_str("\"nearest\":");
    match &r.nearest {
        None => sb.push_str("null"),
        Some(n) => sb.push_str(&format!(
            "{{\"world\":\"{}\",\"x\":{},\"y\":{},\"z\":{}}}",
            json_escape(&n.world),
            n.x,
            n.y,
            n.z
        )),
    }
    sb.push(',');

    append_map(&mut sb, "entityTotals", &r.entity_totals);
    sb.push(',');
    append_map(&mut sb, "tileTotals", &r.tile_totals);
    sb.push(',');

    sb.push_str("\"chunks\":[");
    for (i, c) in r.chunks.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"count\":{},\"score\":{:.2},\"entities\":{},\"tiles\":{},\"hoppers\":{},\"spawners\":{}}}",
            json_escape(&c.world),
            c.x,
            c.z,
            c.count,
            c.score,
            c.entities,
            c.tiles,
            c.hoppers,
            c.spawners
        ));
    }
    sb.push_str("]");
    if !r.containers.is_empty() {
        sb.push_str(",\"containers\":[");
        for (i, h) in r.containers.iter().enumerate() {
            if i > 0 {
                sb.push(',');
            }
            sb.push_str(&format!(
                "{{\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"x\":{},\"y\":{},\"z\":{},\"kind\":\"{}\",\"count\":{},\"nestedCount\":{}}}",
                json_escape(&h.world),
                h.cx,
                h.cz,
                h.x,
                h.y,
                h.z,
                json_escape(&h.kind),
                h.count,
                h.nested_count
            ));
        }
        sb.push(']');
    }
    if !r.findings.is_empty() {
        sb.push_str(",\"findings\":[");
        for (i, f) in r.findings.iter().enumerate() {
            if i > 0 {
                sb.push(',');
            }
            sb.push_str(&format!(
                "{{\"severity\":\"{}\",\"category\":\"{}\",\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"nbtBytes\":{},\"riskScore\":{:.2},\"detail\":\"{}\"}}",
                json_escape(&f.severity),
                json_escape(&f.category),
                json_escape(&f.world),
                f.cx,
                f.cz,
                f.nbt_bytes,
                f.risk_score,
                json_escape(&f.detail)
            ));
        }
        sb.push(']');
    }
    sb.push('}');
    sb
}

fn append_map(sb: &mut String, name: &str, map: &BTreeMap<String, i64>) {
    sb.push('"');
    sb.push_str(name);
    sb.push_str("\":{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push('"');
        sb.push_str(&json_escape(k));
        sb.push_str("\":");
        sb.push_str(&v.to_string());
    }
    sb.push('}');
}

pub fn to_csv(r: &ScanRecord) -> String {
    let mut sb = String::with_capacity(256);
    sb.push_str("world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners\n");
    for c in &r.chunks {
        sb.push_str(&format!(
            "{},{},{},{},{:.2},{},{},{},{}\n",
            csv_cell(&c.world),
            c.x,
            c.z,
            c.count,
            c.score,
            c.entities,
            c.tiles,
            c.hoppers,
            c.spawners
        ));
    }
    sb
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}
