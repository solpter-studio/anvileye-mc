package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.scheduler.BukkitTask;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;

/**
 * Monitor periódico de lag con alertas automáticas por umbral absoluto y por
 * crecimiento repentino (diff calculado en Rust contra la ronda anterior).
 */
public final class WatchMonitor {

    private final RustScanPlugin plugin;
    private final ScanManager manager;
    private final WebhookNotifier webhook;

    private boolean enabled;
    private BukkitTask scheduleTask;
    private ScanResult previousWatchResult;
    private long lastRunMs = 0;
    private long lastAlertMs = 0;
    private int runsCompleted = 0;
    private int alertsFired = 0;

    public WatchMonitor(RustScanPlugin plugin, ScanManager manager) {
        this.plugin = plugin;
        this.manager = manager;
        this.webhook = new WebhookNotifier(plugin);
        this.enabled = manager.config().watchEnabled;
        if (this.enabled) {
            schedule();
        }
    }

    public void onReload() {
        this.enabled = manager.config().watchEnabled;
        reschedule();
    }

    public void setEnabled(boolean enable, CommandSender sender) {
        this.enabled = enable;
        reschedule();
        if (enable) {
            Config c = manager.config();
            sender.sendMessage("§a[RustScan] Watch activado §7(cada " + c.watchIntervalSeconds
                    + "s, umbral lag " + c.watchLagThreshold
                    + ", delta +" + c.watchDeltaThreshold + ")");
        } else {
            sender.sendMessage("§e[RustScan] Watch desactivado.");
        }
    }

    public void status(CommandSender sender) {
        Config c = manager.config();
        sender.sendMessage("§b[RustScan] §fWatch: " + (enabled ? "§aACTIVO" : "§7inactivo")
                + " §7· cada " + c.watchIntervalSeconds + "s · radio " + c.watchRadius);
        sender.sendMessage("§7Umbrales: lag >= §f" + c.watchLagThreshold
                + " §7· delta >= §f+" + c.watchDeltaThreshold
                + " §7· cooldown " + c.watchCooldownSeconds + "s"
                + " · webhook: " + (c.watchWebhookUrl.isEmpty() ? "no" : "sí"));
        sender.sendMessage("§7Rondas: §f" + runsCompleted + " §7· alertas: §f" + alertsFired
                + (previousWatchResult != null ? " §7· último id: §f" + previousWatchResult.scanId : ""));
    }

    public void trigger(CommandSender initiator, boolean manual) {
        Config c = manager.config();
        List<World> worlds = resolveWatchedWorlds(c);
        if (worlds.isEmpty()) {
            if (manual && initiator != null) {
                initiator.sendMessage("§c[RustScan] Watch: no hay mundos configurados disponibles.");
            }
            return;
        }

        CommandSender receiver = initiator != null ? initiator : Bukkit.getConsoleSender();
        ScanSession session = new ScanSession(
                plugin,
                c,
                receiver,
                worlds,
                ScanSession.Mode.LAG,
                List.of(),
                null,
                c.watchRadius,
                null,
                null,
                null,
                null,
                false,
                manager.worker(),
                true,
                result -> onWatchComplete(result, initiator, manual));

        if (!manager.start(session)) {
            if (manual && initiator != null) {
                initiator.sendMessage("§c[RustScan] Ya hay un escaneo activo; no se puede ejecutar watch ahora.");
            }
            return;
        }

        if (manual && initiator != null) {
            initiator.sendMessage("§b[RustScan] §7Ejecutando comprobación watch ("
                    + worlds.size() + " mundo(s), radio " + c.watchRadius + ")...");
        }
    }

    private void onWatchComplete(ScanResult result, CommandSender initiator, boolean manual) {
        runsCompleted++;
        lastRunMs = System.currentTimeMillis();

        ScanResult previous = this.previousWatchResult;
        this.previousWatchResult = result;

        ChunkResult hotspot = result.chunks.stream()
                .filter(c -> c.score > 0.0)
                .max(Comparator.comparingDouble((ChunkResult c) -> c.score))
                .orElse(null);

        if (previous == null) {
            evaluateAlerts(result, hotspot, null, null, initiator, manual);
            return;
        }

        String diffTsv = ScanManager.buildDiffTsv(previous, result);
        manager.worker().execute(() -> {
            String diffOut = NativeBridge.diffScans(diffTsv);
            Spike topSpike = extractTopSpike(diffOut);
            Bukkit.getScheduler().runTask(plugin, () ->
                    evaluateAlerts(result, hotspot, topSpike, previous, initiator, manual));
        });
    }

    private void evaluateAlerts(
            ScanResult result,
            ChunkResult hotspot,
            Spike spike,
            ScanResult previous,
            CommandSender initiator,
            boolean manual) {
        Config c = manager.config();
        boolean thresholdHit = hotspot != null && hotspot.score >= c.watchLagThreshold;
        boolean deltaHit = spike != null && spike.delta >= c.watchDeltaThreshold;

        if (!thresholdHit && !deltaHit) {
            manager.metrics().recordWatchRun(result, false);
            if (manual && initiator != null) {
                String maxInfo = hotspot == null
                        ? "sin actividad"
                        : String.format(Locale.ROOT, "máx %.1f en %s [%d,%d]",
                                hotspot.score, hotspot.world, hotspot.x, hotspot.z);
                initiator.sendMessage("§a[RustScan] Watch OK §7(" + maxInfo
                        + ", id " + result.scanId + ")");
            }
            return;
        }

        long now = System.currentTimeMillis();
        if (!manual && c.watchCooldownSeconds > 0
                && (now - lastAlertMs) < c.watchCooldownSeconds * 1000L) {
            manager.metrics().recordWatchRun(result, false);
            return;
        }

        lastAlertMs = now;
        alertsFired++;
        manager.metrics().recordWatchRun(result, true);

        String alertType;
        String headline;
        ChunkResult focus = hotspot;
        Double deltaScore = null;

        if (deltaHit) {
            alertType = thresholdHit ? "lag_threshold_and_spike" : "lag_spike";
            deltaScore = spike.delta;
            ChunkResult spikeChunk = findChunk(result, spike.world, spike.cx, spike.cz);
            if (spikeChunk != null) {
                focus = spikeChunk;
            }
            headline = String.format(Locale.ROOT,
                    "[RustScan ALERTA] Pico de lag +%s en %s [%d,%d] (%.1f -> %.1f, diff %s -> %s)",
                    String.format(Locale.ROOT, "%.1f", spike.delta),
                    spike.world, spike.cx, spike.cz,
                    spike.before, spike.after,
                    previous != null ? previous.scanId : "-", result.scanId);
        } else {
            alertType = "lag_threshold";
            headline = String.format(Locale.ROOT,
                    "[RustScan ALERTA] Umbral de lag superado en %s [%d,%d]: %.1f >= %.1f (ent %d, tiles %d, hoppers %d, spawners %d)",
                    hotspot.world, hotspot.x, hotspot.z,
                    hotspot.score, c.watchLagThreshold,
                    hotspot.entities, hotspot.tiles, hotspot.hoppers, hotspot.spawners);
        }

        broadcastAlert(headline, focus);
        if (!c.watchWebhookUrl.isEmpty()) {
            webhook.sendAlert(c.watchWebhookUrl, alertType, headline, result, focus, deltaScore);
        }
    }

    private void broadcastAlert(String plainHeadline, ChunkResult focus) {
        String colored = "§c" + plainHeadline;
        plugin.getLogger().warning(plainHeadline);

        for (Player player : Bukkit.getOnlinePlayers()) {
            if (!player.hasPermission("rustscan.alerts")) {
                continue;
            }
            if (focus != null) {
                ScanSession.sendClickableChunk(player, colored, focus.world, focus.x, focus.z);
            } else {
                player.sendMessage(colored);
            }
        }
    }

    private static ChunkResult findChunk(ScanResult r, String world, int cx, int cz) {
        for (ChunkResult c : r.chunks) {
            if (c.x == cx && c.z == cz && c.world.equals(world)) {
                return c;
            }
        }
        return null;
    }

    private static Spike extractTopSpike(String diffOut) {
        if (diffOut == null || diffOut.startsWith("ERR")) {
            return null;
        }
        Spike best = null;
        for (String line : diffOut.split("\n")) {
            if (!line.startsWith("CHUNK_DELTA\t")) {
                continue;
            }
            String[] p = line.split("\t");
            if (p.length < 7) {
                continue;
            }
            try {
                double delta = Double.parseDouble(p[6]);
                if (delta <= 0.0) {
                    continue;
                }
                if (best == null || delta > best.delta) {
                    best = new Spike(
                            p[1],
                            Integer.parseInt(p[2]),
                            Integer.parseInt(p[3]),
                            Double.parseDouble(p[4]),
                            Double.parseDouble(p[5]),
                            delta);
                }
            } catch (NumberFormatException ignored) {
                // ignorar línea malformada
            }
        }
        return best;
    }

    private List<World> resolveWatchedWorlds(Config c) {
        List<World> worlds = new ArrayList<>();
        if (c.watchWorlds.isEmpty()) {
            for (World w : Bukkit.getWorlds()) {
                worlds.add(w);
                if (worlds.size() >= c.maxWorlds) {
                    break;
                }
            }
        } else {
            for (String name : c.watchWorlds) {
                World w = Bukkit.getWorld(name);
                if (w != null && !worlds.contains(w)) {
                    worlds.add(w);
                    if (worlds.size() >= c.maxWorlds) {
                        break;
                    }
                }
            }
        }
        return worlds;
    }

    private void reschedule() {
        cancelSchedule();
        if (enabled) {
            schedule();
        }
    }

    private void schedule() {
        long periodTicks = manager.config().watchIntervalSeconds * 20L;
        scheduleTask = Bukkit.getScheduler().runTaskTimer(
                plugin, () -> trigger(null, false), periodTicks, periodTicks);
    }

    public void shutdown() {
        cancelSchedule();
    }

    private void cancelSchedule() {
        if (scheduleTask != null) {
            scheduleTask.cancel();
            scheduleTask = null;
        }
    }

    private record Spike(String world, int cx, int cz, double before, double after, double delta) {
    }
}
