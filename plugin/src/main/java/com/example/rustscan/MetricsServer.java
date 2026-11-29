package com.example.rustscan;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import org.bukkit.Bukkit;
import org.bukkit.command.CommandSender;
import org.bukkit.scheduler.BukkitTask;

import java.io.IOException;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Endpoint HTTP ligero (sin dependencias externas) para exponer métricas en
 * formato Prometheus/OpenMetrics (/metrics) y estado (/health).
 */
public final class MetricsServer {

    private final RustScanPlugin plugin;
    private final Map<String, AtomicLong> scansByType = new ConcurrentHashMap<>();
    private final Map<String, Long> lastDurationMs = new ConcurrentHashMap<>();
    private final Map<String, Integer> lastChunks = new ConcurrentHashMap<>();
    private final Map<String, Double> watchMaxScoreByWorld = new ConcurrentHashMap<>();
    private final Map<String, Long> watchEntitiesByWorld = new ConcurrentHashMap<>();
    private final Map<String, Long> watchTilesByWorld = new ConcurrentHashMap<>();
    private final AtomicLong watchRuns = new AtomicLong();
    private final AtomicLong watchAlerts = new AtomicLong();

    private volatile double cachedTps = 20.0;
    private volatile double cachedMspt = 0.0;

    private HttpServer server;
    private ExecutorService executor;
    private BukkitTask samplerTask;
    private String boundEndpoint = "";

    public MetricsServer(RustScanPlugin plugin) {
        this.plugin = plugin;
    }

    public void start(Config config) {
        stop();
        if (!config.metricsEnabled) {
            return;
        }

        try {
            InetSocketAddress addr = new InetSocketAddress(config.metricsBind, config.metricsPort);
            HttpServer http = HttpServer.create(addr, 0);
            ExecutorService pool = Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "RustScan-Metrics");
                t.setDaemon(true);
                return t;
            });
            http.setExecutor(pool);
            http.createContext(config.metricsPath, this::handleMetrics);
            http.createContext("/health", this::handleHealth);
            http.start();

            this.server = http;
            this.executor = pool;
            this.boundEndpoint = "http://" + config.metricsBind + ":" + config.metricsPort + config.metricsPath;
            this.samplerTask = Bukkit.getScheduler().runTaskTimer(plugin, this::sampleServer, 1L, 20L);
            plugin.getLogger().info("Métricas Prometheus activas en " + boundEndpoint);
        } catch (IOException e) {
            plugin.getLogger().warning("No se pudo iniciar el servidor de métricas: " + e.getMessage());
        }
    }

    public void stop() {
        if (samplerTask != null) {
            samplerTask.cancel();
            samplerTask = null;
        }
        if (server != null) {
            server.stop(0);
            server = null;
        }
        if (executor != null) {
            executor.shutdownNow();
            executor = null;
        }
        boundEndpoint = "";
    }

    public void recordScan(ScanResult result) {
        scansByType.computeIfAbsent(result.type, k -> new AtomicLong()).incrementAndGet();
        lastDurationMs.put(result.type, result.durationMs);
        lastChunks.put(result.type, result.chunksScanned);
    }

    public void recordWatchRun(ScanResult result, boolean alerted) {
        watchRuns.incrementAndGet();
        if (alerted) {
            watchAlerts.incrementAndGet();
        }

        Map<String, Double> maxScore = new ConcurrentHashMap<>();
        Map<String, Long> ents = new ConcurrentHashMap<>();
        Map<String, Long> tiles = new ConcurrentHashMap<>();
        for (String w : result.worlds) {
            maxScore.put(w, 0.0);
            ents.put(w, 0L);
            tiles.put(w, 0L);
        }
        for (ChunkResult c : result.chunks) {
            maxScore.merge(c.world, c.score, Math::max);
            ents.merge(c.world, c.entities, Long::sum);
            tiles.merge(c.world, c.tiles, Long::sum);
        }
        watchMaxScoreByWorld.putAll(maxScore);
        watchEntitiesByWorld.putAll(ents);
        watchTilesByWorld.putAll(tiles);
    }

    public void status(CommandSender sender) {
        if (server == null) {
            sender.sendMessage("§b[RustScan] §fMétricas Prometheus: §7desactivadas §7(activa metrics.enabled en config.yml)");
            return;
        }
        long totalScans = scansByType.values().stream().mapToLong(AtomicLong::get).sum();
        sender.sendMessage("§b[RustScan] §fMétricas Prometheus: §aACTIVAS §7en §f" + boundEndpoint);
        sender.sendMessage("§7Escaneos: §f" + totalScans
                + " §7· watch rondas: §f" + watchRuns.get()
                + " §7· alertas: §f" + watchAlerts.get()
                + " §7· TPS: §f" + String.format(Locale.ROOT, "%.2f", cachedTps)
                + " §7· MSPT: §f" + String.format(Locale.ROOT, "%.2f", cachedMspt));
    }

    private void sampleServer() {
        try {
            double[] tps = Bukkit.getTPS();
            if (tps != null && tps.length > 0) {
                cachedTps = Math.min(20.0, tps[0]);
            }
            cachedMspt = Bukkit.getAverageTickTime();
        } catch (Throwable ignored) {
            // mantener último valor
        }
    }

    private void handleMetrics(HttpExchange exchange) throws IOException {
        if (!"GET".equalsIgnoreCase(exchange.getRequestMethod())) {
            exchange.sendResponseHeaders(405, -1);
            exchange.close();
            return;
        }
        byte[] body = renderPrometheus().getBytes(StandardCharsets.UTF_8);
        exchange.getResponseHeaders().set("Content-Type", "text/plain; version=0.0.4; charset=utf-8");
        exchange.sendResponseHeaders(200, body.length);
        try (OutputStream os = exchange.getResponseBody()) {
            os.write(body);
        }
    }

    private void handleHealth(HttpExchange exchange) throws IOException {
        if (!"GET".equalsIgnoreCase(exchange.getRequestMethod())) {
            exchange.sendResponseHeaders(405, -1);
            exchange.close();
            return;
        }
        String json = String.format(Locale.ROOT,
                "{\"status\":\"ok\",\"version\":\"%s\",\"tps\":%.2f,\"mspt\":%.2f,\"watchRuns\":%d,\"watchAlerts\":%d}",
                NativeBridge.version(), cachedTps, cachedMspt, watchRuns.get(), watchAlerts.get());
        byte[] body = json.getBytes(StandardCharsets.UTF_8);
        exchange.getResponseHeaders().set("Content-Type", "application/json; charset=utf-8");
        exchange.sendResponseHeaders(200, body.length);
        try (OutputStream os = exchange.getResponseBody()) {
            os.write(body);
        }
    }

    private String renderPrometheus() {
        StringBuilder sb = new StringBuilder(1024);

        sb.append("# HELP rustscan_server_tps Paper server 1-minute TPS.\n");
        sb.append("# TYPE rustscan_server_tps gauge\n");
        sb.append("rustscan_server_tps ").append(String.format(Locale.ROOT, "%.2f", cachedTps)).append('\n');

        sb.append("# HELP rustscan_server_mspt Paper average tick time in milliseconds.\n");
        sb.append("# TYPE rustscan_server_mspt gauge\n");
        sb.append("rustscan_server_mspt ").append(String.format(Locale.ROOT, "%.2f", cachedMspt)).append('\n');

        sb.append("# HELP rustscan_scans_total Completed RustScan operations by type.\n");
        sb.append("# TYPE rustscan_scans_total counter\n");
        for (Map.Entry<String, AtomicLong> e : scansByType.entrySet()) {
            sb.append("rustscan_scans_total{type=\"").append(label(e.getKey())).append("\"} ")
                    .append(e.getValue().get()).append('\n');
        }

        sb.append("# HELP rustscan_last_scan_duration_ms Duration of the last scan by type.\n");
        sb.append("# TYPE rustscan_last_scan_duration_ms gauge\n");
        for (Map.Entry<String, Long> e : lastDurationMs.entrySet()) {
            sb.append("rustscan_last_scan_duration_ms{type=\"").append(label(e.getKey())).append("\"} ")
                    .append(e.getValue()).append('\n');
        }

        sb.append("# HELP rustscan_last_scan_chunks Chunks scanned in the last scan by type.\n");
        sb.append("# TYPE rustscan_last_scan_chunks gauge\n");
        for (Map.Entry<String, Integer> e : lastChunks.entrySet()) {
            sb.append("rustscan_last_scan_chunks{type=\"").append(label(e.getKey())).append("\"} ")
                    .append(e.getValue()).append('\n');
        }

        sb.append("# HELP rustscan_watch_runs_total Total watch monitor runs.\n");
        sb.append("# TYPE rustscan_watch_runs_total counter\n");
        sb.append("rustscan_watch_runs_total ").append(watchRuns.get()).append('\n');

        sb.append("# HELP rustscan_watch_alerts_total Total watch monitor alerts fired.\n");
        sb.append("# TYPE rustscan_watch_alerts_total counter\n");
        sb.append("rustscan_watch_alerts_total ").append(watchAlerts.get()).append('\n');

        if (!watchMaxScoreByWorld.isEmpty()) {
            sb.append("# HELP rustscan_watch_max_chunk_score Highest chunk lag score observed by watch per world.\n");
            sb.append("# TYPE rustscan_watch_max_chunk_score gauge\n");
            for (Map.Entry<String, Double> e : watchMaxScoreByWorld.entrySet()) {
                sb.append("rustscan_watch_max_chunk_score{world=\"").append(label(e.getKey())).append("\"} ")
                        .append(String.format(Locale.ROOT, "%.2f", e.getValue())).append('\n');
            }
        }

        if (!watchEntitiesByWorld.isEmpty()) {
            sb.append("# HELP rustscan_watch_total_entities Total entities observed by watch per world.\n");
            sb.append("# TYPE rustscan_watch_total_entities gauge\n");
            for (Map.Entry<String, Long> e : watchEntitiesByWorld.entrySet()) {
                sb.append("rustscan_watch_total_entities{world=\"").append(label(e.getKey())).append("\"} ")
                        .append(e.getValue()).append('\n');
            }
        }

        if (!watchTilesByWorld.isEmpty()) {
            sb.append("# HELP rustscan_watch_total_tiles Total tile entities observed by watch per world.\n");
            sb.append("# TYPE rustscan_watch_total_tiles gauge\n");
            for (Map.Entry<String, Long> e : watchTilesByWorld.entrySet()) {
                sb.append("rustscan_watch_total_tiles{world=\"").append(label(e.getKey())).append("\"} ")
                        .append(e.getValue()).append('\n');
            }
        }

        return sb.toString();
    }

    private static String label(String s) {
        return s.replace("\\", "\\\\").replace("\"", "\\\"");
    }
}
