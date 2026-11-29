package com.example.rustscan;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.event.ClickEvent;
import net.kyori.adventure.text.event.HoverEvent;
import net.kyori.adventure.text.format.NamedTextColor;
import org.bukkit.Bukkit;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.scheduler.BukkitTask;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Coordina el escaneo activo, el worker nativo, historial, diffs, watch y métricas. */
public final class ScanManager {

    private final RustScanPlugin plugin;
    private final ExecutorService worker;
    private final ScanHistory history;
    private final MetricsServer metrics;
    private final WatchMonitor watch;
    private Config config;
    private ScanSession active;
    private BukkitTask task;
    private ScanResult lastResult;

    public ScanManager(RustScanPlugin plugin) {
        this.plugin = plugin;
        this.config = new Config(plugin);
        this.history = new ScanHistory(plugin);
        this.history.load(this.config);
        this.worker = Executors.newSingleThreadExecutor(r -> {
            Thread thread = new Thread(r, "RustScan-Worker");
            thread.setDaemon(true);
            return thread;
        });
        this.metrics = new MetricsServer(plugin);
        this.metrics.start(this.config);
        this.watch = new WatchMonitor(plugin, this);
    }

    public Config config() {
        return config;
    }

    public ExecutorService worker() {
        return worker;
    }

    public ScanHistory history() {
        return history;
    }

    public MetricsServer metrics() {
        return metrics;
    }

    public WatchMonitor watch() {
        return watch;
    }

    public ScanResult lastResult() {
        return lastResult;
    }

    public void recordResult(ScanResult result, boolean persistToHistory) {
        this.lastResult = result;
        if (persistToHistory) {
            this.history.record(result, config);
            this.metrics.recordScan(result);
        }
    }

    public boolean start(ScanSession session) {
        if (active != null) {
            return false;
        }
        active = session;
        session.start();
        task = Bukkit.getScheduler().runTaskTimer(plugin, this::tick, 1L, 1L);
        return true;
    }

    private void tick() {
        ScanSession session = active;
        if (session == null) {
            cancelTask();
            return;
        }

        session.tick();

        if (session.isDone()) {
            active = null;
            cancelTask();
            session.finish();
        }
    }

    public void status(CommandSender sender) {
        if (active == null) {
            sender.sendMessage("§b[RustScan] §7No hay ningún escaneo activo.");
            return;
        }
        sender.sendMessage("§b[RustScan] §f" + active.progressText());
    }

    public void cancel(CommandSender sender) {
        if (active == null) {
            sender.sendMessage("§7[RustScan] No hay ningún escaneo que cancelar.");
            return;
        }
        active.cancel();
        sender.sendMessage("§e[RustScan] Cancelando el escaneo...");
    }

    public void showHistory(CommandSender sender, int limit) {
        List<ScanResult> recent = history.recent(limit);
        if (recent.isEmpty()) {
            sender.sendMessage("§7[RustScan] El historial está vacío.");
            return;
        }

        sender.sendMessage("§b[RustScan] §fHistorial reciente §7(" + recent.size() + "):");
        for (ScanResult r : recent) {
            sender.sendMessage("§e" + r.scanId + " §7[" + r.type + "] §f" + r.targetLabel
                    + " §7· " + r.world
                    + " · total §f" + r.total
                    + " §7(" + r.chunksScanned + " chunks, " + r.durationMs + " ms)");
        }
    }

    public void diff(CommandSender sender, String idA, String idB) {
        ScanResult a;
        ScanResult b;
        if (idA == null && idB == null) {
            ScanResult[] pair = history.findLatestPair();
            if (pair == null) {
                sender.sendMessage("§c[RustScan] Necesitas al menos dos escaneos del mismo tipo en el historial.");
                return;
            }
            a = pair[0];
            b = pair[1];
        } else if (idA != null && idB == null) {
            a = history.find(idA);
            b = lastResult;
            if (a == null || b == null) {
                sender.sendMessage("§c[RustScan] Escaneo no encontrado: " + idA);
                return;
            }
        } else {
            a = history.find(idA);
            b = history.find(idB);
            if (a == null) {
                sender.sendMessage("§c[RustScan] Escaneo no encontrado: " + idA);
                return;
            }
            if (b == null) {
                sender.sendMessage("§c[RustScan] Escaneo no encontrado: " + idB);
                return;
            }
        }

        if (!a.type.equals(b.type)) {
            sender.sendMessage("§c[RustScan] No se pueden comparar tipos distintos: "
                    + a.type + " vs " + b.type);
            return;
        }

        String tsv = buildDiffTsv(a, b);
        ScanResult base = a;
        ScanResult curr = b;

        worker.execute(() -> {
            String output = NativeBridge.diffScans(tsv);
            Bukkit.getScheduler().runTask(plugin, () -> renderDiff(sender, base, curr, output));
        });
    }

    static String buildDiffTsv(ScanResult a, ScanResult b) {
        StringBuilder sb = new StringBuilder(1024);
        sb.append("A_META\t").append(a.type).append('\t').append(a.total).append('\t').append(a.chunksScanned).append('\n');
        sb.append("B_META\t").append(b.type).append('\t').append(b.total).append('\t').append(b.chunksScanned).append('\n');

        for (Map.Entry<String, Long> e : a.entityTotals.entrySet()) {
            sb.append("A_ENTITY\t").append(e.getKey()).append('\t').append(e.getValue()).append('\n');
        }
        for (Map.Entry<String, Long> e : b.entityTotals.entrySet()) {
            sb.append("B_ENTITY\t").append(e.getKey()).append('\t').append(e.getValue()).append('\n');
        }
        for (Map.Entry<String, Long> e : a.tileTotals.entrySet()) {
            sb.append("A_TILE\t").append(e.getKey()).append('\t').append(e.getValue()).append('\n');
        }
        for (Map.Entry<String, Long> e : b.tileTotals.entrySet()) {
            sb.append("B_TILE\t").append(e.getKey()).append('\t').append(e.getValue()).append('\n');
        }
        for (ChunkResult c : a.chunks) {
            if (c.count == 0 && c.score == 0.0 && c.entities == 0 && c.tiles == 0) {
                continue;
            }
            sb.append("A_CHUNK\t").append(c.world).append('\t').append(c.x).append('\t').append(c.z)
                    .append('\t').append(c.count)
                    .append('\t').append(String.format(Locale.ROOT, "%.2f", c.score))
                    .append('\t').append(c.entities).append('\t').append(c.tiles).append('\n');
        }
        for (ChunkResult c : b.chunks) {
            if (c.count == 0 && c.score == 0.0 && c.entities == 0 && c.tiles == 0) {
                continue;
            }
            sb.append("B_CHUNK\t").append(c.world).append('\t').append(c.x).append('\t').append(c.z)
                    .append('\t').append(c.count)
                    .append('\t').append(String.format(Locale.ROOT, "%.2f", c.score))
                    .append('\t').append(c.entities).append('\t').append(c.tiles).append('\n');
        }
        return sb.toString();
    }

    private void renderDiff(CommandSender sender, ScanResult a, ScanResult b, String output) {
        if (output == null || output.isEmpty()) {
            sender.sendMessage("§c[RustScan] Respuesta vacía del núcleo Rust.");
            return;
        }

        String[] lines = output.split("\n");
        if (lines[0].startsWith("ERR")) {
            sender.sendMessage("§c[RustScan] Error en diff: §f" + lines[0]);
            return;
        }

        List<String> entityDeltas = new ArrayList<>();
        List<String> tileDeltas = new ArrayList<>();
        List<String[]> chunkDeltas = new ArrayList<>();
        String[] summary = null;

        for (String line : lines) {
            if (line.isEmpty()) {
                continue;
            }
            String[] p = line.split("\t");
            switch (p[0]) {
                case "SUMMARY" -> summary = p;
                case "ENTITY_DELTA" -> {
                    if (p.length >= 5) {
                        entityDeltas.add(p[1] + " " + signed(Long.parseLong(p[4]))
                                + " (" + p[2] + "->" + p[3] + ")");
                    }
                }
                case "TILE_DELTA" -> {
                    if (p.length >= 5) {
                        tileDeltas.add(p[1] + " " + signed(Long.parseLong(p[4]))
                                + " (" + p[2] + "->" + p[3] + ")");
                    }
                }
                case "CHUNK_DELTA" -> {
                    if (p.length >= 9) {
                        chunkDeltas.add(p);
                    }
                }
                default -> {
                    // cabecera OK o desconocida
                }
            }
        }

        if (summary == null || summary.length < 9) {
            sender.sendMessage("§c[RustScan] Respuesta de diff incompleta.");
            return;
        }

        long deltaTotal = Long.parseLong(summary[4]);
        long entDelta = Long.parseLong(summary[7]);
        long tileDelta = Long.parseLong(summary[8]);

        sender.sendMessage("§b[RustScan] §fDiff §e" + a.scanId + " §7-> §e" + b.scanId
                + " §7[" + a.type + "] total: §f" + summary[2] + " -> " + summary[3]
                + " (" + signed(deltaTotal) + ")");

        if (!entityDeltas.isEmpty()) {
            sender.sendMessage("§7Entidades (" + signed(entDelta) + "): §f"
                    + String.join("§7, §f", entityDeltas.subList(0, Math.min(6, entityDeltas.size()))));
        }
        if (!tileDeltas.isEmpty()) {
            sender.sendMessage("§7Tile entities (" + signed(tileDelta) + "): §f"
                    + String.join("§7, §f", tileDeltas.subList(0, Math.min(6, tileDeltas.size()))));
        }

        if (chunkDeltas.isEmpty()) {
            sender.sendMessage("§7Sin cambios relevantes en chunks.");
            return;
        }

        boolean isBlocks = a.type.equals("blocks");
        int limit = Math.min(config.topChunks, chunkDeltas.size());
        for (int i = 0; i < limit; i++) {
            String[] p = chunkDeltas.get(i);
            String world = p[1];
            int cx = Integer.parseInt(p[2]);
            int cz = Integer.parseInt(p[3]);
            double ma = Double.parseDouble(p[4]);
            double mb = Double.parseDouble(p[5]);
            double dm = Double.parseDouble(p[6]);
            long de = Long.parseLong(p[7]);
            long dt = Long.parseLong(p[8]);

            String line;
            if (isBlocks) {
                line = "§7" + (i + 1) + ". §f" + world + " [" + cx + "," + cz + "] §e"
                        + signed((long) Math.round(dm))
                        + " §7(" + (long) Math.round(ma) + " -> " + (long) Math.round(mb) + ")";
            } else {
                line = "§7" + (i + 1) + ". §f" + world + " [" + cx + "," + cz + "] §e"
                        + signedDouble(dm)
                        + " §7(" + String.format(Locale.ROOT, "%.1f", ma)
                        + " -> " + String.format(Locale.ROOT, "%.1f", mb)
                        + ", ent " + signed(de) + ", tiles " + signed(dt) + ")";
            }
            ScanSession.sendClickableChunk(sender, line, world, cx, cz);
        }
    }

    private static String signed(long v) {
        return v > 0 ? "+" + v : Long.toString(v);
    }

    private static String signedDouble(double v) {
        return (v > 0 ? "+" : "") + String.format(Locale.ROOT, "%.1f", v);
    }

    public void clusters(CommandSender sender, String scanId) {
        ScanResult target = resolveScan(sender, scanId);
        if (target == null) {
            return;
        }

        StringBuilder sb = new StringBuilder(512);
        sb.append("MODE\t").append(target.type).append('\n');
        for (ChunkResult c : target.chunks) {
            sb.append("CHUNK\t").append(c.world)
                    .append('\t').append(c.x)
                    .append('\t').append(c.z)
                    .append('\t').append(c.count)
                    .append('\t').append(String.format(Locale.ROOT, "%.2f", c.score))
                    .append('\t').append(c.entities)
                    .append('\t').append(c.tiles)
                    .append('\t').append(c.hoppers)
                    .append('\t').append(c.spawners)
                    .append('\n');
        }
        String tsv = sb.toString();

        worker.execute(() -> {
            String output = NativeBridge.findClusters(tsv);
            Bukkit.getScheduler().runTask(plugin, () -> renderClusters(sender, target, output));
        });
    }

    private void renderClusters(CommandSender sender, ScanResult scan, String output) {
        if (output == null || output.isEmpty() || output.startsWith("ERR")) {
            sender.sendMessage("§c[RustScan] Error en clusters: §f" + output);
            return;
        }

        List<String[]> rows = new ArrayList<>();
        for (String line : output.split("\n")) {
            if (line.startsWith("CLUSTER\t")) {
                String[] p = line.split("\t");
                if (p.length >= 14) {
                    rows.add(p);
                }
            }
        }

        sender.sendMessage("§b[RustScan] §fClusters detectados §7(id " + scan.scanId
                + ", " + scan.type + ", " + rows.size() + " cluster(s)):");
        if (rows.isEmpty()) {
            sender.sendMessage("§7No se detectaron clusters activos.");
            return;
        }

        boolean isBlocks = scan.type.equals("blocks");
        int limit = Math.min(config.topChunks, rows.size());
        for (int i = 0; i < limit; i++) {
            String[] p = rows.get(i);
            String world = p[1];
            int chunkCount = Integer.parseInt(p[2]);
            double val = Double.parseDouble(p[3]);
            int peakX = Integer.parseInt(p[4]);
            int peakZ = Integer.parseInt(p[5]);
            int minX = Integer.parseInt(p[6]);
            int maxX = Integer.parseInt(p[7]);
            int minZ = Integer.parseInt(p[8]);
            int maxZ = Integer.parseInt(p[9]);
            long ent = Long.parseLong(p[10]);
            long tiles = Long.parseLong(p[11]);
            long hoppers = Long.parseLong(p[12]);
            long spawners = Long.parseLong(p[13]);

            String span = chunkCount == 1
                    ? "[" + peakX + "," + peakZ + "]"
                    : "[" + minX + ".." + maxX + ", " + minZ + ".." + maxZ + "] pico [" + peakX + "," + peakZ + "]";
            String chunkUnit = chunkCount == 1 ? "chunk" : "chunks";
            String line;
            if (isBlocks) {
                line = "§7" + (i + 1) + ". §f" + world + " " + span
                        + " §e" + (long) Math.round(val) + " bloques §7(" + chunkCount + " " + chunkUnit + ")";
            } else {
                line = "§7" + (i + 1) + ". §f" + world + " " + span
                        + " §e" + String.format(Locale.ROOT, "%.1f", val)
                        + " §7(" + chunkCount + " " + chunkUnit + " · ent " + ent + ", tiles " + tiles
                        + ", hoppers " + hoppers + ", spawners " + spawners + ")";
            }
            ScanSession.sendClickableChunk(sender, line, world, peakX, peakZ);
        }
    }

    public void heatmap(CommandSender sender, String scanId, String worldFilter) {
        ScanResult target = resolveScan(sender, scanId);
        if (target == null) {
            return;
        }

        StringBuilder sb = new StringBuilder(512);
        sb.append("MODE\t").append(target.type).append('\n');
        if (worldFilter != null && !worldFilter.isBlank()) {
            sb.append("WORLD\t").append(worldFilter).append('\n');
        }
        sb.append("MAX_SIZE\t15\n");
        for (ChunkResult c : target.chunks) {
            sb.append("CHUNK\t").append(c.world)
                    .append('\t').append(c.x)
                    .append('\t').append(c.z)
                    .append('\t').append(c.count)
                    .append('\t').append(String.format(Locale.ROOT, "%.2f", c.score))
                    .append('\t').append(c.entities)
                    .append('\t').append(c.tiles)
                    .append('\n');
        }
        String tsv = sb.toString();

        worker.execute(() -> {
            String output = NativeBridge.renderHeatmap(tsv);
            Bukkit.getScheduler().runTask(plugin, () -> renderHeatmap(sender, target, output));
        });
    }

    private void renderHeatmap(CommandSender sender, ScanResult scan, String output) {
        if (output == null || output.isEmpty() || output.startsWith("ERR")) {
            sender.sendMessage("§c[RustScan] Error en heatmap: §f" + output);
            return;
        }

        String[] header = null;
        List<String[]> rows = new ArrayList<>();
        Map<String, String[]> cells = new HashMap<>();

        for (String line : output.split("\n")) {
            if (line.isEmpty()) {
                continue;
            }
            String[] p = line.split("\t");
            switch (p[0]) {
                case "HEADER" -> {
                    if (p.length >= 9) {
                        header = p;
                    }
                }
                case "ROW" -> {
                    if (p.length >= 4) {
                        rows.add(p);
                    }
                }
                case "CELL" -> {
                    if (p.length >= 7) {
                        cells.put(p[1] + ":" + p[2], p);
                    }
                }
                default -> {
                    // cabecera OK
                }
            }
        }

        if (header == null) {
            sender.sendMessage("§c[RustScan] Respuesta de heatmap incompleta.");
            return;
        }

        String worldName = header[1];
        int minX = Integer.parseInt(header[2]);
        int maxX = Integer.parseInt(header[3]);
        int minZ = Integer.parseInt(header[4]);
        int maxZ = Integer.parseInt(header[5]);
        String maxVal = header[6];
        int peakX = Integer.parseInt(header[7]);
        int peakZ = Integer.parseInt(header[8]);

        sender.sendMessage("§b[RustScan] §fHeatmap §e" + worldName
                + " §7(id " + scan.scanId + ", " + scan.type
                + ", X " + minX + ".." + maxX + ", Z " + minZ + ".." + maxZ
                + ", máx " + maxVal + " en [" + peakX + "," + peakZ + "])");

        if (sender instanceof Player player) {
            World world = Bukkit.getWorld(worldName);
            for (String[] row : rows) {
                int z = Integer.parseInt(row[1]);
                String[] lvls = row[3].split(",");
                Component line = Component.text(String.format(Locale.ROOT, "Z%3d ", z), NamedTextColor.GRAY);
                for (int i = 0; i < lvls.length; i++) {
                    int x = minX + i;
                    int lvl = Integer.parseInt(lvls[i]);
                    line = line.append(heatmapCell(player, world, worldName, x, z, lvl,
                            cells.get(x + ":" + z)));
                }
                player.sendMessage(line);
            }
            sender.sendMessage("§7Leyenda: §8. §70 · §a■ §7bajo · §e■ §7medio · §6■ §7alto · §c■ §7pico (click para TP)");
        } else {
            for (String[] row : rows) {
                int z = Integer.parseInt(row[1]);
                sender.sendMessage(String.format(Locale.ROOT, "Z%3d | %s |", z, row[2]));
            }
            sender.sendMessage("§7Leyenda: . 0 · ░ bajo · ▒ medio · ▓ alto · █ pico");
        }
    }

    private static Component heatmapCell(
            Player player, World world, String worldName, int cx, int cz, int lvl, String[] info) {
        if (lvl < 0) {
            return Component.text(" ", NamedTextColor.DARK_GRAY);
        }
        String glyph = lvl == 0 ? "." : "■";
        NamedTextColor color = switch (lvl) {
            case 0 -> NamedTextColor.DARK_GRAY;
            case 1 -> NamedTextColor.GREEN;
            case 2 -> NamedTextColor.YELLOW;
            case 3 -> NamedTextColor.GOLD;
            default -> NamedTextColor.RED;
        };
        Component cell = Component.text(glyph, color);
        if (world != null) {
            int bx = cx * 16 + 8;
            int bz = cz * 16 + 8;
            int by = world.getHighestBlockYAt(bx, bz) + 1;
            String cmd = player.getWorld().equals(world)
                    ? "/tp " + bx + " " + by + " " + bz
                    : "/execute in " + world.getKey() + " run tp @s " + bx + " " + by + " " + bz;
            String hover = info == null
                    ? worldName + " [" + cx + "," + cz + "] sin actividad (click TP)"
                    : worldName + " [" + cx + "," + cz + "] valor " + info[4]
                            + " (ent " + info[5] + ", tiles " + info[6] + ") · click TP";
            cell = cell.clickEvent(ClickEvent.runCommand(cmd))
                    .hoverEvent(HoverEvent.showText(Component.text(hover)));
        }
        return cell;
    }

    private ScanResult resolveScan(CommandSender sender, String scanId) {
        ScanResult result = (scanId == null || scanId.isBlank())
                ? lastResult
                : history.find(scanId);
        if (result == null) {
            if (scanId == null || scanId.isBlank()) {
                sender.sendMessage("§7[RustScan] Todavía no hay ningún escaneo disponible.");
            } else {
                sender.sendMessage("§c[RustScan] Escaneo no encontrado: " + scanId);
            }
        }
        return result;
    }

    public void exportLast(CommandSender sender, String format) {
        if (lastResult == null) {
            sender.sendMessage("§7[RustScan] Todavía no hay resultados para exportar.");
            return;
        }
        try {
            Path path = Exporter.export(lastResult, format, plugin);
            sender.sendMessage("§a[RustScan] Exportado: §f" + path);
        } catch (Exception e) {
            sender.sendMessage("§c[RustScan] No se pudo exportar: " + e.getMessage());
        }
    }

    public void reload(CommandSender sender) {
        plugin.reloadConfig();
        this.config = new Config(plugin);
        this.metrics.start(this.config);
        this.watch.onReload();
        sender.sendMessage("§a[RustScan] Configuración recargada.");
    }

    public void shutdown() {
        watch.shutdown();
        metrics.stop();
        if (active != null) {
            active.cancel();
            active = null;
        }
        cancelTask();
        worker.shutdownNow();
    }

    private void cancelTask() {
        if (task != null) {
            task.cancel();
            task = null;
        }
    }
}
