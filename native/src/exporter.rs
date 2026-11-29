use crate::model::{finite_or_zero, is_safe_token, json_escape, ScanRecord};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Exporta un ScanRecord a JSON o CSV directamente desde Rust.
pub fn export_record(record: &ScanRecord, format: &str, dir: &Path) -> Result<PathBuf, String> {
    if !is_safe_token(&record.scan_id) || !is_safe_token(&record.scan_type) {
        return Err("identificador de escaneo inválido para exportar".to_string());
    }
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
            finite_or_zero(c.score),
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
            let opt_i32 = |v: Option<i32>| -> String {
                match v {
                    Some(n) => n.to_string(),
                    None => "null".to_string(),
                }
            };
            sb.push_str(&format!(
                "{{\"severity\":\"{}\",\"category\":\"{}\",\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"x\":{},\"y\":{},\"z\":{},\"nbtBytes\":{},\"riskScore\":{:.2},\"detail\":\"{}\"}}",
                json_escape(&f.severity),
                json_escape(&f.category),
                json_escape(&f.world),
                f.cx,
                f.cz,
                opt_i32(f.x),
                opt_i32(f.y),
                opt_i32(f.z),
                f.nbt_bytes,
                finite_or_zero(f.risk_score),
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
    if matches!(r.scan_type.as_str(), "items" | "players") && !r.containers.is_empty() {
        sb.push_str("world,chunkX,chunkZ,x,y,z,kind,count,nestedCount\n");
        for h in &r.containers {
            sb.push_str(&format!(
                "{},{},{},{},{},{},{},{},{}\n",
                csv_cell(&h.world),
                h.cx,
                h.cz,
                h.x,
                h.y,
                h.z,
                csv_cell(&h.kind),
                h.count,
                h.nested_count
            ));
        }
        return sb;
    }
    if matches!(r.scan_type.as_str(), "health" | "audit") && !r.findings.is_empty() {
        sb.push_str("severity,category,world,chunkX,chunkZ,x,y,z,nbtBytes,riskScore,detail\n");
        for f in &r.findings {
            let sx = f.x.map(|v| v.to_string()).unwrap_or_default();
            let sy = f.y.map(|v| v.to_string()).unwrap_or_default();
            let sz = f.z.map(|v| v.to_string()).unwrap_or_default();
            sb.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{:.2},{}\n",
                csv_cell(&f.severity),
                csv_cell(&f.category),
                csv_cell(&f.world),
                f.cx,
                f.cz,
                sx,
                sy,
                sz,
                f.nbt_bytes,
                finite_or_zero(f.risk_score),
                csv_cell(&f.detail)
            ));
        }
        return sb;
    }

    sb.push_str("world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners\n");
    for c in &r.chunks {
        sb.push_str(&format!(
            "{},{},{},{},{:.2},{},{},{},{}\n",
            csv_cell(&c.world),
            c.x,
            c.z,
            c.count,
            finite_or_zero(c.score),
            c.entities,
            c.tiles,
            c.hoppers,
            c.spawners
        ));
    }
    sb
}

fn csv_cell(s: &str) -> String {
    // Neutraliza CSV Formula Injection (Excel/Calc) en celdas de texto que comienzan con =, +, -, @, \t, \r, \n o espacios + fórmula.
    let neutralized;
    let first_dangerous = s
        .as_bytes()
        .first()
        .is_some_and(|b| matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n'));
    let trimmed_dangerous = s
        .trim_start()
        .as_bytes()
        .first()
        .is_some_and(|b| matches!(b, b'=' | b'+' | b'-' | b'@'));
    let val = if first_dangerous || trimmed_dangerous {
        neutralized = format!("'{s}");
        neutralized.as_str()
    } else {
        s
    };
    if val.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", val.replace('"', "\"\""))
    } else {
        val.to_string()
    }
}
