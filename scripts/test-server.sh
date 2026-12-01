#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SERVER="$ROOT/server"
PLUGIN_JAR="$ROOT/plugin/target/AnvilEye-1.0.0.jar"
OW="execute in minecraft:overworld run"
NETHER="execute in minecraft:the_nether run"
WEBHOOK_PORT=18923
METRICS_PORT=19125
WEBHOOK_LOG="$SERVER/webhook-received.jsonl"
METRICS_OUT="$SERVER/metrics-scrape.txt"
HEALTH_OUT="$SERVER/health-scrape.json"
METRICS_AUTH=(-H "Authorization: Bearer integration-secret")

mkdir -p "$SERVER/plugins/AnvilEye"

if [[ ! -f "$SERVER/paper.jar" ]]; then
    echo "Descargando Paper 1.21.11 build 132..."
    curl -fL "https://fill-data.papermc.io/v1/objects/5ffef465eeeb5f2a3c23a24419d97c51afd7dbb4923ff42df9a3f58bba1ccfba/paper-1.21.11-132.jar" \
        -o "$SERVER/paper.jar"
fi

rm -f "$SERVER/plugins"/AnvilEye-*.jar
find "$SERVER/plugins" -maxdepth 1 -type f \( -name "AnvilEye-*.jar" -o -name "RustScan-*.jar" \) -delete
cp "$PLUGIN_JAR" "$SERVER/plugins/AnvilEye-1.0.0.jar"
rm -rf "$SERVER/plugins/AnvilEye/exports" "$SERVER/plugins/AnvilEye/history" \
       "$WEBHOOK_LOG" "$METRICS_OUT" "$HEALTH_OUT"

cat > "$SERVER/plugins/AnvilEye/config.yml" <<EOF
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
  web-enabled: true
  auth-token: "integration-secret"
export:
  directory: exports
offline:
  threads: 4
  max-radius: 512
  save-before-scan: false
health:
  bloat-kb: 256
  tile-bloat-kb: 64
  entity-threshold: 50
  tile-threshold: 32
  hopper-threshold: 16
  score-threshold: 20.0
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
SERVER_PID=""

cleanup() {
    if [[ -n "${SERVER_PID:-}" ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
        echo "stop" >&3 2>/dev/null || true
        for _ in $(seq 1 15); do
            kill -0 "$SERVER_PID" 2>/dev/null || break
            sleep 1
        done
        kill "$SERVER_PID" 2>/dev/null || true
    fi
    exec 3>&- 2>/dev/null || true
    rm -f "$SERVER/console.fifo"
    kill "$WEBHOOK_PID" 2>/dev/null || true
}
trap cleanup EXIT

# Verifica que el receptor webhook arrancó correctamente en el puerto local
sleep 0.2
kill -0 "$WEBHOOK_PID" 2>/dev/null || { echo "Error: el receptor webhook en puerto $WEBHOOK_PORT no pudo iniciar"; exit 1; }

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
motd=AnvilEye demo
EOF

cd "$SERVER"
rm -f logs/latest.log console.out web-*.json web-*.html
rm -f console.fifo
mkfifo console.fifo
exec 3<>console.fifo

JAVA_BIN="${JAVA_HOME:-}/bin/java"
if [[ ! -x "$JAVA_BIN" ]]; then
    JAVA_BIN="/usr/lib/jvm/temurin-21-jdk-amd64/bin/java"
fi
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
echo "$OW setblock 4 -60 0 minecraft:oak_stairs[facing=north]" >&3
echo "$OW setblock 5 -60 0 minecraft:oak_stairs[facing=south]" >&3
# Inventario real 1.21.11 para probar /rscan offline items (cofre + shulker anidada + hopper) y /rscan audit (espada Sharpness 10 + bedrock)
echo "$OW item replace block 40 -60 40 container.0 with minecraft:netherite_ingot 16" >&3
echo "$OW item replace block 40 -60 40 container.1 with minecraft:red_shulker_box[minecraft:container=[{slot:0,item:{id:\"minecraft:netherite_ingot\",count:64}}]]" >&3
echo "$OW item replace block 40 -60 40 container.2 with minecraft:diamond_sword[minecraft:enchantments={\"minecraft:sharpness\":10}]" >&3
echo "$OW item replace block 40 -60 40 container.3 with minecraft:bedrock 3" >&3
echo "$OW item replace block 30 -60 30 container.0 with minecraft:netherite_ingot 4" >&3

# Crear playerdata/<uuid>.dat real (GZip NBT) + usercache.json para probar /rscan players y /rscan audit
mkdir -p "$SERVER/world/playerdata"
python3 - "$SERVER/world/playerdata" "$SERVER/usercache.json" <<'PY'
import gzip, os, struct, sys

pdir, ucache = sys.argv[1], sys.argv[2]
uuid = "11111111-2222-3333-4444-555555555555"

buf = bytearray()
def u8(v): buf.append(v & 0xff)
def i32(v): buf.extend(struct.pack('>i', v))
def f64(v): buf.extend(struct.pack('>d', v))
def s(txt):
    b = txt.encode('utf-8')
    buf.extend(struct.pack('>H', len(b)))
    buf.extend(b)

u8(10); s("")
u8(8); s("Dimension"); s("minecraft:overworld")
u8(9); s("Pos"); u8(6); i32(3); f64(8.5); f64(-60.0); f64(8.5)
# Inventory: 10 netherite_ingot
u8(9); s("Inventory"); u8(10); i32(1)
u8(8); s("id"); s("minecraft:netherite_ingot")
u8(3); s("count"); i32(10)
u8(0)
# EnderItems: shulker con 20 netherite_ingot + stack ilegal x2 de totems
u8(9); s("EnderItems"); u8(10); i32(2)
u8(8); s("id"); s("minecraft:purple_shulker_box")
u8(3); s("count"); i32(1)
u8(10); s("components")
u8(9); s("minecraft:container"); u8(10); i32(1)
u8(3); s("slot"); i32(0)
u8(10); s("item")
u8(8); s("id"); s("minecraft:netherite_ingot")
u8(3); s("count"); i32(20)
u8(0)
u8(0)
u8(0)
u8(0)
u8(8); s("id"); s("minecraft:totem_of_undying")
u8(3); s("count"); i32(2)
u8(0)
u8(0)

with gzip.open(os.path.join(pdir, f"{uuid}.dat"), "wb") as f:
    f.write(buf)
with open(ucache, "w", encoding="utf-8") as f:
    f.write(f'[{{"name":"OfflineSteve","uuid":"{uuid}","expiresOn":"2027-01-01 00:00:00 +0000"}}]\n')
PY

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
echo "rscan blocks minecraft:oak_stairs 1 --y -64:-55" >&3
sleep 2
echo "rscan blocks minecraft:chest 0 --at 40,40" >&3
sleep 2
echo "rscan blocks minecraft:spawner 2 --export" >&3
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
echo "rscan lag 2" >&3
sleep 2

echo "Probando watch + alertas + webhook + clusters + heatmap + diff en Rust..."
echo "rscan watch status" >&3
sleep 1
echo "rscan watch on" >&3
sleep 1
echo "rscan watch now" >&3
sleep 3

for i in $(seq 1 5); do
    echo "$OW summon minecraft:zombie 7 -60 5 {NoAI:1b,PersistenceRequired:1b}" >&3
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
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/metrics" -o "$METRICS_OUT"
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

echo "Probando escaneos OFFLINE (.mca) directos en Rust (Overworld + Nether)..."
echo "save-all flush" >&3
sleep 2
echo "rscan offline blocks minecraft:diamond_block all --world world,world_nether --export" >&3
sleep 3
echo "rscan offline blocks minecraft:oak_stairs 2 --y -64:-55" >&3
sleep 2
echo "rscan offline entities 2 --type minecraft:zombie" >&3
sleep 2
echo "rscan offline lag 2" >&3
sleep 2
echo "rscan clusters" >&3
sleep 1
echo "rscan offline items minecraft:netherite_ingot all --export" >&3
sleep 2
echo "rscan items minecraft:netherite_ingot all --min 10" >&3
sleep 2
echo "rscan offline health 2 --bloat-kb 20 --export" >&3
sleep 2
echo "rscan players minecraft:netherite_ingot --export" >&3
sleep 2
echo "rscan items minecraft:netherite_ingot all --players" >&3
sleep 2
echo "rscan audit 2 --export" >&3
sleep 2
echo "rscan web" >&3
sleep 1

echo "Consultando Panel Web interactivo y API JSON embebida en Rust..."
WEB_HTML="$SERVER/web-dashboard.html"
WEB_OV="$SERVER/web-overview.json"
WEB_HIST="$SERVER/web-history.json"
WEB_SCAN="$SERVER/web-scan-latest.json"
WEB_CSV="$SERVER/web-scan-latest.csv"
WEB_CLUST="$SERVER/web-clusters-latest.json"
curl -fsS "http://127.0.0.1:${METRICS_PORT}/" -o "$WEB_HTML"
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/api/overview" -o "$WEB_OV"
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/api/history" -o "$WEB_HIST"
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/api/scan/latest" -o "$WEB_SCAN"
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/api/scan/latest.csv" -o "$WEB_CSV"
curl -fsS "${METRICS_AUTH[@]}" "http://127.0.0.1:${METRICS_PORT}/api/clusters/latest" -o "$WEB_CLUST"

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
SERVER_EXIT=0
wait "$SERVER_PID" || SERVER_EXIT=$?
exec 3>&-

echo
echo "=== Resultado de la prueba ==="
perl -pe 's/\e\[[0-9;]*m//g' console.out \
    | grep -E "AnvilEye|Offline \(|Auditoría|Panel Web|NBT total:|Desglose:|shulker/bundle|OfflineSteve|ALERTA|Webhook|Watch|Clusters|Heatmap|^\[[0-9:]+ INFO\]: Z|Leyenda:|Historial|Diff |Entidades \(|Tile entities \(|Optimización:|Exportado:|Escaneo cancelado|Métricas" \
    | tail -n 150 || true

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

[[ "$SERVER_EXIT" -eq 0 ]] || fail "Paper terminó con código de salida $SERVER_EXIT (posible crash JVM/JNI)"

CLEAN="$(perl -pe 's/\e\[[0-9;]*m//g' console.out)"

grep -q "Núcleo AnvilEye versión 1.0.0" <<<"$CLEAN" || fail "el núcleo nativo no reportó su versión 1.0.0"
grep -q "worker asíncrono" <<<"$CLEAN" || fail "el escaneo no arrancó en el worker asíncrono"
grep -q "palette+secciones" <<<"$CLEAN" || fail "no se activó la ruta snapshot async con palette+secciones"
grep -q "ruta snapshot async (secciones)" <<<"$CLEAN" || fail "no se probó la ruta snapshot async para bloque con propiedades (oak_stairs)"
grep -q "Optimización: palette omitió 24 chunks" <<<"$CLEAN" || fail "palette no omitió exactamente 24/25 chunks"
grep -q "Optimización: palette omitió 48 chunks" <<<"$CLEAN" || fail "palette no omitió exactamente 48/50 chunks multi-mundo"
grep -q "ruta tile entities" <<<"$CLEAN" || fail "no se activó la ruta rápida de tile entities"
grep -q "7 × minecraft:diamond_block en 25 chunks" <<<"$CLEAN" || fail "no se contaron los 7 diamantes en 25 chunks (--y -64:-55)"
grep -q "2 × minecraft:oak_stairs en 9 chunks" <<<"$CLEAN" || fail "no se contaron los 2 oak_stairs con distintos estados (north+south)"
grep -q "1 × minecraft:chest en 1 chunks" <<<"$CLEAN" || fail "--at 40,40 no encontró el cofre en 1 chunk"
grep -q "2 × minecraft:spawner en 25 chunks" <<<"$CLEAN" || fail "no se contaron los 2 spawners"
grep -q "3 × minecraft:hopper en 25 chunks" <<<"$CLEAN" || fail "no se contaron los 3 hoppers"
grep -q "5 × minecraft:spawner,minecraft:hopper en 25 chunks" <<<"$CLEAN" || fail "no se contaron los 5 bloques multi-material"
grep -q "en 2 mundos" <<<"$CLEAN" || fail "no se anunció el escaneo multi-mundo"
grep -q "en 3 mundos" <<<"$CLEAN" || fail "no se anunció --all-worlds"
grep -q "8 × minecraft:diamond_block en 50 chunks" <<<"$CLEAN" || fail "no se contó el diamante del Nether"
grep -Rqs '"worlds":\["world","world_nether"\]' "$SERVER/plugins/AnvilEye/exports" \
    || fail "el JSON multi-mundo no contiene la lista de mundos"
grep -Rqs '"world":"world_nether"' "$SERVER/plugins/AnvilEye/exports" \
    || fail "el JSON multi-mundo no etiqueta los chunks del Nether"
grep -Rqs '^world_nether,' "$SERVER/plugins/AnvilEye/exports" \
    || fail "el CSV multi-mundo no etiqueta los chunks del Nether"
grep -q "Top: ZOMBIE 20, COW 5" <<<"$CLEAN" || fail "entities 2 no reportó Top: ZOMBIE 20, COW 5"
grep -q "20 zombie" <<<"$CLEAN" || fail "el filtro --type zombie no contó 20"
grep -q "Top chunks por lag (25 chunks" <<<"$CLEAN" || fail "/rscan lag 2 no generó el ranking de lag"
grep -q "1\. \[0,0\] 25\.0" <<<"$CLEAN" || fail "/rscan lag 2 no rankeó [0,0] con 25.0"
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
grep -Eq "^anvileye_server_tps [0-9]+\.[0-9]+$" "$METRICS_OUT" || fail "/metrics no expuso anvileye_server_tps numérico"
grep -q "anvileye_watch_runs_total 2" "$METRICS_OUT" || fail "/metrics no registró 2 rondas watch"
grep -q "anvileye_watch_alerts_total 2" "$METRICS_OUT" || fail "/metrics no registró 2 alertas watch"
grep -q 'anvileye_watch_max_chunk_score{world="world"} 30.00' "$METRICS_OUT" \
    || fail "/metrics no registró max_chunk_score=30.00 para world"
grep -q '"status":"ok"' "$HEALTH_OUT" || fail "/health no devolvió status ok"
grep -q '"version":"1.0.0"' "$HEALTH_OUT" || fail "/health no reportó versión 1.0.0"
grep -q '"engine":"rust"' "$HEALTH_OUT" || fail "/health no reportó engine=rust"
grep -q "Configuración recargada" <<<"$CLEAN" || fail "no se recargó la configuración"

# Validaciones de escaneo offline (.mca) directo en Rust
grep -q "Escaneo offline (.mca) blocks minecraft:diamond_block en 2 mundos (todas las regiones .mca" <<<"$CLEAN" \
    || fail "no se anunció el escaneo offline multi-mundo de todas las regiones"
grep -Eq "8 × minecraft:diamond_block en [0-9]{3,} chunks" <<<"$CLEAN" \
    || fail "el escaneo offline multi-mundo no encontró los 8 diamantes en cientos de chunks .mca"
grep -Eq "Offline \(\.mca\): [0-9]+/[0-9]+ regiones · [0-9]+ hilos? · [0-9]+ chunks/s" <<<"$CLEAN" \
    || fail "el escaneo offline no reportó resumen de regiones/hilos/chunks por segundo"
grep -q "2 × minecraft:oak_stairs en 25 chunks" <<<"$CLEAN" \
    || fail "el escaneo offline no encontró los 2 oak_stairs en radio 2 (25 chunks)"
grep -q "25 zombie · 7 tile entities · 25 chunks" <<<"$CLEAN" \
    || fail "el escaneo offline de entidades no contó 25 zombis y 7 tile entities en radio 2"
grep -q "1\. \[0,0\] 30\.0 (ent 30, tiles 0, hoppers 0, spawners 0)" <<<"$CLEAN" \
    || fail "el escaneo offline lag no coincidió con score 30.0 en [0,0]"

# Validaciones de buscador offline de ítems + shulkers y auditoría de salud (.mca)
grep -q "84 × minecraft:netherite_ingot en 2 contenedores" <<<"$CLEAN" \
    || fail "offline items no encontró 84 netherite_ingot en 2 contenedores (cofre+shulker y hopper)"
grep -q "(40, -60, 40) CHEST — 80 ítems (64 en shulker/bundle)" <<<"$CLEAN" \
    || fail "offline items no detectó los 64 ítems anidados en la shulker del cofre (40,-60,40)"
grep -q "80 × minecraft:netherite_ingot en 1 contenedor" <<<"$CLEAN" \
    || fail "--min 10 no filtró el hopper de 4 ítems"
grep -q "Auditoría de salud:" <<<"$CLEAN" \
    || fail "offline health no ejecutó la auditoría de salud"
grep -q "NBT total:" <<<"$CLEAN" \
    || fail "offline health no reportó el total de NBT"
grep -Eq "Desglose: corruptos 0 · bloat/book-ban [1-9][0-9]* · lag dormido [1-9][0-9]*" <<<"$CLEAN" \
    || fail "offline health no detectó bloat (>=20 KiB) y lag dormido (>=20.0)"

# Validaciones de playerdata/*.dat, auditoría anti-ilegales y Panel Web Rust
grep -q "30 × minecraft:netherite_ingot en 2 contenedores (1 jugadores" <<<"$CLEAN" \
    || fail "/rscan players no contó 30 netherite_ingot en OfflineSteve (10 inv + 20 ender shulker)"
grep -q "PLAYER:OfflineSteve:EnderChest — 20 ítems (20 en shulker/bundle)" <<<"$CLEAN" \
    || fail "/rscan players no detectó la shulker dentro del EnderChest de OfflineSteve"
grep -q "114 × minecraft:netherite_ingot en 4 contenedores" <<<"$CLEAN" \
    || fail "/rscan items --players no combinó mundo (84) + jugador offline (30) = 114"
grep -q "Auditoría anti-ilegales: 3 hallazgos ilegales (3 críticos, 0 avisos)" <<<"$CLEAN" \
    || fail "/rscan audit no detectó exactamente los 3 hallazgos ilegales (bedrock, sharpness 10, totem x2)"
grep -q "Desglose: prohibidos 1 · encantamientos 1 · stacks 1 · pociones 0" <<<"$CLEAN" \
    || fail "/rscan audit no desglosó prohibidos 1, encantamientos 1, stacks 1"
grep -q "Panel Web interactivo: http://127.0.0.1:${METRICS_PORT}/" <<<"$CLEAN" \
    || fail "/rscan web no mostró la URL del Panel Web interactivo"

grep -q "<title>AnvilEye — Dashboard</title>" "$WEB_HTML" || fail "GET / no devolvió el HTML del Panel Web"
grep -q "severity,category,world,chunkX,chunkZ,x,y,z,nbtBytes,riskScore,detail" "$WEB_CSV" \
    || fail "GET /api/scan/latest.csv no devolvió CSV de hallazgos para audit"
python3 - "$WEB_OV" "$WEB_HIST" "$WEB_SCAN" "$WEB_CLUST" <<'PY' || fail "API JSON del Panel Web inválida"
import json, sys
ov = json.load(open(sys.argv[1]))
hist = json.load(open(sys.argv[2]))
scan = json.load(open(sys.argv[3]))
clust = json.load(open(sys.argv[4]))
assert ov["version"] == "1.0.0" and ov["engine"] == "rust" and ov["totalScans"] >= 10, ov
assert len(hist) >= 10, len(hist)
assert scan["type"] == "audit" and len(scan.get("findings", [])) == 3, scan
assert clust["scanId"] == scan["scanId"] and "clusters" in clust, clust
print(f"Panel Web API validado: {len(hist)} scans en historial, último={scan['scanId']} ({scan['type']})")
PY
grep -q "Escaneando blocks:" <<<"$CLEAN" || fail "status no mostró progreso del escaneo"
grep -q "Escaneo cancelado" <<<"$CLEAN" || fail "no se canceló el escaneo grande"
test -f "$SERVER/plugins/AnvilEye/history/index.tsv" || fail "el historial no se persistió en disco"

# Verificar contenido de index.tsv y que el escaneo cancelado NO entró en historial
CANCELLED_ID="$(grep -E "Escaneo [0-9a-f]{8} en worker asíncrono \(1 mundo\(s\), 289 chunks\)" <<<"$CLEAN" | tail -n 1 | sed -E 's/.*Escaneo ([0-9a-f]{8}) .*/\1/')"
[[ -n "$CANCELLED_ID" ]] || fail "no se identificó el ID del escaneo cancelado"
! grep -qx "$CANCELLED_ID" "$SERVER/plugins/AnvilEye/history/index.tsv" \
    || fail "el escaneo cancelado $CANCELLED_ID apareció en history/index.tsv"
HIST_COUNT="$(wc -l < "$SERVER/plugins/AnvilEye/history/index.tsv")"
[[ "$HIST_COUNT" -ge 10 ]] || fail "se esperaban >= 10 entradas en history/index.tsv, hay $HIST_COUNT"

# Validación HTTP negativa contra el servidor Prometheus en Rust
[[ "$HTTP_404" == "404" ]] || fail "GET /noexiste devolvió HTTP $HTTP_404 en lugar de 404"
[[ "$HTTP_405" == "405" ]] || fail "POST /metrics devolvió HTTP $HTTP_405 en lugar de 405"

# Validación de entradas inválidas y clamping real (radio 999 -> 8 -> 289 chunks, 121 cargados)
grep -q "Material inválido: material_inexistente" <<<"$CLEAN" || fail "no se rechazó material_inexistente"
grep -q "Radio máximo permitido: 8. Se usará 8." <<<"$CLEAN" || fail "no se aplicó clamping al radio 999"
grep -q "7 × minecraft:diamond_block en 121 chunks" <<<"$CLEAN" || fail "el escaneo clampeado a radio 8 no completó sobre 121 chunks"
grep -q "Flag desconocida: --flag-falsa" <<<"$CLEAN" || fail "no se rechazó --flag-falsa"
grep -q "Mundo no encontrado: mundo_fantasma" <<<"$CLEAN" || fail "no se rechazó mundo_fantasma"
grep -q "Usa --world o --all-worlds, no ambos." <<<"$CLEAN" || fail "no se rechazó --world junto a --all-worlds"
grep -q "Formato de --y inválido. Usa min:max." <<<"$CLEAN" || fail "no se rechazó --y malformado"
grep -q "Formato de --at inválido. Usa x,z." <<<"$CLEAN" || fail "no se rechazó --at malformado"
grep -q "Escaneo no encontrado: id_inexistente" <<<"$CLEAN" || fail "no se rechazó diff id_inexistente"
grep -q "Formato inválido. Usa json o csv." <<<"$CLEAN" || fail "no se rechazó export xml"

# Validación estructural de TODOS los .json y .csv exportados (incluye --export de spawners)
python3 - "$SERVER/plugins/AnvilEye/exports" <<'PY' || fail "uno o más archivos exportados son inválidos"
import csv, glob, json, os, sys

export_dir = sys.argv[1]
json_files = sorted(glob.glob(os.path.join(export_dir, "*.json")))
csv_files = sorted(glob.glob(os.path.join(export_dir, "*.csv")))
assert len(json_files) >= 7, f"se esperaban >= 7 JSON (incl. --export offline), hay {len(json_files)}"
assert len(csv_files) >= 2, f"se esperaban >= 2 CSV, hay {len(csv_files)}"

required = {
    "scanId": str, "type": str, "target": str, "timestampMs": int,
    "world": str, "worlds": list, "radius": int, "chunksScanned": int,
    "chunksSkipped": int, "durationMs": int, "total": int,
    "entityTotals": dict, "tileTotals": dict, "chunks": list,
}

seen_containers = False
seen_findings = False
for path in json_files:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    for key, typ in required.items():
        assert key in data, f"{path}: falta campo obligatorio '{key}'"
        assert isinstance(data[key], typ), f"{path}: '{key}' tipo inválido"
    assert data["scanId"] and data["type"] in {"blocks", "entities", "lag", "items", "players", "health", "audit"}
    assert len(data["worlds"]) >= 1 and "nearest" in data
    if data["type"] in {"items", "players"} and data.get("containers"):
        seen_containers = True
    if data["type"] in {"health", "audit"} and data.get("findings"):
        seen_findings = True
        for fnd in data["findings"]:
            assert "x" in fnd and "y" in fnd and "z" in fnd, f"{path}: finding sin coordenadas x/y/z"
    for ch in data["chunks"]:
        for ck in ("world", "chunkX", "chunkZ", "count", "score", "entities", "tiles", "hoppers", "spawners"):
            assert ck in ch, f"{path}: chunk sin '{ck}'"
assert seen_containers, "ningún JSON exportado incluyó containers"
assert seen_findings, "ningún JSON exportado incluyó findings"

for path in csv_files:
    with open(path, encoding="utf-8", newline="") as f:
        rows = list(csv.reader(f))
    assert rows[0] == ["world", "chunkX", "chunkZ", "count", "score", "entities", "tiles", "hoppers", "spawners"], path
    assert len(rows) > 1, f"{path}: CSV sin filas"
    for r in rows[1:]:
        assert len(r) == 9, f"{path}: fila con {len(r)} columnas"

print(f"Exports validados: {len(json_files)} JSON + {len(csv_files)} CSV")
PY

# Guardia estricta de salud del servidor (cubre Paper ERROR]:, panics Rust, crashes JVM y solapamientos)
HEALTH_ISSUES="$(grep -En "\[[0-9:]+ ERROR\]:|Exception|SEVERE|UnsatisfiedLinkError|NoSuchMethodError|LinkageError|OutOfMemoryError|panic en|panicked at|A fatal error has been detected|Ya hay un escaneo en curso" <<<"$CLEAN" || true)"
if [[ -n "$HEALTH_ISSUES" ]]; then
    echo "Se detectaron errores graves en console.out:"
    echo "$HEALTH_ISSUES"
    fail "la guardia estricta de salud del servidor detectó errores/panics/solapamientos"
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
