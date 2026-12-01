use crate::analysis;
use crate::exporter;
use crate::metrics::MetricsData;
use crate::model::{finite_or_zero, json_escape, ScanRecord};

pub fn render_overview_json(d: &MetricsData) -> String {
    let total_scans: u64 = d.scans_by_type.values().sum();
    let last_id = d
        .recent_scans
        .last()
        .map(|r| r.scan_id.as_str())
        .unwrap_or("");
    let mut sb = String::with_capacity(512);
    sb.push_str(&format!(
        "{{\"version\":\"{}\",\"engine\":\"rust\",\"tps\":{:.2},\"mspt\":{:.2},\"totalScans\":{},\"watchRuns\":{},\"watchAlerts\":{},\"lastScanId\":\"{}\",\"tpsHistory\":[",
        env!("CARGO_PKG_VERSION"),
        d.tps,
        d.mspt,
        total_scans,
        d.watch_runs,
        d.watch_alerts,
        json_escape(last_id)
    ));
    for (i, (tps, mspt)) in d.tps_history.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!("[{tps:.2},{mspt:.2}]"));
    }
    sb.push_str("],\"watchWorlds\":{");
    for (i, (w, sc)) in d.watch_max_score.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        let ent = d.watch_entities.get(w).copied().unwrap_or(0);
        let tiles = d.watch_tiles.get(w).copied().unwrap_or(0);
        sb.push_str(&format!(
            "\"{}\":{{\"maxScore\":{:.2},\"entities\":{},\"tiles\":{}}}",
            json_escape(w),
            finite_or_zero(*sc),
            ent,
            tiles
        ));
    }
    sb.push_str("}}");
    sb
}

pub fn render_history_json(scans: &[ScanRecord]) -> String {
    let mut sb = String::with_capacity(512);
    sb.push('[');
    for (i, r) in scans.iter().rev().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"scanId\":\"{}\",\"type\":\"{}\",\"target\":\"{}\",\"timestampMs\":{},\"worlds\":[",
            json_escape(&r.scan_id),
            json_escape(&r.scan_type),
            json_escape(&r.target_label),
            r.timestamp_ms
        ));
        for (wi, w) in r.worlds.iter().enumerate() {
            if wi > 0 {
                sb.push(',');
            }
            sb.push('"');
            sb.push_str(&json_escape(w));
            sb.push('"');
        }
        sb.push_str(&format!(
            "],\"chunksScanned\":{},\"durationMs\":{},\"total\":{},\"containers\":{},\"findings\":{}}}",
            r.chunks_scanned,
            r.duration_ms,
            r.total,
            r.containers.len(),
            r.findings.len()
        ));
    }
    sb.push(']');
    sb
}

pub fn find_scan<'a>(scans: &'a [ScanRecord], id: &str) -> Option<&'a ScanRecord> {
    let key = id.trim();
    if key.is_empty() {
        return None;
    }
    if key.eq_ignore_ascii_case("latest") {
        return scans.last();
    }
    let needle = key.to_ascii_lowercase();
    let mut prefix_match: Option<&ScanRecord> = None;
    let mut ambiguous = false;
    for r in scans.iter().rev() {
        let rid = r.scan_id.to_ascii_lowercase();
        if rid == needle {
            return Some(r);
        }
        if rid.starts_with(&needle) {
            if prefix_match.is_some() {
                ambiguous = true;
            } else {
                prefix_match = Some(r);
            }
        }
    }
    if ambiguous {
        None
    } else {
        prefix_match
    }
}

pub fn render_scan_json(r: &ScanRecord) -> String {
    exporter::to_json(r)
}

pub fn render_scan_csv(r: &ScanRecord) -> String {
    exporter::to_csv(r)
}

pub fn render_clusters_json(r: &ScanRecord) -> String {
    let clusters = analysis::find_clusters(r, 0.0001);
    let mut sb = String::with_capacity(256);
    sb.push_str(&format!(
        "{{\"scanId\":\"{}\",\"type\":\"{}\",\"clusters\":[",
        json_escape(&r.scan_id),
        json_escape(&r.scan_type)
    ));
    for (i, c) in clusters.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"world\":\"{}\",\"chunks\":{},\"totalValue\":{:.2},\"peakX\":{},\"peakZ\":{},\"minX\":{},\"maxX\":{},\"minZ\":{},\"maxZ\":{},\"entities\":{},\"tiles\":{},\"hoppers\":{},\"spawners\":{}}}",
            json_escape(&c.world),
            c.chunk_count,
            finite_or_zero(c.total_value),
            c.peak_x,
            c.peak_z,
            c.min_x,
            c.max_x,
            c.min_z,
            c.max_z,
            c.entities,
            c.tiles,
            c.hoppers,
            c.spawners
        ));
    }
    sb.push_str("]}");
    sb
}

pub fn render_diff_json(a: &ScanRecord, b: &ScanRecord) -> Result<String, String> {
    let rep = analysis::diff_records(a, b)?;
    let mut sb = String::with_capacity(512);
    sb.push_str(&format!(
        "{{\"idA\":\"{}\",\"idB\":\"{}\",\"type\":\"{}\",\"totalA\":{},\"totalB\":{},\"deltaTotal\":{},\"entDelta\":{},\"tileDelta\":{},\"entityDeltas\":[",
        json_escape(&a.scan_id),
        json_escape(&b.scan_id),
        json_escape(&a.scan_type),
        rep.total_a,
        rep.total_b,
        rep.delta_total,
        rep.ent_delta,
        rep.tile_delta
    ));
    for (i, (k, va, vb, d)) in rep.entity_deltas.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"name\":\"{}\",\"before\":{},\"after\":{},\"delta\":{}}}",
            json_escape(k),
            va,
            vb,
            d
        ));
    }
    sb.push_str("],\"tileDeltas\":[");
    for (i, (k, va, vb, d)) in rep.tile_deltas.iter().enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"name\":\"{}\",\"before\":{},\"after\":{},\"delta\":{}}}",
            json_escape(k),
            va,
            vb,
            d
        ));
    }
    sb.push_str("],\"chunkDeltas\":[");
    for (i, c) in rep.chunk_deltas.iter().take(100).enumerate() {
        if i > 0 {
            sb.push(',');
        }
        sb.push_str(&format!(
            "{{\"world\":\"{}\",\"chunkX\":{},\"chunkZ\":{},\"before\":{:.2},\"after\":{:.2},\"delta\":{:.2},\"entDelta\":{},\"tileDelta\":{}}}",
            json_escape(&c.world),
            c.x,
            c.z,
            finite_or_zero(c.before),
            finite_or_zero(c.after),
            finite_or_zero(c.delta),
            c.ent_delta,
            c.tile_delta
        ));
    }
    sb.push_str("]}");
    Ok(sb)
}

/// Dashboard HTML embebido (se compila dentro del binario con `include_str!`).
pub const DASHBOARD_HTML: &str = include_str!("dashboard.html");

/// JS estático del dashboard, servido en `/dashboard.js` para permitir CSP `script-src 'self'`.
pub const DASHBOARD_JS: &str = include_str!("dashboard.js");
