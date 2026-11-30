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

pub const DASHBOARD_HTML: &str = r##"<!DOCTYPE html>
<html lang="es">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>RustScan Dashboard</title>
<style>
:root{--bg:#0b0f17;--card:#131a26;--border:#233046;--fg:#e6edf7;--muted:#8b9bb4;--accent:#38bdf8;--ok:#34d399;--warn:#fbbf24;--crit:#f87171}
*{box-sizing:border-box;margin:0;padding:0}
body{background:var(--bg);color:var(--fg);font:14px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
header{display:flex;flex-wrap:wrap;gap:12px;align-items:center;justify-content:space-between;padding:14px 20px;background:var(--card);border-bottom:1px solid var(--border)}
.brand{display:flex;align-items:center;gap:10px;font-weight:700;font-size:17px}
.badge{background:#1e293b;color:var(--accent);border:1px solid var(--border);padding:2px 8px;border-radius:999px;font-size:12px}
.pills{display:flex;flex-wrap:wrap;gap:8px;align-items:center}
.pill{background:#0f172a;border:1px solid var(--border);padding:4px 10px;border-radius:8px;font-size:12px}
.pill b{color:var(--ok)}
.toolbar{display:flex;flex-wrap:wrap;gap:8px;align-items:center;padding:12px 20px;border-bottom:1px solid var(--border);background:#0f1520}
select,input,button{background:#162032;color:var(--fg);border:1px solid var(--border);border-radius:6px;padding:6px 10px;font-size:13px}
button{cursor:pointer}
button:hover{border-color:var(--accent)}
button.primary{background:#0284c7;border-color:#0284c7;color:#fff}
nav{display:flex;gap:4px;padding:10px 20px 0;border-bottom:1px solid var(--border)}
.tab{padding:8px 14px;border:1px solid transparent;border-bottom:none;border-radius:8px 8px 0 0;background:transparent;color:var(--muted);cursor:pointer}
.tab.active{background:var(--card);border-color:var(--border);color:var(--fg);font-weight:600}
main{padding:18px 20px;max-width:1400px;margin:0 auto}
.panel{display:none;background:var(--card);border:1px solid var(--border);border-radius:10px;padding:16px}
.panel.active{display:block}
.grid-meta{display:flex;flex-wrap:wrap;gap:10px;align-items:center;justify-content:space-between;margin-bottom:10px}
#heatmapWrap{position:relative;overflow:hidden;border:1px solid var(--border);border-radius:8px;background:#080c12;height:480px}
canvas#heatmap{width:100%;height:100%;display:block;cursor:grab}
canvas#heatmap:active{cursor:grabbing}
#tip{position:absolute;pointer-events:none;background:#0f172aee;border:1px solid var(--accent);padding:6px 10px;border-radius:6px;font-size:12px;display:none;white-space:pre}
table{width:100%;border-collapse:collapse;margin-top:10px;font-size:13px}
th,td{padding:8px 10px;border-bottom:1px solid var(--border);text-align:left}
th{color:var(--muted);font-weight:600}
tr:hover td{background:#182234}
.sev{padding:2px 7px;border-radius:5px;font-size:11px;font-weight:700}
.sev.CRITICAL{background:#450a0a;color:var(--crit);border:1px solid #7f1d1d}
.sev.WARN{background:#451a03;color:var(--warn);border:1px solid #78350f}
.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(270px,1fr));gap:12px;margin-top:10px}
.card{background:#0f1623;border:1px solid var(--border);border-radius:8px;padding:12px}
.card h4{margin-bottom:6px;color:var(--accent)}
.muted{color:var(--muted);font-size:12px}
.toast{position:fixed;bottom:16px;right:16px;background:#0284c7;color:#fff;padding:8px 14px;border-radius:8px;font-size:13px;opacity:0;transition:opacity .2s;pointer-events:none}
.toast.show{opacity:1}
#spark{width:140px;height:28px;background:#090d14;border:1px solid var(--border);border-radius:6px}
</style>
</head>
<body>
<header>
  <div class="brand">RustScan <span class="badge" id="ver">v1.0.0</span><span class="badge">Rust Engine</span></div>
  <div class="pills">
    <div class="pill">TPS: <b id="tps">--</b></div>
    <div class="pill">MSPT: <b id="mspt">--</b> ms</div>
    <canvas id="spark" width="140" height="28" title="TPS últimos 60s"></canvas>
    <div class="pill">Escaneos: <b id="scans">0</b></div>
    <div class="pill">Watch: <b id="watch">0/0</b></div>
  </div>
</header>
<div class="toolbar">
  <label class="muted">Escaneo:</label>
  <select id="scanSel"></select>
  <select id="worldSel"></select>
  <button id="refreshBtn" class="primary">Actualizar</button>
  <button id="autoBtn">Auto: ON</button>
  <button id="dlJson">Descargar JSON</button>
  <button id="dlCsv">Descargar CSV</button>
</div>
<nav>
  <button class="tab active" data-tab="heatmap">Heatmap 2D</button>
  <button class="tab" data-tab="containers">Ítems &amp; Jugadores</button>
  <button class="tab" data-tab="findings">Salud &amp; Auditoría</button>
  <button class="tab" data-tab="clusters">Clusters</button>
  <button class="tab" data-tab="diff">Diff</button>
</nav>
<main>
  <section class="panel active" id="p-heatmap">
    <div class="grid-meta">
      <div id="scanInfo" class="muted">Cargando...</div>
      <div style="display:flex;gap:6px">
        <button id="zoomIn">+</button>
        <button id="zoomOut">-</button>
        <button id="zoomReset">Centrar</button>
      </div>
    </div>
    <div id="heatmapWrap">
      <canvas id="heatmap"></canvas>
      <div id="tip"></div>
    </div>
    <div class="muted" style="margin-top:8px">Arrastra para mover · Rueda para zoom · Click en un chunk para copiar <code>/tp</code></div>
  </section>

  <section class="panel" id="p-containers">
    <div class="grid-meta">
      <input id="contFilter" placeholder="Filtrar contenedor o jugador..." style="min-width:260px"/>
      <span id="contCount" class="muted"></span>
    </div>
    <table>
      <thead><tr><th>Ubicación</th><th>Tipo / Jugador</th><th>Total</th><th>En shulker/bundle</th><th>Acción</th></tr></thead>
      <tbody id="contBody"></tbody>
    </table>
  </section>

  <section class="panel" id="p-findings">
    <div class="grid-meta">
      <div style="display:flex;gap:8px;align-items:center">
        <select id="sevFilter"><option value="ALL">Todas las severidades</option><option value="CRITICAL">CRITICAL</option><option value="WARN">WARN</option></select>
        <input id="findFilter" placeholder="Filtrar detalle o categoría..." style="min-width:240px"/>
      </div>
      <span id="findCount" class="muted"></span>
    </div>
    <table>
      <thead><tr><th>Sev</th><th>Categoría</th><th>Chunk</th><th>Riesgo</th><th>Detalle</th><th>Acción</th></tr></thead>
      <tbody id="findBody"></tbody>
    </table>
  </section>

  <section class="panel" id="p-clusters">
    <div id="clusterMeta" class="muted"></div>
    <div id="clusterCards" class="cards"></div>
  </section>

  <section class="panel" id="p-diff">
    <div class="grid-meta">
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center">
        <label class="muted">Base (A):</label><select id="diffA"></select>
        <label class="muted">Actual (B):</label><select id="diffB"></select>
        <button id="runDiff" class="primary">Comparar</button>
      </div>
    </div>
    <div id="diffOut" style="margin-top:12px" class="muted">Elige dos escaneos del mismo tipo para comparar.</div>
  </section>
</main>
<div class="toast" id="toast"></div>
<div id="authModal" style="display:none;position:fixed;inset:0;background:rgba(5,8,16,.86);z-index:50;align-items:center;justify-content:center">
  <div style="background:#111827;border:1px solid #1f2937;border-radius:12px;padding:24px;width:min(420px,92vw)">
    <h3 style="margin:0 0 8px;color:#fb923c">RustScan — Auth Token</h3>
    <p class="muted" style="margin:0 0 14px;font-size:13px">Introduce el valor de <code>metrics.auth-token</code> de <code>config.yml</code> (se guarda solo en esta pestaña).</p>
    <input id="tokInput" type="password" placeholder="auth-token" style="width:100%;margin-bottom:12px">
    <div style="display:flex;justify-content:flex-end;gap:8px">
      <button id="tokSave" class="primary">Acceder</button>
    </div>
  </div>
</div>
<script>
// Extrae ?token= sin convertir '+' en espacio (Base64), lo guarda en sessionStorage y limpia la URL.
function readRawToken(){
  const m = location.search.match(/(?:^|[?&])token=([^&]*)/);
  if(!m) return '';
  try { return decodeURIComponent(m[1]); } catch { return m[1]; }
}
let tok = readRawToken();
if(tok){
  try { sessionStorage.setItem('rustscan_token', tok); } catch {}
  if(history.replaceState){
    try { history.replaceState(null, '', location.pathname + location.hash); } catch {}
  }
} else {
  try { tok = sessionStorage.getItem('rustscan_token') || ''; } catch {}
}
const getAuthHeaders = () => tok ? { 'Authorization': 'Bearer ' + tok } : {};
function showAuthModal(){ document.getElementById('authModal').style.display='flex'; document.getElementById('tokInput').focus(); }
const api = p => fetch(p, { headers: getAuthHeaders(), cache: 'no-store' }).then(r => {
  if (r.status === 401) { showAuthModal(); throw new Error('HTTP 401'); }
  if (!r.ok) throw new Error('HTTP ' + r.status);
  return r.json();
});
const toInt = v => Math.trunc(Number(v) || 0);

document.getElementById('tokSave').onclick = () => {
  tok = document.getElementById('tokInput').value.trim();
  try { if(tok) sessionStorage.setItem('rustscan_token', tok); else sessionStorage.removeItem('rustscan_token'); } catch {}
  document.getElementById('authModal').style.display='none';
  refreshOverview(); refreshHistory();
};
document.getElementById('tokInput').addEventListener('keydown', e => { if(e.key === 'Enter') document.getElementById('tokSave').click(); });

let historyList = [], curScan = null, curWorld = '', autoOn = true, loadSeq = 0;
let cam = { x: 0, z: 0, cell: 24 }, drag = null;

function toast(msg){const t=document.getElementById('toast');t.textContent=msg;t.classList.add('show');setTimeout(()=>t.classList.remove('show'),1800);}
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}
function dimKeyForWorld(w){
  const s = String(w || '');
  if(!s) return '';
  if(s.includes(':')) return s;
  if(s.endsWith('_nether')) return 'minecraft:the_nether';
  if(s.endsWith('_the_end')) return 'minecraft:the_end';
  return 'minecraft:overworld';
}
function copyTp(x,y,z,w){
  const ix=toInt(x), iy=toInt(y), iz=toInt(z);
  const dim = dimKeyForWorld(w);
  const c = (dim && dim !== 'minecraft:overworld')
    ? `/execute in ${dim} run tp @s ${ix} ${iy} ${iz}`
    : `/tp ${ix} ${iy} ${iz}`;
  if(navigator.clipboard && navigator.clipboard.writeText){
    navigator.clipboard.writeText(c).then(()=>toast('Copiado: '+c)).catch(()=>toast('Comando: '+c));
  } else {
    toast('Comando: '+c);
  }
}

document.querySelectorAll('.tab').forEach(b=>b.onclick=()=>{
  document.querySelectorAll('.tab,.panel').forEach(el=>el.classList.remove('active'));
  b.classList.add('active');
  document.getElementById('p-'+b.dataset.tab).classList.add('active');
  if(b.dataset.tab==='heatmap') drawHeatmap();
});

async function refreshOverview(){
  try{
    const ov = await api('/api/overview');
    document.getElementById('ver').textContent = 'v' + ov.version;
    document.getElementById('tps').textContent = ov.tps.toFixed(2);
    document.getElementById('mspt').textContent = ov.mspt.toFixed(2);
    document.getElementById('scans').textContent = ov.totalScans;
    document.getElementById('watch').textContent = ov.watchRuns + '/' + ov.watchAlerts;
    drawSpark(ov.tpsHistory || []);
  }catch(e){}
}

function drawSpark(pts){
  const c=document.getElementById('spark'),g=c.getContext('2d');
  g.clearRect(0,0,c.width,c.height);
  if(!pts.length)return;
  g.strokeStyle='#34d399';g.lineWidth=1.5;g.beginPath();
  pts.forEach((p,i)=>{
    const x=(i/Math.max(1,pts.length-1))*c.width;
    const y=c.height - (Math.min(20,Math.max(0,p[0]))/20)*c.height;
    i?g.lineTo(x,y):g.moveTo(x,y);
  });
  g.stroke();
}

async function refreshHistory(selectId){
  try{
    historyList = await api('/api/history');
    const sel = document.getElementById('scanSel');
    const dA = document.getElementById('diffA'), dB = document.getElementById('diffB');
    const prev = selectId || sel.value;
    [sel, dA, dB].forEach(s => s.innerHTML = '');
    historyList.forEach(h => {
      const lbl = `${h.scanId} [${h.type}] ${h.target} (${h.chunksScanned} ch, ${h.durationMs}ms)`;
      [sel, dA, dB].forEach(s => { const o=document.createElement('option'); o.value=h.scanId; o.textContent=lbl; s.appendChild(o); });
    });
    if(prev && historyList.some(h=>h.scanId===prev)) sel.value = prev;
    if(historyList.length>=2){ dB.value=historyList[0].scanId; dA.value=historyList[1].scanId; }
    if(sel.value) await loadScan(sel.value);
    else document.getElementById('scanInfo').textContent = 'Sin escaneos todavía. Ejecuta /rscan en el servidor.';
  }catch(e){
    document.getElementById('scanInfo').textContent = 'Error cargando historial: ' + e.message;
  }
}

async function loadScan(id){
  const seq = ++loadSeq;
  try{
    const scan = await api('/api/scan/' + encodeURIComponent(id));
    if(seq !== loadSeq) return;
    curScan = scan;
    const ws = [...new Set((curScan.chunks||[]).map(c=>c.world))];
    const wsel = document.getElementById('worldSel');
    wsel.innerHTML = '';
    ws.forEach(w=>{const o=document.createElement('option');o.value=w;o.textContent=w;wsel.appendChild(o);});
    curWorld = ws[0] || '';
    document.getElementById('scanInfo').textContent =
      `ID ${curScan.scanId} · ${curScan.type} (${curScan.target}) · ${curScan.chunksScanned} chunks · total ${curScan.total} · ${curScan.durationMs} ms`;
    centerCam();
    drawHeatmap();
    renderContainers();
    renderFindings();
    loadClusters(id, seq);
  }catch(e){
    if(seq === loadSeq) document.getElementById('scanInfo').textContent = 'Error cargando escaneo: ' + e.message;
  }
}

function metricOf(ch){
  if(!curScan) return 0;
  if(curScan.type==='blocks'||curScan.type==='items'||curScan.type==='players') return ch.count;
  if(curScan.type==='entities') return ch.entities;
  return ch.score;
}

function centerCam(){
  const chs=(curScan?.chunks||[]).filter(c=>c.world===curWorld);
  if(!chs.length){cam={x:0,z:0,cell:24};return;}
  let best=chs[0],bv=-1;
  chs.forEach(c=>{const v=metricOf(c);if(v>bv){bv=v;best=c;}});
  cam={x:best.chunkX,z:best.chunkZ,cell:24};
}

function drawHeatmap(){
  const cv=document.getElementById('heatmap'),wrap=document.getElementById('heatmapWrap');
  cv.width=wrap.clientWidth;cv.height=wrap.clientHeight;
  const g=cv.getContext('2d');
  g.fillStyle='#080c12';g.fillRect(0,0,cv.width,cv.height);
  if(!curScan)return;
  const chs=(curScan.chunks||[]).filter(c=>c.world===curWorld);
  let maxV=0;chs.forEach(c=>{const v=metricOf(c);if(v>maxV)maxV=v;});
  const cx0=cv.width/2,cy0=cv.height/2,s=cam.cell;
  chs.forEach(c=>{
    const x=cx0+(c.chunkX-cam.x)*s-s/2, y=cy0+(c.chunkZ-cam.z)*s-s/2;
    if(x+s<0||y+s<0||x>cv.width||y>cv.height)return;
    const v=metricOf(c), r=maxV>0?v/maxV:0;
    g.fillStyle = v<=0 ? '#121a26' : r>=0.8 ? '#ef4444' : r>=0.5 ? '#f97316' : r>=0.25 ? '#eab308' : '#22c55e';
    g.fillRect(x+1,y+1,Math.max(1,s-2),Math.max(1,s-2));
  });
}

const cvEl=document.getElementById('heatmap'), tipEl=document.getElementById('tip');
function chunkAt(ev){
  const rect=cvEl.getBoundingClientRect(), mx=ev.clientX-rect.left, my=ev.clientY-rect.top;
  const cx=Math.round(cam.x+(mx-cvEl.width/2)/cam.cell);
  const cz=Math.round(cam.z+(my-cvEl.height/2)/cam.cell);
  return (curScan?.chunks||[]).find(c=>c.world===curWorld&&c.chunkX===cx&&c.chunkZ===cz);
}
cvEl.onmousedown=e=>{drag={x:e.clientX,y:e.clientY,cx:cam.x,cz:cam.z,moved:false};};
window.onmouseup=e=>{
  if(drag&&!drag.moved){const c=chunkAt(e);if(c)copyTp(c.chunkX*16+8,64,c.chunkZ*16+8,c.world);}
  drag=null;
};
cvEl.onmousemove=e=>{
  if(drag){
    const dx=e.clientX-drag.x,dy=e.clientY-drag.y;
    if(Math.abs(dx)+Math.abs(dy)>4)drag.moved=true;
    cam.x=drag.cx-dx/cam.cell;cam.z=drag.cz-dy/cam.cell;drawHeatmap();return;
  }
  const c=chunkAt(e);
  if(c){
    tipEl.style.display='block';
    tipEl.style.left=(e.offsetX+12)+'px';tipEl.style.top=(e.offsetY+12)+'px';
    tipEl.textContent=`${c.world} [${c.chunkX}, ${c.chunkZ}]\nValor: ${metricOf(c).toFixed(2)}\nEnt: ${c.entities} · Tiles: ${c.tiles}\nHoppers: ${c.hoppers} · Spawners: ${c.spawners}`;
  } else tipEl.style.display='none';
};
cvEl.onmouseleave=()=>tipEl.style.display='none';
cvEl.onwheel=e=>{e.preventDefault();cam.cell=Math.max(4,Math.min(64,cam.cell*(e.deltaY<0?1.15:0.87)));drawHeatmap();};
document.getElementById('zoomIn').onclick=()=>{cam.cell=Math.min(64,cam.cell*1.25);drawHeatmap();};
document.getElementById('zoomOut').onclick=()=>{cam.cell=Math.max(4,cam.cell*0.8);drawHeatmap();};
document.getElementById('zoomReset').onclick=()=>{centerCam();drawHeatmap();};

function renderContainers(){
  const f=document.getElementById('contFilter').value.toLowerCase();
  const list=(curScan?.containers||[]).filter(c=>!f||(c.kind+c.world).toLowerCase().includes(f));
  document.getElementById('contCount').textContent=`${list.length} contenedor(es)`;
  document.getElementById('contBody').innerHTML=list.slice(0,200).map(c=>{
    const x=toInt(c.x),y=toInt(c.y),z=toInt(c.z);
    return `<tr>
    <td>${esc(c.world)} [${toInt(c.chunkX)},${toInt(c.chunkZ)}] (${x}, ${y}, ${z})</td>
    <td><b>${esc(c.kind)}</b></td><td>${toInt(c.count)}</td><td>${toInt(c.nestedCount)}</td>
    <td><button onclick="copyTp(${x},${y},${z},${JSON.stringify(c.world||'')})">Copiar /tp</button></td></tr>`;
  }).join('') || '<tr><td colspan="5" class="muted">Sin contenedores en este escaneo.</td></tr>';
}

function renderFindings(){
  const sev=document.getElementById('sevFilter').value;
  const f=document.getElementById('findFilter').value.toLowerCase();
  const list=(curScan?.findings||[]).filter(x=>(sev==='ALL'||x.severity===sev)&&(!f||(x.category+x.detail+x.world).toLowerCase().includes(f)));
  document.getElementById('findCount').textContent=`${list.length} hallazgo(s)`;
  document.getElementById('findBody').innerHTML=list.slice(0,200).map(x=>{
    const sevCls=(x.severity==='CRITICAL'||x.severity==='WARN')?x.severity:'';
    const cx=toInt(x.chunkX),cz=toInt(x.chunkZ);
    const tx=x.x!=null?toInt(x.x):cx*16+8, ty=x.y!=null?toInt(x.y):64, tz=x.z!=null?toInt(x.z):cz*16+8;
    return `<tr>
    <td><span class="sev ${sevCls}">${esc(x.severity)}</span></td>
    <td>${esc(x.category)}</td><td>${esc(x.world)} [${cx},${cz}]</td>
    <td>${Number(x.riskScore||0).toFixed(1)}</td><td>${esc(x.detail)}</td>
    <td><button onclick="copyTp(${tx},${ty},${tz},${JSON.stringify(x.world||'')})">Copiar /tp</button></td></tr>`;
  }).join('') || '<tr><td colspan="6" class="muted">Sin hallazgos en este escaneo.</td></tr>';
}

async function loadClusters(id, seq){
  try{
    const data = await api('/api/clusters/' + encodeURIComponent(id));
    if(seq != null && seq !== loadSeq) return;
    document.getElementById('clusterMeta').textContent = `${data.clusters.length} cluster(s) detectados en ${data.scanId}`;
    document.getElementById('clusterCards').innerHTML = data.clusters.slice(0,30).map((c,i)=>{
      const px=toInt(c.peakX),pz=toInt(c.peakZ);
      return `<div class="card">
      <h4>#${i+1} ${esc(c.world)} [${toInt(c.minX)}..${toInt(c.maxX)}, ${toInt(c.minZ)}..${toInt(c.maxZ)}]</h4>
      <div>Valor total: <b>${Number(c.totalValue||0).toFixed(1)}</b> (${toInt(c.chunks)} chunks)</div>
      <div class="muted">Pico [${px},${pz}] · Ent ${toInt(c.entities)} · Tiles ${toInt(c.tiles)} · Hoppers ${toInt(c.hoppers)} · Spawners ${toInt(c.spawners)}</div>
      <button style="margin-top:8px" onclick="copyTp(${px*16+8},64,${pz*16+8},${JSON.stringify(c.world||'')})">Copiar /tp pico</button></div>`;
    }).join('') || '<div class="muted">Sin clusters activos.</div>';
  }catch(e){
    if(seq == null || seq === loadSeq) document.getElementById('clusterMeta').textContent = 'Error cargando clusters: ' + e.message;
  }
}

async function downloadAuth(url, filename){
  try{
    const res = await fetch(url, { headers: getAuthHeaders(), cache: 'no-store' });
    if(!res.ok) throw new Error('HTTP ' + res.status);
    const blob = await res.blob();
    const obj = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = obj; a.download = filename;
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(obj), 1000);
  }catch(e){ toast('Error descarga: ' + e.message); }
}

document.getElementById('runDiff').onclick=async()=>{
  const a=document.getElementById('diffA').value,b=document.getElementById('diffB').value;
  try{
    const d=await api(`/api/diff?a=${encodeURIComponent(a)}&b=${encodeURIComponent(b)}`);
    const rows=d.chunkDeltas.slice(0,50).map(c=>`<tr><td>${esc(c.world)} [${toInt(c.chunkX)},${toInt(c.chunkZ)}]</td><td>${Number(c.before||0).toFixed(1)}</td><td>${Number(c.after||0).toFixed(1)}</td><td><b>${c.delta>=0?'+':''}${Number(c.delta||0).toFixed(1)}</b></td></tr>`).join('');
    document.getElementById('diffOut').innerHTML=`<div><b>${esc(d.idA)} → ${esc(d.idB)}</b> [${esc(d.type)}] · total ${toInt(d.totalA)} → ${toInt(d.totalB)} (${d.deltaTotal>=0?'+':''}${toInt(d.deltaTotal)})</div>
      <table><thead><tr><th>Chunk</th><th>Antes</th><th>Después</th><th>Delta</th></tr></thead><tbody>${rows||'<tr><td colspan="4" class="muted">Sin cambios.</td></tr>'}</tbody></table>`;
  }catch(e){document.getElementById('diffOut').textContent='No se pueden comparar: '+e.message;}
};

window.addEventListener('resize', () => { if(curScan) drawHeatmap(); });
document.getElementById('scanSel').onchange=e=>loadScan(e.target.value);
document.getElementById('worldSel').onchange=e=>{curWorld=e.target.value;centerCam();drawHeatmap();};
document.getElementById('contFilter').oninput=renderContainers;
document.getElementById('sevFilter').onchange=renderFindings;
document.getElementById('findFilter').oninput=renderFindings;
document.getElementById('refreshBtn').onclick=()=>{refreshOverview();refreshHistory();};
document.getElementById('autoBtn').onclick=e=>{autoOn=!autoOn;e.target.textContent='Auto: '+(autoOn?'ON':'OFF');};
document.getElementById('dlJson').onclick=()=>{if(curScan)downloadAuth(`/api/scan/${encodeURIComponent(curScan.scanId)}`, `${curScan.scanId}-${curScan.type}.json`);};
document.getElementById('dlCsv').onclick=()=>{if(curScan)downloadAuth(`/api/scan/${encodeURIComponent(curScan.scanId)}.csv`, `${curScan.scanId}-${curScan.type}.csv`);};

refreshOverview();refreshHistory();
setInterval(()=>{if(autoOn){refreshOverview();}},5000);
</script>
</body>
</html>
"##;
