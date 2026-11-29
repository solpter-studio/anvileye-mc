#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SERVER="$ROOT/server"
PLUGIN_JAR="$ROOT/plugin/target/RustScan-0.6.0.jar"
OW="execute in minecraft:overworld run"
NETHER="execute in minecraft:the_nether run"
WEBHOOK_PORT=18923
METRICS_PORT=19125
WEBHOOK_LOG="$SERVER/webhook-received.jsonl"
METRICS_OUT="$SERVER/metrics-scrape.txt"
HEALTH_OUT="$SERVER/health-scrape.json"

mkdir -p "$SERVER/plugins/RustScan"

if [[ ! -f "$SERVER/paper.jar" ]]; then
    echo "Descargando Paper 1.21.11 build 132..."
    curl -fL "https://fill-data.papermc.io/v1/objects/5ffef465eeeb5f2a3c23a24419d97c51afd7dbb4923ff42df9a3f58bba1ccfba/paper-1.21.11-132.jar" \
        -o "$SERVER/paper.jar"
fi

rm -f "$SERVER/plugins"/RustScan-*.jar
cp "$PLUGIN_JAR" "$SERVER/plugins/RustScan-0.6.0.jar"
rm -rf "$SERVER/plugins/RustScan/exports" "$SERVER/plugins/RustScan/history" \
       "$WEBHOOK_LOG" "$METRICS_OUT" "$HEALTH_OUT"

cat > "$SERVER/plugins/RustScan/config.yml" <<EOF
max-radius: 16
default-radius: 4
block-max-radius: 8
scan:
  max-worlds: 4
  batch-chunks: 8
  tile-fast-path: true
  palette-prefilter: true
  block-budget-ms: 4
  block-y-min: -64
  block-y-max: 128
  max-results: 20
lag:
  entity-weight: 1.0
  tile-weight: 2.0
  hopper-weight: 5.0
  spawner-weight: 3.0
  top-chunks: 10
history:
  max-entries: 20
  directory: history
watch:
  enabled: false
  interval-seconds: 300
  radius: 2
  worlds:
    - world
  lag-threshold: 20.0
  delta-threshold: 4.0
  cooldown-seconds: 0
  webhook-url: "http://127.0.0.1:${WEBHOOK_PORT}/webhook"
metrics:
  enabled: true
  bind: "127.0.0.1"
  port: ${METRICS_PORT}
  path: "/metrics"
export:
  directory: exports
EOF

# Servidor HTTP local para verificar envíos reales de webhook JSON.
python3 - "$WEBHOOK_PORT" "$WEBHOOK_LOG" <<'PY' &
import sys, http.server, socketserver
port = int(sys.argv[1])
log_path = sys.argv[2]

class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length).decode("utf-8", errors="replace")
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(body + "\n")
        self.send_response(204)
        self.end_headers()
    def log_message(self, fmt, *args):
        pass

socketserver.TCPServer.allow_reuse_address = True
with socketserver.TCPServer(("127.0.0.1", port), Handler) as httpd:
    httpd.serve_forever()
PY
WEBHOOK_PID=$!

cleanup() {
    kill "$WEBHOOK_PID" 2>/dev/null || true
}
trap cleanup EXIT

echo "eula=true" > "$SERVER/eula.txt"
cat > "$SERVER/server.properties" <<'EOF'
online-mode=false
level-type=minecraft\:flat
generate-structures=false
spawn-protection=0
view-distance=4
simulation-distance=4
max-players=5
allow-nether=true
motd=RustScan demo
EOF

cd "$SERVER"
rm -f logs/latest.log console.out
rm -f console.fifo
mkfifo console.fifo
exec 3<>console.fifo

JAVA_BIN="/usr/lib/jvm/temurin-21-jdk-amd64/bin/java"
if [[ ! -x "$JAVA_BIN" ]]; then
    JAVA_BIN="java"
fi
"$JAVA_BIN" -Xms512M -Xmx1G -jar paper.jar --nogui <&3 > console.out 2>&1 &
SERVER_PID=$!

echo "Esperando a que Paper arranque..."
READY=0
for _ in $(seq 1 240); do
    if grep -q "Done (" logs/latest.log 2>/dev/null; then
        READY=1
        break
    fi
    if ! kill -0 "$SERVER_PID" 2>/dev/null; then
        echo "El servidor terminó antes de arrancar."
        tail -n 120 console.out
        exit 1
    fi
    sleep 1
done

if [[ "$READY" -ne 1 ]]; then
    echo "Timeout esperando el arranque."
    tail -n 120 console.out
    echo "stop" >&3
    wait "$SERVER_PID" || true
    exit 1
fi

echo "Servidor listo. Preparando fixture..."
echo "$OW forceload add -48 -48 48 48" >&3
sleep 1
echo "$OW gamerule spawn_mobs false" >&3
echo "$OW gamerule advance_time false" >&3
echo "$OW time set midnight" >&3
echo "$OW weather clear" >&3
echo "$OW kill @e[type=minecraft:zombie]" >&3
echo "$OW kill @e[type=minecraft:cow]" >&3
echo "$OW kill @e[type=minecraft:item]" >&3
echo "$OW setblock 33 -60 30 minecraft:air" >&3
sleep 2

for coord in "0 -60 0" "1 -60 0" "2 -60 0" "10 -60 10" "10 -60 11" "11 -60 10" "11 -60 11"; do
    echo "$OW setblock $coord minecraft:diamond_block" >&3
done

echo "$OW setblock 20 -60 20 minecraft:spawner" >&3
echo "$OW setblock 21 -60 20 minecraft:spawner" >&3
echo "$OW setblock 30 -60 30 minecraft:hopper" >&3
echo "$OW setblock 31 -60 30 minecraft:hopper" >&3
echo "$OW setblock 32 -60 30 minecraft:hopper" >&3
echo "$OW setblock 40 -60 40 minecraft:chest" >&3

for i in $(seq 1 20); do
    echo "$OW summon minecraft:zombie 5 -60 5 {NoAI:1b,PersistenceRequired:1b}" >&3
done
for i in $(seq 1 5); do
    echo "$OW summon minecraft:cow 6 -60 6 {NoAI:1b,PersistenceRequired:1b}" >&3
done
sleep 2

echo "$NETHER forceload add -48 -48 48 48" >&3
echo "$NETHER setworldspawn 0 80 0" >&3
echo "$NETHER setblock 0 64 0 minecraft:air" >&3
echo "$NETHER setblock 0 80 0 minecraft:diamond_block" >&3
sleep 2

echo "Ejecutando escaneos..."
echo "rscan blocks minecraft:diamond_block 2 --y -64:-55" >&3
sleep 3
echo "rscan blocks minecraft:chest 0 --at 40,40" >&3
sleep 2
echo "rscan blocks minecraft:spawner 2" >&3
sleep 2
echo "rscan blocks minecraft:hopper 2" >&3
sleep 2
echo "rscan blocks minecraft:spawner,minecraft:hopper 2" >&3
sleep 2
echo "rscan blocks minecraft:diamond_block 2 --world world,world_nether" >&3
sleep 3
echo "rscan export json" >&3
sleep 1
echo "rscan export csv" >&3
sleep 1
echo "rscan entities 2" >&3
sleep 2
echo "rscan entities 2 --type minecraft:zombie" >&3
sleep 2
echo "rscan entities 1 --all-worlds" >&3
sleep 2

echo "Probando watch + alertas + webhook + clusters + heatmap + diff en Rust..."
echo "rscan watch status" >&3
sleep 1
echo "rscan watch on" >&3
sleep 1
echo "rscan watch now" >&3
sleep 3

for i in $(seq 1 5); do
    echo "$OW summon minecraft:zombie 5 -60 5 {NoAI:1b,PersistenceRequired:1b}" >&3
done
echo "$OW setblock 33 -60 30 minecraft:hopper" >&3
sleep 1

echo "rscan watch now" >&3
sleep 3
echo "rscan clusters" >&3
sleep 2
echo "rscan heatmap" >&3
sleep 2
echo "rscan watch status" >&3
sleep 1
echo "rscan watch off" >&3
sleep 1
echo "rscan history 5" >&3
sleep 1
echo "rscan diff" >&3
sleep 2
echo "rscan metrics" >&3
sleep 1

echo "Consultando endpoint Prometheus /metrics y /health en vivo..."
curl -fsS "http://127.0.0.1:${METRICS_PORT}/metrics" -o "$METRICS_OUT"
curl -fsS "http://127.0.0.1:${METRICS_PORT}/health" -o "$HEALTH_OUT"
HTTP_404="$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:${METRICS_PORT}/noexiste")"
HTTP_405="$(curl -sS -X POST -o /dev/null -w '%{http_code}' "http://127.0.0.1:${METRICS_PORT}/metrics")"

echo "rscan status" >&3
sleep 1
echo "rscan export json" >&3
sleep 1
echo "rscan export csv" >&3
sleep 1
echo "rscan reload" >&3
sleep 1

echo "Probando casos de error y entradas inválidas..."
echo "rscan blocks material_inexistente 2" >&3
echo "rscan blocks minecraft:diamond_block 2 --flag-falsa" >&3
echo "rscan lag 2 --world mundo_fantasma" >&3
echo "rscan lag 2 --world world --all-worlds" >&3
echo "rscan blocks minecraft:diamond_block 2 --y malformado" >&3
echo "rscan lag 2 --at malformado" >&3
echo "rscan diff id_inexistente" >&3
echo "rscan export xml" >&3
sleep 1
echo "rscan blocks minecraft:diamond_block 999" >&3
sleep 3

echo "Probando status/cancel con un escaneo grande..."
echo "rscan blocks minecraft:dirt 8" >&3
sleep 0.25
echo "rscan status" >&3
sleep 0.15
echo "rscan cancel" >&3
sleep 2

echo "stop" >&3
wait "$SERVER_PID" || true
exec 3>&-

echo
echo "=== Resultado de la prueba ==="
perl -pe 's/\e\[[0-9;]*m//g' console.out \
    | grep -E "RustScan|ALERTA|Webhook|Watch|Clusters|Heatmap|^\[[0-9:]+ INFO\]: Z|Leyenda:|Historial|Diff |Entidades \(|Tile entities \(|Optimización:|Exportado:|Escaneo cancelado|Métricas" \
    | tail -n 90 || true

echo
echo "=== Prometheus /metrics (extracto) ==="
grep -v '^#' "$METRICS_OUT" || true
echo
echo "=== /health ==="
cat "$HEALTH_OUT" || true
echo

fail() {
    echo
    echo "FALLO: $1"
    echo "Últimas líneas del servidor:"
    tail -n 80 console.out
    exit 1
}

CLEAN="$(perl -pe 's/\e\[[0-9;]*m//g' console.out)"

grep -q "Núcleo RustScan versión 0.6.0" <<<"$CLEAN" || fail "el núcleo nativo no reportó su versión"
grep -q "worker asíncrono" <<<"$CLEAN" || fail "el escaneo no arrancó en el worker asíncrono"
grep -q "palette+secciones" <<<"$CLEAN" || fail "no se activó la ruta snapshot async con palette+secciones"
grep -q "Optimización: palette omitió" <<<"$CLEAN" || fail "no se reportó el salto por palette"
grep -q "ruta tile entities" <<<"$CLEAN" || fail "no se activó la ruta rápida de tile entities"
grep -q "7 × minecraft:diamond_block" <<<"$CLEAN" || fail "no se contaron los 7 bloques de diamante"
grep -q "1 × minecraft:chest en 1 chunks" <<<"$CLEAN" || fail "--at 40,40 no encontró el cofre en 1 chunk"
grep -q "2 × minecraft:spawner" <<<"$CLEAN" || fail "no se contaron los 2 spawners"
grep -q "3 × minecraft:hopper" <<<"$CLEAN" || fail "no se contaron los 3 hoppers"
grep -q "5 × minecraft:spawner,minecraft:hopper" <<<"$CLEAN" || fail "no se contaron los 5 bloques multi-material"
grep -q "en 2 mundos" <<<"$CLEAN" || fail "no se anunció el escaneo multi-mundo"
grep -q "en 3 mundos" <<<"$CLEAN" || fail "no se anunció --all-worlds"
grep -q "8 × minecraft:diamond_block" <<<"$CLEAN" || fail "no se contó el diamante del Nether"
grep -Rqs '"worlds":\["world","world_nether"\]' "$SERVER/plugins/RustScan/exports" \
    || fail "el JSON multi-mundo no contiene la lista de mundos"
grep -Rqs '"world":"world_nether"' "$SERVER/plugins/RustScan/exports" \
    || fail "el JSON multi-mundo no etiqueta los chunks del Nether"
grep -Rqs '^world_nether,' "$SERVER/plugins/RustScan/exports" \
    || fail "el CSV multi-mundo no etiqueta los chunks del Nether"
grep -q "ZOMBIE 20" <<<"$CLEAN" || fail "no se contaron los 20 zombis"
grep -q "20 zombie" <<<"$CLEAN" || fail "el filtro --type zombie no contó 20"
grep -q "Watch activado" <<<"$CLEAN" || fail "watch on no activó el monitor"
grep -q "Watch desactivado" <<<"$CLEAN" || fail "watch off no desactivó el monitor"
grep -q "Umbral de lag superado" <<<"$CLEAN" || fail "no se disparó la alerta por umbral de lag"
grep -q "Pico de lag +7.0" <<<"$CLEAN" || fail "no se disparó la alerta por pico de lag (+7.0)"
grep -q "Webhook enviado (HTTP 204)" <<<"$CLEAN" || fail "no se envió el webhook HTTP"
grep -q "Clusters detectados" <<<"$CLEAN" || fail "no se ejecutó /rscan clusters"
grep -q "40.0 (3 chunks" <<<"$CLEAN" || fail "clusters no agrupó la granja de 3 chunks (score 40.0)"
grep -q "Heatmap world" <<<"$CLEAN" || fail "no se generó el heatmap"
grep -q "máx 30.00 en \[0,0\]" <<<"$CLEAN" || fail "heatmap no ubicó el pico en [0,0]"
grep -q "Historial reciente" <<<"$CLEAN" || fail "no se mostró el historial"
grep -q "Diff " <<<"$CLEAN" || fail "no se ejecutó el diff en Rust"
grep -q "ZOMBIE +5" <<<"$CLEAN" || fail "el diff no detectó +5 ZOMBIE"
grep -q "HOPPER +1" <<<"$CLEAN" || fail "el diff no detectó +1 HOPPER"
grep -q "Métricas Prometheus: ACTIVAS" <<<"$CLEAN" || fail "/rscan metrics no reportó servidor activo"
grep -q "rustscan_server_tps " "$METRICS_OUT" || fail "/metrics no expuso rustscan_server_tps"
grep -q "rustscan_watch_runs_total 2" "$METRICS_OUT" || fail "/metrics no registró 2 rondas watch"
grep -q "rustscan_watch_alerts_total 2" "$METRICS_OUT" || fail "/metrics no registró 2 alertas watch"
grep -q 'rustscan_watch_max_chunk_score{world="world"} 30.00' "$METRICS_OUT" \
    || fail "/metrics no registró max_chunk_score=30.00 para world"
grep -q '"status":"ok"' "$HEALTH_OUT" || fail "/health no devolvió status ok"
grep -q '"version":"0.6.0"' "$HEALTH_OUT" || fail "/health no reportó versión 0.6.0"
grep -q '"engine":"rust"' "$HEALTH_OUT" || fail "/health no reportó engine=rust"
grep -q "Exportado:" <<<"$CLEAN" || fail "no se exportó ningún resultado"
grep -q "Configuración recargada" <<<"$CLEAN" || fail "no se recargó la configuración"
grep -q "Escaneando blocks:" <<<"$CLEAN" || fail "status no mostró progreso del escaneo"
grep -q "Escaneo cancelado" <<<"$CLEAN" || fail "no se canceló el escaneo grande"
test -f "$SERVER/plugins/RustScan/history/index.tsv" || fail "el historial no se persistió en disco"

# Validación HTTP negativa contra el servidor Prometheus en Rust
[[ "$HTTP_404" == "404" ]] || fail "GET /noexiste devolvió HTTP $HTTP_404 en lugar de 404"
[[ "$HTTP_405" == "405" ]] || fail "POST /metrics devolvió HTTP $HTTP_405 en lugar de 405"

# Validación de entradas inválidas y clamping
grep -q "Material inválido: material_inexistente" <<<"$CLEAN" || fail "no se rechazó material_inexistente"
grep -q "Radio máximo permitido: 8. Se usará 8." <<<"$CLEAN" || fail "no se aplicó clamping al radio 999"
grep -q "Flag desconocida: --flag-falsa" <<<"$CLEAN" || fail "no se rechazó --flag-falsa"
grep -q "Mundo no encontrado: mundo_fantasma" <<<"$CLEAN" || fail "no se rechazó mundo_fantasma"
grep -q "Usa --world o --all-worlds, no ambos." <<<"$CLEAN" || fail "no se rechazó --world junto a --all-worlds"
grep -q "Formato de --y inválido. Usa min:max." <<<"$CLEAN" || fail "no se rechazó --y malformado"
grep -q "Formato de --at inválido. Usa x,z." <<<"$CLEAN" || fail "no se rechazó --at malformado"
grep -q "Escaneo no encontrado: id_inexistente" <<<"$CLEAN" || fail "no se rechazó diff id_inexistente"
grep -q "Formato inválido. Usa json o csv." <<<"$CLEAN" || fail "no se rechazó export xml"

# Validación estructural de TODOS los .json exportados
python3 - "$SERVER/plugins/RustScan/exports" <<'PY' || fail "uno o más JSON exportados son inválidos"
import glob, json, os, sys

export_dir = sys.argv[1]
files = sorted(glob.glob(os.path.join(export_dir, "*.json")))
assert len(files) >= 2, f"se esperaban >= 2 archivos JSON en {export_dir}, hay {len(files)}"

required = {
    "scanId": str,
    "type": str,
    "target": str,
    "timestampMs": int,
    "world": str,
    "worlds": list,
    "radius": int,
    "chunksScanned": int,
    "chunksSkipped": int,
    "durationMs": int,
    "total": int,
    "entityTotals": dict,
    "tileTotals": dict,
    "chunks": list,
}

for path in files:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    for key, typ in required.items():
        assert key in data, f"{path}: falta campo obligatorio '{key}'"
        assert isinstance(data[key], typ), f"{path}: campo '{key}' esperado {typ.__name__}, obtuvo {type(data[key]).__name__}"
    assert data["scanId"], f"{path}: scanId vacío"
    assert data["type"] in {"blocks", "entities", "lag"}, f"{path}: tipo inválido {data['type']}"
    assert len(data["worlds"]) >= 1, f"{path}: worlds vacío"
    assert "nearest" in data, f"{path}: falta campo 'nearest'"
    if data["nearest"] is not None:
        for nk in ("world", "x", "y", "z"):
            assert nk in data["nearest"], f"{path}: nearest sin '{nk}'"
    for ch in data["chunks"]:
        for ck in ("world", "chunkX", "chunkZ", "count", "score", "entities", "tiles", "hoppers", "spawners"):
            assert ck in ch, f"{path}: chunk sin '{ck}'"

print(f"JSON exportados validados ({len(files)} archivos):", [os.path.basename(p) for p in files])
PY

# Guardia de salud del servidor (sin excepciones, errores graves ni panics)
HEALTH_ISSUES="$(grep -En "Exception|SEVERE|UnsatisfiedLinkError|panic en" <<<"$CLEAN" || true)"
if [[ -n "$HEALTH_ISSUES" ]]; then
    echo "Se detectaron errores graves en console.out:"
    echo "$HEALTH_ISSUES"
    fail "la guardia de salud del servidor detectó Exception/SEVERE/UnsatisfiedLinkError/panic en"
fi

python3 - "$WEBHOOK_LOG" <<'PY' || fail "payloads JSON de webhook inválidos"
import json, sys
lines = [l.strip() for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
assert len(lines) >= 2, f"se esperaban >= 2 webhooks, llegaron {len(lines)}"
first = json.loads(lines[0])
second = json.loads(lines[1])
assert first["alertType"] == "lag_threshold", first
assert first["hotspot"]["chunkX"] == 0 and first["hotspot"]["chunkZ"] == 0, first
assert second["alertType"] == "lag_threshold_and_spike", second
assert second["deltaScore"] >= 7.0, second
assert second["hotspot"]["chunkX"] == 2 and second["hotspot"]["chunkZ"] == 1, second
print("Webhooks validados:", first["alertType"], "->", second["alertType"], "delta:", second["deltaScore"])
PY

echo
echo "OK: prueba de integración completada."
