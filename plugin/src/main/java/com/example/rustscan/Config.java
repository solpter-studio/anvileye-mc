package com.example.rustscan;

import org.bukkit.plugin.java.JavaPlugin;

import java.util.List;

/** Valores de configuración validados y listos para usar. */
public final class Config {

    public final int maxRadius;
    public final int defaultRadius;
    public final int blockMaxRadius;
    public final int maxWorlds;
    public final int chunkBatch;
    public final int blockBudgetMs;
    public final int blockYMin;
    public final int blockYMax;
    public final int maxResults;
    public final int topChunks;
    public final double entityWeight;
    public final double tileWeight;
    public final double hopperWeight;
    public final double spawnerWeight;
    public final boolean tileFastPath;
    public final boolean palettePrefilter;
    public final int historyMaxEntries;
    public final String historyDirectory;
    public final String exportDirectory;

    public final boolean watchEnabled;
    public final int watchIntervalSeconds;
    public final int watchRadius;
    public final List<String> watchWorlds;
    public final double watchLagThreshold;
    public final double watchDeltaThreshold;
    public final int watchCooldownSeconds;
    public final String watchWebhookUrl;

    public final boolean metricsEnabled;
    public final String metricsBind;
    public final int metricsPort;
    public final String metricsPath;

    public Config(JavaPlugin plugin) {
        var c = plugin.getConfig();

        this.maxRadius = Math.max(1, c.getInt("max-radius", 16));
        this.defaultRadius = clamp(c.getInt("default-radius", 4), 0, maxRadius);
        this.blockMaxRadius = clamp(c.getInt("block-max-radius", 8), 0, maxRadius);
        this.maxWorlds = Math.max(1, c.getInt("scan.max-worlds", 4));
        this.chunkBatch = Math.max(1, c.getInt("scan.batch-chunks", 8));
        this.blockBudgetMs = Math.max(1, c.getInt("scan.block-budget-ms", 4));
        this.blockYMin = c.getInt("scan.block-y-min", -64);
        this.blockYMax = c.getInt("scan.block-y-max", 128);
        this.maxResults = Math.max(1, c.getInt("scan.max-results", 20));
        this.topChunks = Math.max(1, c.getInt("lag.top-chunks", 10));
        this.entityWeight = Math.max(0.0, c.getDouble("lag.entity-weight", 1.0));
        this.tileWeight = Math.max(0.0, c.getDouble("lag.tile-weight", 2.0));
        this.hopperWeight = Math.max(0.0, c.getDouble("lag.hopper-weight", 5.0));
        this.spawnerWeight = Math.max(0.0, c.getDouble("lag.spawner-weight", 3.0));
        this.tileFastPath = c.getBoolean("scan.tile-fast-path", true);
        this.palettePrefilter = c.getBoolean("scan.palette-prefilter", true);
        this.historyMaxEntries = clamp(c.getInt("history.max-entries", 20), 1, 200);
        this.historyDirectory = c.getString("history.directory", "history");
        this.exportDirectory = c.getString("export.directory", "exports");

        this.watchEnabled = c.getBoolean("watch.enabled", false);
        this.watchIntervalSeconds = Math.max(5, c.getInt("watch.interval-seconds", 300));
        this.watchRadius = clamp(c.getInt("watch.radius", 6), 0, maxRadius);
        this.watchWorlds = List.copyOf(c.getStringList("watch.worlds"));
        this.watchLagThreshold = Math.max(0.1, c.getDouble("watch.lag-threshold", 50.0));
        this.watchDeltaThreshold = Math.max(0.1, c.getDouble("watch.delta-threshold", 15.0));
        this.watchCooldownSeconds = Math.max(0, c.getInt("watch.cooldown-seconds", 60));
        String url = c.getString("watch.webhook-url", "");
        this.watchWebhookUrl = url == null ? "" : url.trim();

        this.metricsEnabled = c.getBoolean("metrics.enabled", false);
        String bind = c.getString("metrics.bind", "127.0.0.1");
        this.metricsBind = (bind == null || bind.isBlank()) ? "127.0.0.1" : bind.trim();
        this.metricsPort = clamp(c.getInt("metrics.port", 9125), 1024, 65535);
        String path = c.getString("metrics.path", "/metrics");
        if (path == null || path.isBlank()) {
            path = "/metrics";
        }
        this.metricsPath = path.startsWith("/") ? path : "/" + path;
    }

    private static int clamp(int value, int min, int max) {
        return Math.max(min, Math.min(max, value));
    }
}
