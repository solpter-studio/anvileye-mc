let tok = '';
try { tok = sessionStorage.getItem('rustscan_token') || ''; } catch {}
const getAuthHeaders = () => tok ? { 'Authorization': 'Bearer ' + tok } : {};
function showAuthModal(){ document.getElementById('authModal').style.display='flex'; document.getElementById('tokInput').focus(); }
const api = p => fetch(p, { headers: getAuthHeaders(), cache: 'no-store' }).then(r => {
  if (r.status === 401) {
    tok = '';
    try { sessionStorage.removeItem('rustscan_token'); } catch {}
    showAuthModal();
    throw new Error('HTTP 401');
  }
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

let historyList = [], curScan = null, curWorld = '', autoOn = true, loadSeq = 0, curSev = 'ALL', curTab = 'map';
let cam = { x: 0, z: 0, cell: 64 }, drag = null, selectedChunk = null;

function toast(msg){const t=document.getElementById('toast');t.textContent=msg;t.classList.add('show');clearTimeout(t._tm);t._tm=setTimeout(()=>t.classList.remove('show'),2200);}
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
  } else { toast('Comando: '+c); }
}

function showTab(tab){
  curTab = tab;
  document.querySelectorAll('.rail-btn').forEach(b=>b.classList.toggle('active', b.dataset.tab===tab));
  document.querySelectorAll('.view').forEach(v=>v.classList.remove('active'));
  document.getElementById('p-'+tab).classList.add('active');
  if(tab==='map'){ drawHeatmap(); }
}
document.querySelectorAll('.rail-btn').forEach(b=>b.onclick=()=>showTab(b.dataset.tab));

document.querySelectorAll('#sevSeg button').forEach(b=>b.onclick=()=>{
  document.querySelectorAll('#sevSeg button').forEach(x=>x.classList.remove('active'));
  b.classList.add('active'); curSev=b.dataset.sev; renderFindings();
});

async function refreshOverview(){
  try{
    const ov = await api('/api/overview');
    document.getElementById('ver').textContent = 'v' + ov.version;
    const tpsEl = document.getElementById('tps');
    tpsEl.textContent = ov.tps.toFixed(2);
    const cls = ov.tps >= 19 ? 'good' : ov.tps >= 15 ? 'warn' : 'crit';
    tpsEl.className = 'tele-v ' + cls;
    const dot = document.getElementById('liveDot');
    dot.className = 'live-dot' + (cls === 'good' ? '' : ' ' + cls);
    document.getElementById('mspt').textContent = ov.mspt.toFixed(1);
    drawSpark(ov.tpsHistory || []);
  }catch(e){}
}
function drawSpark(pts){
  const c=document.getElementById('spark');
  if(!c) return;
  c.width=c.clientWidth; c.height=c.clientHeight;
  const g=c.getContext('2d'); g.clearRect(0,0,c.width,c.height);
  if(!pts.length)return;
  g.strokeStyle='#78a85f'; g.lineWidth=1.4; g.beginPath();
  pts.forEach((p,i)=>{
    const x=pts.length===1?c.width/2:(i/(pts.length-1))*c.width;
    const y=c.height-3-(Math.min(20,Math.max(0,p[0]))/20)*(c.height-6);
    i?g.lineTo(x,y):g.moveTo(x,y);
  });
  g.stroke();
}

function renderFilmstrip(activeId){
  const track = document.getElementById('filmstrip');
  if(!historyList.length){
    track.innerHTML = '<div class="muted" style="font-family:var(--mono);font-size:10px;padding:12px 8px">Sin escaneos todavía</div>';
    return;
  }
  track.innerHTML = historyList.map(h=>{
    const cls = ['audit','health','items','players','lag','blocks','entities'].includes(h.type) ? h.type : '';
    const act = h.scanId === activeId ? ' active' : '';
    const sev = (h.findings||0) > 0 ? ' <span class="badge crit" style="font-size:8px">'+(h.findings)+'</span>' : '';
    return `<button class="fs-item${act}" data-id="${esc(h.scanId)}">
      <div class="fs-top"><span class="fs-dot ${cls}"></span><span class="fs-type">${esc(String(h.type).toUpperCase())}</span><span class="fs-id">${esc(h.scanId)}</span></div>
      <div class="fs-target">${esc(h.target)}${sev}</div>
      <div class="fs-meta">${toInt(h.chunksScanned)} ch · ${toInt(h.durationMs)} ms · ${toInt(h.total)} total</div>
    </button>`;
  }).join('');
  track.querySelectorAll('.fs-item').forEach(b=>b.onclick=()=>{ loadScan(b.dataset.id, true); });
  const active = track.querySelector('.fs-item.active');
  if(active && active.scrollIntoView) active.scrollIntoView({block:'nearest',inline:'center',behavior:'smooth'});
}

async function refreshHistory(selectId){
  try{
    historyList = await api('/api/history');
    const sel = document.getElementById('scanSel');
    const dA = document.getElementById('diffA'), dB = document.getElementById('diffB');
    const prev = selectId || (curScan && curScan.scanId) || sel.value;
    [sel,dA,dB].forEach(s=>s.innerHTML='');
    historyList.forEach(h=>{
      const lbl = `${h.scanId} [${h.type}] ${h.target} (${h.chunksScanned} ch, ${h.durationMs}ms)`;
      [sel,dA,dB].forEach(s=>{const o=document.createElement('option');o.value=h.scanId;o.textContent=lbl;s.appendChild(o);});
    });
    const chosen = (prev && historyList.some(h=>h.scanId===prev)) ? prev : (historyList[0]?.scanId || '');
    if(chosen) sel.value = chosen;
    if(historyList.length>=2){ dB.value=historyList[0].scanId; dA.value=historyList[1].scanId; }
    renderFilmstrip(chosen);
    if(chosen) await loadScan(chosen);
    else {
      document.getElementById('scanTitle').textContent = 'Sin escaneos';
      document.getElementById('scanInfo').textContent = 'Ejecuta /rscan audit all o /rscan offline lag en el servidor.';
      document.getElementById('mapTitle').textContent = 'Sin escaneos';
      document.getElementById('mapSub').textContent = 'Ejecuta /rscan audit all en el servidor';
    }
  }catch(e){
    document.getElementById('scanTitle').textContent = 'No autenticado o sin conexión';
    document.getElementById('scanInfo').textContent = e.message;
  }
}

async function loadScan(id, focusMap){
  const seq = ++loadSeq;
  try{
    const scan = await api('/api/scan/' + encodeURIComponent(id));
    if(seq !== loadSeq) return;
    curScan = scan;
    document.getElementById('scanSel').value = scan.scanId;
    renderFilmstrip(scan.scanId);

    const ws = [...new Set((curScan.chunks||[]).map(c=>c.world))];
    const wsel = document.getElementById('worldSel');
    wsel.innerHTML = '';
    ws.forEach(w=>{const o=document.createElement('option');o.value=w;o.textContent=w;wsel.appendChild(o);});
    wsel.style.display = ws.length ? '' : 'none';
    curWorld = ws[0] || '';

    const title = `${curScan.type.toUpperCase()} · ${curScan.target}`;
    document.getElementById('scanTitle').textContent = title;
    document.getElementById('scanInfo').textContent =
      `id ${curScan.scanId} · ${toInt(curScan.chunksScanned)} chunks · total ${toInt(curScan.total)} · ${toInt(curScan.durationMs)} ms`;
    document.getElementById('mapTitle').textContent = title;
    document.getElementById('mapSub').textContent = `${curScan.scanId} · ${toInt(curScan.chunksScanned)} chunks · ${toInt(curScan.durationMs)} ms · mundo ${curWorld}`;

    const fnds = curScan.findings||[];
    const crit = fnds.filter(f=>f.severity==='CRITICAL').length;
    const conts = (curScan.containers||[]).length;
    document.getElementById('mapChips').innerHTML =
      `<span class="chip ${crit>0?'crit':'ok'}">${fnds.length} hallazgos</span>`+
      `<span class="chip">${conts} contenedores</span>`+
      `<span class="chip">${toInt(curScan.total)} total</span>`;
    document.getElementById('bCont').textContent = conts;
    const bFind = document.getElementById('bFind');
    bFind.textContent = fnds.length;
    bFind.className = 'rail-badge' + (fnds.some(f=>f.severity==='CRITICAL') ? ' crit' : '');

    centerCam();
    renderInspectorList();
    drawHeatmap();
    renderContainers();
    renderFindings();
    loadClusters(id, seq);
    if(focusMap) showTab('map');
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
  if(!chs.length){cam={x:0,z:0,cell:64};selectedChunk=null;updateInspector(null);return;}
  let best=chs[0],bv=-1;
  chs.forEach(c=>{const v=metricOf(c);if(v>bv){bv=v;best=c;}});
  cam={x:best.chunkX,z:best.chunkZ,cell:64};
  selectedChunk=best;
  updateInspector(best);
}
function selectChunk(c){
  if(!c) return;
  selectedChunk=c;
  updateInspector(c);
  renderInspectorList();
  drawHeatmap();
  openSheet();
}
function openSheet(){ document.getElementById('sheet').classList.add('open'); }
function closeSheet(){ document.getElementById('sheet').classList.remove('open'); }
document.getElementById('sheetClose').onclick = closeSheet;
document.addEventListener('keydown', e=>{ if(e.key==='Escape') closeSheet(); });

function updateInspector(c){
  const btn=document.getElementById('inspTp');
  if(!c){
    document.getElementById('inspCoord').textContent='—';
    ['iVal','iEnt','iTile','iHS'].forEach(id=>document.getElementById(id).textContent='—');
    btn.disabled=true; btn.onclick=null; return;
  }
  document.getElementById('inspCoord').textContent=`${c.world} [${toInt(c.chunkX)}, ${toInt(c.chunkZ)}]`;
  document.getElementById('iVal').textContent=metricOf(c).toFixed(1);
  document.getElementById('iEnt').textContent=toInt(c.entities);
  document.getElementById('iTile').textContent=toInt(c.tiles);
  document.getElementById('iHS').textContent=`${toInt(c.hoppers)} / ${toInt(c.spawners)}`;
  document.getElementById('dockCoord').textContent=`[${toInt(c.chunkX)}, ${toInt(c.chunkZ)}]`;
  btn.disabled=false;
  btn.onclick=()=>copyTp(toInt(c.chunkX)*16+8,64,toInt(c.chunkZ)*16+8,c.world);
}
function renderInspectorList(){
  const chs=(curScan?.chunks||[]).filter(c=>c.world===curWorld && metricOf(c)>0)
    .sort((a,b)=>metricOf(b)-metricOf(a)).slice(0,8);
  document.getElementById('hotCount').textContent=chs.length;
  const el=document.getElementById('hotList');
  if(!chs.length){el.innerHTML='<div class="muted" style="font-size:10px">Sin chunks con actividad.</div>';return;}
  el.innerHTML=chs.map((c,i)=>`<button class="hot-row" data-i="${i}">
    <span>${toInt(c.chunkX)},${toInt(c.chunkZ)}</span>
    <span class="muted">E${toInt(c.entities)} T${toInt(c.tiles)}</span>
    <span class="hot-val">${metricOf(c).toFixed(1)}</span></button>`).join('');
  el.querySelectorAll('.hot-row').forEach(b=>{
    const c=chs[Number(b.dataset.i)];
    b.onclick=()=>{cam.x=c.chunkX;cam.z=c.chunkZ;selectChunk(c);};
  });
}

function colorFor(v,max){
  const r = max>0 ? v/max : 0;
  if(v<=0) return '#12161b';
  if(r>=0.8) return '#b4453f';
  if(r>=0.5) return '#c97b4a';
  if(r>=0.25) return '#c8a24a';
  return '#5e8c4a';
}
function drawHeatmap(){
  const cv=document.getElementById('heatmap'),wrap=document.getElementById('heatmapWrap');
  const dpr=Math.min(window.devicePixelRatio||1,2);
  const w=wrap.clientWidth,h=wrap.clientHeight;
  if(!w||!h) return;
  cv.width=Math.round(w*dpr); cv.height=Math.round(h*dpr);
  const g=cv.getContext('2d'); g.setTransform(dpr,0,0,dpr,0,0);
  g.fillStyle='#0b0d10'; g.fillRect(0,0,w,h);

  const cx0=w/2,cy0=h/2,s=cam.cell;
  const minGx=Math.floor(-cx0/s+cam.x)-1,maxGx=Math.ceil((w-cx0)/s+cam.x)+1;
  const minGz=Math.floor(-cy0/s+cam.z)-1,maxGz=Math.ceil((h-cy0)/s+cam.z)+1;

  g.strokeStyle='rgba(154,163,178,.055)'; g.lineWidth=1; g.beginPath();
  for(let gx=minGx;gx<=maxGx;gx++){const px=Math.round(cx0+(gx-cam.x)*s-s/2)+.5;g.moveTo(px,0);g.lineTo(px,h);}
  for(let gz=minGz;gz<=maxGz;gz++){const py=Math.round(cy0+(gz-cam.z)*s-s/2)+.5;g.moveTo(0,py);g.lineTo(w,py);}
  g.stroke();

  if(!curScan){renderPins();return;}
  const chs=(curScan.chunks||[]).filter(c=>c.world===curWorld);
  let maxV=0; chs.forEach(c=>{const v=metricOf(c);if(v>maxV)maxV=v;});

  chs.forEach(c=>{
    const x=cx0+(c.chunkX-cam.x)*s-s/2, y=cy0+(c.chunkZ-cam.z)*s-s/2;
    if(x+s<0||y+s<0||x>w||y>h) return;
    const v=metricOf(c), col=colorFor(v,maxV);
    if(v<=0){
      g.fillStyle='#12161b'; g.fillRect(x+1,y+1,s-2,s-2);
      g.strokeStyle='rgba(154,163,178,.07)'; g.strokeRect(x+.5,y+.5,s-1,s-1);
      return;
    }
    g.fillStyle=col; g.fillRect(x+1.5,y+1.5,s-3,s-3);
    // borde de bloque
    g.fillStyle='rgba(255,255,255,.10)'; g.fillRect(x+1.5,y+1.5,s-3,2);
    g.fillStyle='rgba(0,0,0,.22)'; g.fillRect(x+1.5,y+s-4,s-3,2);
    if(s>=44){
      g.font='700 9px ui-monospace,monospace';
      g.fillStyle='rgba(11,13,16,.82)';
      g.fillText(`${toInt(c.chunkX)},${toInt(c.chunkZ)}`, x+5, y+12);
    }
    if(selectedChunk && selectedChunk.world===c.world && selectedChunk.chunkX===c.chunkX && selectedChunk.chunkZ===c.chunkZ){
      g.strokeStyle='#e8eaed'; g.lineWidth=2; g.strokeRect(x+1,y+1,s-2,s-2);
    }
  });

  g.font='600 9px ui-monospace,monospace';
  g.fillStyle='rgba(154,163,178,.42)';
  const stepLbl = s<26?4:s<44?2:1;
  for(let gx=minGx;gx<=maxGx;gx++){
    if(gx%stepLbl!==0) continue;
    const px=cx0+(gx-cam.x)*s;
    if(px>28&&px<w-18) g.fillText('X'+gx,px-8,13);
  }
  for(let gz=minGz;gz<=maxGz;gz++){
    if(gz%stepLbl!==0) continue;
    const py=cy0+(gz-cam.z)*s;
    if(py>24&&py<h-48) g.fillText('Z'+gz,7,py+3);
  }
  renderPins();
}

function renderPins(){
  const layer=document.getElementById('pins');
  if(!layer) return;
  if(!curScan){layer.innerHTML='';return;}
  const wrap=document.getElementById('heatmapWrap');
  const w=wrap.clientWidth,h=wrap.clientHeight,s=cam.cell;
  const cx0=w/2,cy0=h/2;
  const pins=[];
  const seen=new Set();
  (curScan.findings||[]).forEach(f=>{
    const key=`f:${f.world}:${f.chunkX}:${f.chunkZ}:${f.severity}`;
    if(seen.has(key)) return; seen.add(key);
    pins.push({world:f.world,x:f.chunkX,z:f.chunkZ,cls:f.severity==='CRITICAL'?'crit':'warn',title:`${f.severity} · ${f.category}`});
  });
  (curScan.containers||[]).forEach(c=>{
    const key=`c:${c.world}:${c.chunkX}:${c.chunkZ}:${String(c.kind).split(':')[0]}`;
    if(seen.has(key)) return; seen.add(key);
    pins.push({world:c.world,x:c.chunkX,z:c.chunkZ,cls:'item',title:`${c.kind} · ${c.count}`});
  });
  const visible=pins.filter(p=>p.world===curWorld).slice(0,80);
  layer.innerHTML=visible.map((p,i)=>{
    const px=cx0+(p.x-cam.x)*s, py=cy0+(p.z-cam.z)*s;
    if(px<-20||py<-20||px>w+20||py>h+20) return '';
    return `<button class="pin ${p.cls}" style="left:${px}px;top:${py}px" data-i="${i}" title="${esc(p.title)}"></button>`;
  }).join('');
  layer.querySelectorAll('.pin').forEach(b=>{
    const p=visible[Number(b.dataset.i)];
    b.onclick=(e)=>{e.stopPropagation();};
    b.onmousedown=(e)=>{e.stopPropagation();};
    b.onmouseup=(e)=>{
      e.stopPropagation();
      let c=(curScan.chunks||[]).find(ch=>ch.world===p.world&&ch.chunkX===p.x&&ch.chunkZ===p.z);
      if(!c) c={world:p.world,chunkX:p.x,chunkZ:p.z,count:0,score:0,entities:0,tiles:0,hoppers:0,spawners:0};
      selectChunk(c);
    };
  });
}

const cvEl=document.getElementById('heatmap'), tipEl=document.getElementById('tip');
function chunkAt(ev){
  const rect=cvEl.getBoundingClientRect(), mx=ev.clientX-rect.left, my=ev.clientY-rect.top;
  const cx=Math.round(cam.x+(mx-rect.width/2)/cam.cell);
  const cz=Math.round(cam.z+(my-rect.height/2)/cam.cell);
  document.getElementById('dockCoord').textContent=`[${cx}, ${cz}]`;
  return (curScan?.chunks||[]).find(c=>c.world===curWorld&&c.chunkX===cx&&c.chunkZ===cz);
}
cvEl.onmousedown=e=>{drag={x:e.clientX,y:e.clientY,cx:cam.x,cz:cam.z,moved:false};};
window.onmouseup=e=>{
  if(drag&&!drag.moved){
    const c=chunkAt(e);
    if(c) selectChunk(c);
  }
  drag=null;
};
cvEl.onmousemove=e=>{
  if(drag){
    const dx=e.clientX-drag.x,dy=e.clientY-drag.y;
    if(Math.abs(dx)+Math.abs(dy)>4)drag.moved=true;
    cam.x=drag.cx-dx/cam.cell; cam.z=drag.cz-dy/cam.cell; drawHeatmap(); return;
  }
  const c=chunkAt(e);
  if(c){
    tipEl.style.display='block';
    tipEl.style.left=Math.min(e.offsetX+14, cvEl.clientWidth-200)+'px';
    tipEl.style.top=Math.max(8,e.offsetY-10)+'px';
    tipEl.textContent=`${c.world} [${c.chunkX}, ${c.chunkZ}]\nValor: ${metricOf(c).toFixed(2)}\nEnt: ${c.entities} · Tiles: ${c.tiles}\nHoppers: ${c.hoppers} · Spawners: ${c.spawners}`;
  } else tipEl.style.display='none';
};
cvEl.onmouseleave=()=>{tipEl.style.display='none';};
cvEl.onwheel=e=>{e.preventDefault();cam.cell=Math.max(10,Math.min(120,cam.cell*(e.deltaY<0?1.15:0.87)));drawHeatmap();};
document.getElementById('zoomIn').onclick=()=>{cam.cell=Math.min(120,cam.cell*1.25);drawHeatmap();};
document.getElementById('zoomOut').onclick=()=>{cam.cell=Math.max(10,cam.cell*0.8);drawHeatmap();};
document.getElementById('zoomReset').onclick=()=>{centerCam();drawHeatmap();};

function renderContainers(){
  const f=document.getElementById('contFilter').value.toLowerCase();
  const list=(curScan?.containers||[]).filter(c=>!f||(c.kind+c.world).toLowerCase().includes(f));
  document.getElementById('contCount').textContent=`${list.length} contenedor(es)`;
  document.getElementById('contBody').innerHTML=list.slice(0,200).map(c=>{
    const x=toInt(c.x),y=toInt(c.y),z=toInt(c.z);
    const nested=toInt(c.nestedCount);
    return `<tr>
      <td class="mono">${esc(c.world)} <span class="muted">[${toInt(c.chunkX)},${toInt(c.chunkZ)}]</span> (${x}, ${y}, ${z})</td>
      <td><span class="tag">${esc(c.kind)}</span></td>
      <td class="num"><b>${toInt(c.count)}</b></td>
      <td class="num">${nested>0?`<span class="badge info">${nested}</span>`:'<span class="muted">0</span>'}</td>
      <td style="text-align:right"><button class="btn copy-tp" data-x="${x}" data-y="${y}" data-z="${z}" data-world="${esc(c.world)}">Copiar /tp</button></td></tr>`;
  }).join('') || '<tr><td colspan="5" class="muted">Sin contenedores en este escaneo.</td></tr>';
}
function renderFindings(){
  const f=document.getElementById('findFilter').value.toLowerCase();
  const list=(curScan?.findings||[]).filter(x=>(curSev==='ALL'||x.severity===curSev)&&(!f||(x.category+x.detail+x.world).toLowerCase().includes(f)));
  document.getElementById('findCount').textContent=`${list.length} hallazgo(s)`;
  document.getElementById('findBody').innerHTML=list.slice(0,200).map(x=>{
    const sevCls=(x.severity==='CRITICAL'||x.severity==='WARN')?x.severity:'';
    const cx=toInt(x.chunkX),cz=toInt(x.chunkZ);
    const tx=x.x!=null?toInt(x.x):cx*16+8, ty=x.y!=null?toInt(x.y):64, tz=x.z!=null?toInt(x.z):cz*16+8;
    return `<tr>
      <td><span class="badge ${sevCls==='CRITICAL'?'crit':'warn'}">${esc(x.severity)}</span></td>
      <td><span class="tag">${esc(x.category)}</span></td>
      <td class="mono">${esc(x.world)} [${cx},${cz}]</td>
      <td class="num">${Number(x.riskScore||0).toFixed(1)}</td>
      <td>${esc(x.detail)}</td>
      <td style="text-align:right"><button class="btn copy-tp" data-x="${tx}" data-y="${ty}" data-z="${tz}" data-world="${esc(x.world)}">Copiar /tp</button></td></tr>`;
  }).join('') || '<tr><td colspan="6" class="muted">Sin hallazgos en este escaneo.</td></tr>';
}

async function loadClusters(id, seq){
  try{
    const data=await api('/api/clusters/'+encodeURIComponent(id));
    if(seq!=null && seq!==loadSeq) return;
    document.getElementById('bClus').textContent=data.clusters.length;
    document.getElementById('clusterMeta').textContent=`${data.clusters.length} cluster(s) detectados en ${data.scanId}`;
    document.getElementById('clusterBody').innerHTML=data.clusters.slice(0,50).map((c,i)=>{
      const px=toInt(c.peakX),pz=toInt(c.peakZ);
      return `<div class="card">
        <h4><span>#${i+1} ${esc(c.world)}</span><span class="muted">[${toInt(c.minX)}..${toInt(c.maxX)}, ${toInt(c.minZ)}..${toInt(c.maxZ)}]</span></h4>
        <div class="big">${Number(c.totalValue||0).toFixed(1)}</div>
        <div class="meta">${toInt(c.chunks)} chunks · pico [${px}, ${pz}]<br>Ent ${toInt(c.entities)} · Tiles ${toInt(c.tiles)} · Hop ${toInt(c.hoppers)} · Spaw ${toInt(c.spawners)}</div>
        <button class="btn copy-tp" style="margin-top:8px" data-x="${px*16+8}" data-y="64" data-z="${pz*16+8}" data-world="${esc(c.world)}">Copiar /tp pico</button>
      </div>`;
    }).join('') || '<div class="empty" style="grid-column:1/-1"><b>Sin clusters</b>Este escaneo no tiene agrupaciones espaciales.</div>';
  }catch(e){
    if(seq==null||seq===loadSeq) document.getElementById('clusterMeta').textContent='Error cargando clusters: '+e.message;
  }
}

async function downloadAuth(url, filename){
  try{
    const res=await fetch(url,{headers:getAuthHeaders(),cache:'no-store'});
    if(!res.ok) throw new Error('HTTP '+res.status);
    const blob=await res.blob();
    const obj=URL.createObjectURL(blob);
    const a=document.createElement('a');
    a.href=obj; a.download=filename;
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(()=>URL.revokeObjectURL(obj),1000);
  }catch(e){ toast('Error descarga: '+e.message); }
}

document.getElementById('runDiff').onclick=async()=>{
  const a=document.getElementById('diffA').value,b=document.getElementById('diffB').value;
  try{
    const d=await api(`/api/diff?a=${encodeURIComponent(a)}&b=${encodeURIComponent(b)}`);
    const rows=d.chunkDeltas.slice(0,50).map(c=>`<tr>
      <td class="mono">${esc(c.world)} [${toInt(c.chunkX)}, ${toInt(c.chunkZ)}]</td>
      <td class="num">${Number(c.before||0).toFixed(1)}</td>
      <td class="num">${Number(c.after||0).toFixed(1)}</td>
      <td class="num ${c.delta>=0?'delta-pos':'delta-neg'}">${c.delta>=0?'+':''}${Number(c.delta||0).toFixed(1)}</td></tr>`).join('');
    document.getElementById('diffOut').className='';
    document.getElementById('diffOut').innerHTML=`<div class="diff-summary">
      <span><b>${esc(d.idA)}</b> → <b>${esc(d.idB)}</b></span>
      <span class="tag">${esc(d.type)}</span>
      <span>Total: ${toInt(d.totalA)} → ${toInt(d.totalB)} (<span class="${d.deltaTotal>=0?'delta-pos':'delta-neg'}">${d.deltaTotal>=0?'+':''}${toInt(d.deltaTotal)}</span>)</span></div>
      <table class="table"><thead><tr><th>Chunk</th><th class="num">Antes</th><th class="num">Después</th><th class="num">Delta</th></tr></thead><tbody>${rows||'<tr><td colspan="4" class="muted">Sin cambios relevantes.</td></tr>'}</tbody></table>`;
  }catch(e){
    document.getElementById('diffOut').className='empty';
    document.getElementById('diffOut').textContent='No se pueden comparar: '+e.message;
  }
};

// Delegación única para todos los botones "Copiar /tp"
document.addEventListener('click', e=>{
  const b=e.target.closest('.copy-tp');
  if(!b) return;
  copyTp(b.dataset.x,b.dataset.y,b.dataset.z,b.dataset.world);
});

window.addEventListener('resize',()=>{if(curScan)drawHeatmap();});
document.getElementById('scanSel').onchange=e=>loadScan(e.target.value);
document.getElementById('worldSel').onchange=e=>{curWorld=e.target.value;centerCam();renderInspectorList();drawHeatmap();};
document.getElementById('contFilter').oninput=renderContainers;
document.getElementById('findFilter').oninput=renderFindings;
document.getElementById('refreshBtn').onclick=()=>{refreshOverview();refreshHistory();};
document.getElementById('dlJson').onclick=()=>{if(curScan)downloadAuth(`/api/scan/${encodeURIComponent(curScan.scanId)}`,`${curScan.scanId}-${curScan.type}.json`);};
document.getElementById('dlCsv').onclick=()=>{if(curScan)downloadAuth(`/api/scan/${encodeURIComponent(curScan.scanId)}.csv`,`${curScan.scanId}-${curScan.type}.csv`);};
document.getElementById('autoBtn').onclick=e=>{
  autoOn=!autoOn;
  e.currentTarget.classList.toggle('primary',autoOn);
  document.getElementById('autoTxt').textContent=autoOn?'Auto':'Off';
};
document.getElementById('fsPrev').onclick=()=>document.getElementById('filmstrip').scrollBy({left:-320,behavior:'smooth'});
document.getElementById('fsNext').onclick=()=>document.getElementById('filmstrip').scrollBy({left:320,behavior:'smooth'});

refreshOverview();
refreshHistory();
setInterval(()=>{if(autoOn)refreshOverview();},5000);
