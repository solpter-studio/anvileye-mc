package com.agustin.rustscan;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.event.ClickEvent;
import net.kyori.adventure.text.event.HoverEvent;
import net.kyori.adventure.text.format.NamedTextColor;
import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.scheduler.BukkitTask;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.BiConsumer;
import java.util.function.Supplier;

/** Coordinador fino de Bukkit: delega estado, análisis, métricas y alertas a Rust. */
public final class ScanManager {

    private static final boolean FOLIA = detectFolia();

    private final RustScanPlugin plugin;
    private final ExecutorService worker;
    private final ExecutorService offlineWorker;
    private final HttpClient tlsClient;
    private final NativeBridge.Backend nativeApi;
    private final Object scanLock = new Object();
    private volatile Config config;
    private ScanSession active;
    private volatile boolean offlineActive;
    private volatile boolean shuttingDown;
    private Runnable scanCancel;
    private Runnable samplerCancel;
    private Runnable watchCancel;
    private boolean watchEnabled;

    private static boolean detectFolia() {
        try {
            Class.forName("io.papermc.paper.threadedregions.RegionizedServer");
            return true;
        } catch (ClassNotFoundException e) {
            return false;
        }
    }

    public static boolean isFolia() {
        return FOLIA;
    }

    void runOnMain(Runnable task) {
        if (shuttingDown) return;
        try {
            if (FOLIA) {
                Bukkit.getGlobalRegionScheduler().run(plugin, ignored -> {
                    if (!shuttingDown) task.run();
                });
            } else {
                Bukkit.getScheduler().runTask(plugin, () -> {
                    if (!shuttingDown) task.run();
                });
            }
        } catch (org.bukkit.plugin.IllegalPluginAccessException ignored) {
            // El plugin se deshabilitó mientras el hilo worker completaba una llamada JNI.
        }
    }

    private Runnable runTimer(Runnable task, long delayTicks, long periodTicks) {
        if (FOLIA) {
            var scheduled = Bukkit.getGlobalRegionScheduler()
                    .runAtFixedRate(plugin, ignored -> task.run(), Math.max(1L, delayTicks), Math.max(1L, periodTicks));
            return scheduled::cancel;
        }
        BukkitTask bt = Bukkit.getScheduler().runTaskTimer(plugin, task, delayTicks, periodTicks);
        return bt::cancel;
    }

    public ScanManager(RustScanPlugin plugin) {
        this.plugin = plugin;
        this.config = new Config(plugin);
        this.watchEnabled = config.watchEnabled;
        this.nativeApi = NativeBridge.DEFAULT;
        this.worker = Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "RustScan-Worker");
            t.setDaemon(true);
            return t;
        });
        this.offlineWorker = Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "RustScan-Offline");
            t.setDaemon(true);
            return t;
        });
        this.tlsClient = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(4)).build();

        String initOut = NativeBridge.init(
                plugin.getDataFolder().toPath().toAbsolutePath().toString(),
                config.toNativeTsv());
        renderNativeOutput(Bukkit.getConsoleSender(), initOut);

        if (!FOLIA) {
            this.samplerCancel = runTimer(this::sampleServer, 1L, 20L);
            if (watchEnabled) scheduleWatch();
        }
    }

    ScanManager(RustScanPlugin plugin, Config config, ExecutorService worker, NativeBridge.Backend nativeApi) {
        this.plugin = plugin;
        this.config = config;
        this.watchEnabled = config.watchEnabled;
        this.worker = worker;
        this.offlineWorker = worker;
        this.nativeApi = nativeApi;
        this.tlsClient = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(4)).build();
    }

    public Config config() {
        return config;
    }

    public ExecutorService worker() {
        return worker;
    }

    public boolean start(ScanSession session) {
        synchronized (scanLock) {
            if (active != null || offlineActive || shuttingDown) return false;
            active = session;
        }
        try {
            session.start();
            Runnable cancel = runTimer(this::tick, 1L, 1L);
            synchronized (scanLock) {
                scanCancel = cancel;
            }
            return true;
        } catch (Throwable t) {
            synchronized (scanLock) {
                if (active == session) active = null;
            }
            throw t;
        }
    }

    public boolean startOffline(
            CommandSender sender,
            String requestTsv,
            List<World> worldsToSave,
            String startMessage) {
        synchronized (scanLock) {
            if (active != null || offlineActive || shuttingDown) return false;
            offlineActive = true;
        }
        try {
            if (worldsToSave != null && !worldsToSave.isEmpty()) {
                if (FOLIA) {
                    sender.sendMessage("§e[RustScan] Nota: --save se omite en Folia; leyendo archivos .mca actuales en disco.");
                } else {
                    for (World w : worldsToSave) {
                        try {
                            w.save();
                        } catch (Throwable ignored) {}
                    }
                    try {
                        Bukkit.savePlayers();
                    } catch (Throwable ignored) {}
                }
            }
            sender.sendMessage(startMessage);
            offlineWorker.execute(() -> {
                String out;
                try {
                    out = nativeApi.runOfflineScan(requestTsv);
                } catch (Throwable t) {
                    out = "ERR\t1\tError offline: " + t.getMessage();
                } finally {
                    synchronized (scanLock) {
                        offlineActive = false;
                    }
                }
                String finalOut = out;
                runOnMain(() -> renderNativeOutput(sender, finalOut));
            });
            return true;
        } catch (Throwable t) {
            synchronized (scanLock) {
                offlineActive = false;
            }
            sender.sendMessage("§c[RustScan] No se pudo iniciar el escaneo offline: " + t.getMessage());
            return true;
        }
    }

    private void tick() {
        ScanSession session;
        synchronized (scanLock) {
            session = active;
        }
        if (session == null) {
            cancelScanTask();
            return;
        }
        try {
            session.tick();
        } catch (Throwable t) {
            synchronized (scanLock) {
                active = null;
            }
            cancelScanTask();
            plugin.getLogger().severe("Error inesperado en tick de escaneo: " + t);
            session.cancel();
            session.finish();
            return;
        }
        if (session.isDone()) {
            synchronized (scanLock) {
                active = null;
            }
            cancelScanTask();
            session.finish();
        }
    }

    private void sampleServer() {
        try {
            double[] tps = Bukkit.getTPS();
            double tps1m = (tps != null && tps.length > 0) ? Math.min(20.0, tps[0]) : 20.0;
            NativeBridge.updateServerMetrics(tps1m, Bukkit.getAverageTickTime());
        } catch (Throwable ignored) {}
    }

    public void status(CommandSender sender) {
        ScanSession current;
        boolean off;
        synchronized (scanLock) {
            current = active;
            off = offlineActive;
        }
        if (current != null) {
            sender.sendMessage("§b[RustScan] §f" + current.progressText());
        } else if (off) {
            String progress = nativeApi.offlineProgress();
            if (progress == null || progress.isBlank() || progress.startsWith("ERR")) {
                sender.sendMessage("§b[RustScan] §fEscaneando regiones offline (.mca)...");
            } else {
                sender.sendMessage("§b[RustScan] §f" + progress);
            }
        } else {
            sender.sendMessage("§b[RustScan] §7No hay ningún escaneo activo.");
        }
    }

    public void cancel(CommandSender sender) {
        ScanSession current;
        boolean off;
        synchronized (scanLock) {
            current = active;
            off = offlineActive;
        }
        if (current != null) {
            current.cancel();
            sender.sendMessage("§e[RustScan] Cancelando el escaneo...");
            return;
        }
        if (off) {
            nativeApi.cancelOfflineScan();
            sender.sendMessage("§e[RustScan] Cancelando el escaneo offline...");
            return;
        }
        sender.sendMessage("§7[RustScan] No hay ningún escaneo que cancelar.");
    }

    public void runNative(CommandSender sender, Supplier<String> call) {
        try {
            worker.execute(() -> {
                String out;
                try {
                    out = call.get();
                } catch (Throwable t) {
                    out = "ERR\t1\t" + t.getMessage();
                }
                String finalOut = out;
                runOnMain(() -> renderNativeOutput(sender, finalOut));
            });
        } catch (RuntimeException ignored) {}
    }

    public void export(CommandSender sender, String scanId, String format) {
        String id = scanId == null ? "" : scanId;
        runNative(sender, () -> NativeBridge.exportScan(id, format));
    }

    public void history(CommandSender sender, int limit) {
        runNative(sender, () -> NativeBridge.getHistory(limit));
    }

    public void diff(CommandSender sender, String idA, String idB) {
        String a = idA == null ? "" : idA;
        String b = idB == null ? "" : idB;
        runNative(sender, () -> NativeBridge.diffScans(a, b));
    }

    public void clusters(CommandSender sender, String scanId) {
        String id = scanId == null ? "" : scanId;
        runNative(sender, () -> NativeBridge.getClusters(id));
    }

    public void watchStatus(CommandSender sender) {
        runNative(sender, NativeBridge::watchStatus);
    }

    public void metrics(CommandSender sender) {
        runNative(sender, NativeBridge::metricsStatus);
    }

    public void heatmap(CommandSender sender, String scanId, String worldFilter) {
        String id = scanId == null ? "" : scanId;
        String w = worldFilter == null ? "" : worldFilter;
        try {
            worker.execute(() -> {
                String out;
                try {
                    out = NativeBridge.getHeatmap(id, w);
                } catch (Throwable t) {
                    out = "ERR\t1\t" + t.getMessage();
                }
                String finalOut = out;
                runOnMain(() -> renderHeatmap(sender, finalOut));
            });
        } catch (RuntimeException ignored) {}
    }

    public List<String> historyIds() {
        String raw = nativeApi.getHistoryIds();
        if (raw == null || raw.isBlank() || raw.startsWith("ERR")) return List.of();
        return Arrays.stream(raw.split("\n")).filter(s -> !s.isBlank()).toList();
    }

    public void setWatchEnabled(boolean enabled, CommandSender sender) {
        this.watchEnabled = enabled;
        cancelWatchTask();
        if (enabled) scheduleWatch();
        renderNativeOutput(sender, nativeApi.watchSetEnabled(enabled));
    }

    public void triggerWatch(CommandSender initiator, boolean manual) {
        if (FOLIA) {
            if (manual && initiator != null) {
                initiator.sendMessage("§e[RustScan] Watch en vivo no está soportado en Folia; usa §f/rscan offline lag§e.");
            }
            return;
        }
        List<World> worlds = new ArrayList<>();
        if (config.watchWorlds.isEmpty()) {
            for (World w : Bukkit.getWorlds()) {
                worlds.add(w);
                if (worlds.size() >= config.maxWorlds) break;
            }
        } else {
            for (String name : config.watchWorlds) {
                World w = Bukkit.getWorld(name);
                if (w != null && !worlds.contains(w)) {
                    worlds.add(w);
                    if (worlds.size() >= config.maxWorlds) break;
                }
            }
        }
        if (worlds.isEmpty()) {
            if (manual && initiator != null) {
                initiator.sendMessage("§c[RustScan] Watch: no hay mundos disponibles.");
            }
            return;
        }
        CommandSender receiver = initiator != null ? initiator : Bukkit.getConsoleSender();
        ScanSession session = new ScanSession(
                plugin, config, receiver, worlds, ScanSession.Mode.LAG,
                List.of(), null, config.watchRadius, null, null, null, null,
                false, worker, true, manual, nativeApi, Material::createBlockData);
        if (!start(session)) {
            if (manual && initiator != null) {
                initiator.sendMessage("§c[RustScan] Ya hay un escaneo activo; no se puede ejecutar watch ahora.");
            }
            return;
        }
        if (manual && initiator != null) {
            initiator.sendMessage("§b[RustScan] §7Ejecutando comprobación watch ("
                    + worlds.size() + " mundo(s), radio " + config.watchRadius + ")...");
        }
    }

    public void reload(CommandSender sender) {
        plugin.reloadConfig();
        Config next = new Config(plugin);
        synchronized (scanLock) {
            this.config = next;
            this.watchEnabled = next.watchEnabled;
            cancelWatchTask();
            if (watchEnabled && !FOLIA) scheduleWatch();
        }
        renderNativeOutput(sender, NativeBridge.configure(next.toNativeTsv()));
    }

    public void shutdown() {
        ScanSession current;
        boolean off;
        Runnable sampler;
        synchronized (scanLock) {
            shuttingDown = true;
            cancelWatchTask();
            cancelScanTask();
            sampler = samplerCancel;
            samplerCancel = null;
            current = active;
            active = null;
            off = offlineActive;
            offlineActive = false;
        }
        if (sampler != null) sampler.run();
        if (current != null) current.cancel();
        if (off) nativeApi.cancelOfflineScan();

        // Drenar workers ANTES de apagar el motor nativo Rust para evitar mutaciones post-shutdown.
        shutdownExecutor(worker);
        if (offlineWorker != worker) {
            shutdownExecutor(offlineWorker);
        }
        try {
            tlsClient.close();
        } catch (Throwable ignored) {}
        NativeBridge.shutdown();
    }

    private static void shutdownExecutor(ExecutorService exec) {
        exec.shutdown();
        try {
            if (!exec.awaitTermination(3, java.util.concurrent.TimeUnit.SECONDS)) {
                exec.shutdownNow();
            }
        } catch (InterruptedException e) {
            exec.shutdownNow();
            Thread.currentThread().interrupt();
        }
    }

    public void renderNativeOutput(CommandSender sender, String output) {
        renderNativeOutput(this.plugin, sender, output, this::sendHttpsWebhook);
    }

    static void renderNativeOutput(
            RustScanPlugin plugin,
            CommandSender sender,
            String output,
            BiConsumer<String, String> httpsWebhookHandler) {
        if (output == null || output.isEmpty()) return;
        for (String line : output.split("\n")) {
            if (line.isEmpty() || line.equals("OK")) continue;
            String[] p = line.split("\t", -1);
            switch (p[0]) {
                case "ERR" -> sender.sendMessage("§c[RustScan] " + (p.length > 2 ? p[2] : line));
                case "LINE" -> { if (p.length >= 2) sender.sendMessage(p[1]); }
                case "INFO" -> { if (p.length >= 2) plugin.getLogger().info(p[1]); }
                case "WARN" -> { if (p.length >= 2) plugin.getLogger().warning(p[1]); }
                case "CLICK_LOC" -> {
                    if (p.length >= 6) {
                        Integer x = parseIntSafe(p[2]), y = parseIntSafe(p[3]), z = parseIntSafe(p[4]);
                        if (x != null && y != null && z != null) {
                            sendClickableLocation(sender, p[5], Bukkit.getWorld(p[1]), x, y, z);
                        } else {
                            sender.sendMessage(p[5]);
                        }
                    }
                }
                case "CLICK_CHUNK" -> {
                    if (p.length >= 5) {
                        Integer cx = parseIntSafe(p[2]), cz = parseIntSafe(p[3]);
                        if (cx != null && cz != null) {
                            sendClickableChunk(sender, p[4], p[1], cx, cz);
                        } else {
                            sender.sendMessage(p[4]);
                        }
                    }
                }
                case "ALERT" -> {
                    if (p.length >= 5) {
                        plugin.getLogger().warning(p[4]);
                        String colored = "§c" + p[4];
                        Integer cx = parseIntSafe(p[2]), cz = parseIntSafe(p[3]);
                        for (Player pl : Bukkit.getOnlinePlayers()) {
                            if (!pl.hasPermission("rustscan.alerts")) continue;
                            if (!p[1].isEmpty() && cx != null && cz != null) {
                                sendClickableChunk(pl, colored, p[1], cx, cz);
                            } else {
                                pl.sendMessage(colored);
                            }
                        }
                    }
                }
                case "HTTPS_WEBHOOK" -> {
                    if (p.length >= 3 && httpsWebhookHandler != null && p[1].startsWith("https://")) {
                        httpsWebhookHandler.accept(p[1], p[2]);
                    }
                }
                default -> {}
            }
        }
    }

    static void renderHeatmap(CommandSender sender, String output) {
        if (output == null || output.isEmpty() || output.startsWith("ERR")) {
            String msg = output == null || output.isEmpty() ? "sin respuesta" : output;
            if (msg.startsWith("ERR\t")) {
                String[] parts = msg.split("\t", 3);
                if (parts.length >= 3) msg = parts[2].trim();
            }
            sender.sendMessage("§c[RustScan] Error en heatmap: §f" + msg);
            return;
        }
        String[] header = null;
        List<String[]> rows = new ArrayList<>();
        Map<String, String[]> cells = new HashMap<>();
        for (String line : output.split("\n")) {
            if (line.isEmpty()) continue;
            String[] p = line.split("\t");
            if (p[0].equals("HEADER") && p.length >= 11) header = p;
            else if (p[0].equals("ROW") && p.length >= 4) rows.add(p);
            else if (p[0].equals("CELL") && p.length >= 7) cells.put(p[1] + ":" + p[2], p);
        }
        if (header == null) return;

        String worldName = header[1];
        Integer minXObj = parseIntSafe(header[2]);
        if (minXObj == null) return;
        int minX = minXObj;
        sender.sendMessage("§b[RustScan] §fHeatmap §e" + worldName
                + " §7(id " + header[9] + ", " + header[10]
                + ", X " + header[2] + ".." + header[3] + ", Z " + header[4] + ".." + header[5]
                + ", máx " + header[6] + " en [" + header[7] + "," + header[8] + "])");

        if (sender instanceof Player player) {
            World world = Bukkit.getWorld(worldName);
            for (String[] row : rows) {
                Integer zObj = parseIntSafe(row[1]);
                if (zObj == null) continue;
                int z = zObj;
                String[] lvls = row[3].split(",");
                Component line = Component.text(String.format(Locale.ROOT, "Z%3d ", z), NamedTextColor.GRAY);
                for (int i = 0; i < lvls.length; i++) {
                    Integer lvl = parseIntSafe(lvls[i]);
                    line = line.append(heatmapCell(player, world, worldName,
                            minX + i, z, lvl != null ? lvl : 0, cells.get((minX + i) + ":" + z)));
                }
                player.sendMessage(line);
            }
            sender.sendMessage("§7Leyenda: §8. §70 · §a■ §7bajo · §e■ §7medio · §6■ §7alto · §c■ §7pico (click para TP)");
        } else {
            for (String[] row : rows) {
                Integer zObj = parseIntSafe(row[1]);
                if (zObj != null) {
                    sender.sendMessage(String.format(Locale.ROOT, "Z%3d | %s |", zObj, row[2]));
                }
            }
            sender.sendMessage("§7Leyenda: . 0 · ░ bajo · ▒ medio · ▓ alto · █ pico");
        }
    }

    private static Integer parseIntSafe(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        try {
            return Integer.parseInt(raw.trim());
        } catch (NumberFormatException e) {
            return null;
        }
    }

    private static int safeSurfaceY(World world, int cx, int cz, int bx, int bz) {
        if (world == null || FOLIA) return 64;
        try {
            if (world.isChunkLoaded(cx, cz)) {
                return world.getHighestBlockYAt(bx, bz) + 1;
            }
        } catch (Throwable ignored) {}
        return 64;
    }

    static Component heatmapCell(
            Player player, World world, String worldName, int cx, int cz, int lvl, String[] info) {
        if (lvl < 0) return Component.text(" ", NamedTextColor.DARK_GRAY);
        NamedTextColor color = switch (lvl) {
            case 0 -> NamedTextColor.DARK_GRAY;
            case 1 -> NamedTextColor.GREEN;
            case 2 -> NamedTextColor.YELLOW;
            case 3 -> NamedTextColor.GOLD;
            default -> NamedTextColor.RED;
        };
        Component cell = Component.text(lvl == 0 ? "." : "■", color);
        if (world != null) {
            int bx = (int) Math.max(-30_000_000L, Math.min(30_000_000L, cx * 16L + 8L));
            int bz = (int) Math.max(-30_000_000L, Math.min(30_000_000L, cz * 16L + 8L));
            int by = safeSurfaceY(world, cx, cz, bx, bz);
            String cmd = (!FOLIA && player.getWorld().equals(world))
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

    static void sendClickableChunk(CommandSender sender, String legacy, String worldName, int cx, int cz) {
        if (!(sender instanceof Player)) {
            sender.sendMessage(legacy);
            return;
        }
        World w = Bukkit.getWorld(worldName);
        int bx = (int) Math.max(-30_000_000L, Math.min(30_000_000L, cx * 16L + 8L));
        int bz = (int) Math.max(-30_000_000L, Math.min(30_000_000L, cz * 16L + 8L));
        int by = safeSurfaceY(w, cx, cz, bx, bz);
        sendClickableLocation(sender, legacy, w, bx, by, bz);
    }

    static void sendClickableLocation(CommandSender sender, String legacy, World world, int x, int y, int z) {
        if (!(sender instanceof Player player) || world == null) {
            sender.sendMessage(legacy);
            return;
        }
        String cmd = (!FOLIA && player.getWorld().equals(world))
                ? "/tp " + x + " " + y + " " + z
                : "/execute in " + world.getKey() + " run tp @s " + x + " " + y + " " + z;
        player.sendMessage(LegacyComponentSerializer.legacySection().deserialize(legacy)
                .clickEvent(ClickEvent.runCommand(cmd))
                .hoverEvent(HoverEvent.showText(Component.text(
                        "Click para teletransportarte a " + world.getName() + " " + x + ", " + y + ", " + z))));
    }

    private void sendHttpsWebhook(String url, String json) {
        try {
            HttpRequest req = HttpRequest.newBuilder(URI.create(url))
                    .timeout(Duration.ofSeconds(5))
                    .header("Content-Type", "application/json")
                    .header("User-Agent", "RustScan/1.0.0")
                    .POST(HttpRequest.BodyPublishers.ofString(json))
                    .build();
            tlsClient.sendAsync(req, HttpResponse.BodyHandlers.discarding())
                    .whenComplete((r, e) -> {
                        if (e != null) plugin.getLogger().warning("Webhook HTTPS falló: " + e.getMessage());
                        else plugin.getLogger().info("Webhook HTTPS enviado (HTTP " + r.statusCode() + ")");
                    });
        } catch (IllegalArgumentException e) {
            plugin.getLogger().warning("Webhook URL inválida: " + e.getMessage());
        }
    }

    private void scheduleWatch() {
        synchronized (scanLock) {
            if (FOLIA || shuttingDown) return;
            long ticks = config.watchIntervalSeconds * 20L;
            watchCancel = runTimer(() -> triggerWatch(null, false), ticks, ticks);
        }
    }

    private void cancelScanTask() {
        Runnable r;
        synchronized (scanLock) {
            r = scanCancel;
            scanCancel = null;
        }
        if (r != null) r.run();
    }

    private void cancelWatchTask() {
        Runnable r;
        synchronized (scanLock) {
            r = watchCancel;
            watchCancel = null;
        }
        if (r != null) r.run();
    }
}
