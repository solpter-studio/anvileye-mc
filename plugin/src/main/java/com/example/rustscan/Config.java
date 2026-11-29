package com.example.rustscan;

import org.bukkit.plugin.java.JavaPlugin;

import java.util.List;

/** Lee config.yml de Bukkit y lo sincroniza con el motor Rust en formato TSV. */
public final class Config {

    public final int maxRadius;
    public final int defaultRadius;
    public final int blockMaxRadius;
    public final int maxWorlds;
    public final int chunkBatch;
    public final int blockYMin;
    public final int blockYMax;
    public final boolean tileFastPath;
    public final boolean palettePrefilter;
    public final boolean watchEnabled;
    public final int watchIntervalSeconds;
    public final int watchRadius;
    public final List<String> watchWorlds;
    public final int offlineThreads;
    public final int offlineMaxRadius;
    public final boolean offlineSaveBeforeScan;
    private final String nativeTsv;

    public Config(JavaPlugin plugin) {
        var c = plugin.getConfig();
        this.maxRadius = Math.max(1, c.getInt("max-radius", 16));
        this.defaultRadius = clamp(c.getInt("default-radius", 4), 0, maxRadius);
        this.blockMaxRadius = clamp(c.getInt("block-max-radius", 8), 0, maxRadius);
        this.maxWorlds = Math.max(1, c.getInt("scan.max-worlds", 4));
        this.chunkBatch = Math.max(1, c.getInt("scan.batch-chunks", 8));
        this.blockYMin = c.getInt("scan.block-y-min", -64);
        this.blockYMax = c.getInt("scan.block-y-max", 128);
        this.tileFastPath = c.getBoolean("scan.tile-fast-path", true);
        this.palettePrefilter = c.getBoolean("scan.palette-prefilter", true);
        this.watchEnabled = c.getBoolean("watch.enabled", false);
        this.watchIntervalSeconds = Math.max(5, c.getInt("watch.interval-seconds", 300));
        this.watchRadius = clamp(c.getInt("watch.radius", 6), 0, maxRadius);
        this.watchWorlds = List.copyOf(c.getStringList("watch.worlds"));
        this.offlineThreads = clamp(c.getInt("offline.threads", 4), 1, 32);
        this.offlineMaxRadius = Math.max(0, c.getInt("offline.max-radius", 512));
        this.offlineSaveBeforeScan = c.getBoolean("offline.save-before-scan", false);

        StringBuilder sb = new StringBuilder(256);
        append(sb, "entity_weight", Math.max(0.0, c.getDouble("lag.entity-weight", 1.0)));
        append(sb, "tile_weight", Math.max(0.0, c.getDouble("lag.tile-weight", 2.0)));
        append(sb, "hopper_weight", Math.max(0.0, c.getDouble("lag.hopper-weight", 5.0)));
        append(sb, "spawner_weight", Math.max(0.0, c.getDouble("lag.spawner-weight", 3.0)));
        append(sb, "top_chunks", Math.max(1, c.getInt("lag.top-chunks", 10)));
        append(sb, "history_max_entries", clamp(c.getInt("history.max-entries", 20), 1, 200));
        append(sb, "history_dir", c.getString("history.directory", "history"));
        append(sb, "export_dir", c.getString("export.directory", "exports"));
        append(sb, "watch_enabled", watchEnabled);
        append(sb, "watch_interval_seconds", watchIntervalSeconds);
        append(sb, "watch_radius", watchRadius);
        append(sb, "watch_lag_threshold", Math.max(0.1, c.getDouble("watch.lag-threshold", 50.0)));
        append(sb, "watch_delta_threshold", Math.max(0.1, c.getDouble("watch.delta-threshold", 15.0)));
        append(sb, "watch_cooldown_seconds", Math.max(0, c.getInt("watch.cooldown-seconds", 60)));
        append(sb, "watch_webhook_url", sanitizeString(c.getString("watch.webhook-url", ""), ""));
        append(sb, "metrics_enabled", c.getBoolean("metrics.enabled", false));
        append(sb, "metrics_bind", sanitizeString(c.getString("metrics.bind", "127.0.0.1"), "127.0.0.1"));
        append(sb, "metrics_port", clamp(c.getInt("metrics.port", 9125), 1024, 65535));
        append(sb, "metrics_path", normalizeMetricsPath(c.getString("metrics.path", "/metrics")));
        append(sb, "metrics_web_enabled", c.getBoolean("metrics.web-enabled", true));
        append(sb, "metrics_auth_token", sanitizeString(c.getString("metrics.auth-token", ""), ""));
        append(sb, "offline_threads", offlineThreads);
        append(sb, "health_bloat_kb", Math.max(1, c.getInt("health.bloat-kb", 256)));
        append(sb, "health_tile_bloat_kb", Math.max(1, c.getInt("health.tile-bloat-kb", 64)));
        append(sb, "health_entity_threshold", Math.max(1, c.getInt("health.entity-threshold", 50)));
        append(sb, "health_tile_threshold", Math.max(1, c.getInt("health.tile-threshold", 32)));
        append(sb, "health_hopper_threshold", Math.max(1, c.getInt("health.hopper-threshold", 16)));
        append(sb, "health_score_threshold", Math.max(1.0, c.getDouble("health.score-threshold", 50.0)));
        List<String> banned = c.getStringList("audit.banned-items");
        if (!banned.isEmpty()) {
            String joined = banned.stream()
                    .map(s -> sanitizeString(s, ""))
                    .filter(s -> !s.isEmpty())
                    .reduce((a, b) -> a + "," + b)
                    .orElse("");
            append(sb, "audit_banned_items", joined);
        }
        append(sb, "audit_flag_spawn_eggs", c.getBoolean("audit.flag-spawn-eggs", true));
        append(sb, "audit_max_potion_amplifier", clamp(c.getInt("audit.max-potion-amplifier", 4), 0, 255));
        this.nativeTsv = sb.toString();
    }

    public String toNativeTsv() {
        return nativeTsv;
    }

    private static String sanitizeString(String raw, String fallback) {
        if (raw == null) return fallback;
        String cleaned = raw.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ').trim();
        return cleaned.isEmpty() ? fallback : cleaned;
    }

    private static String normalizeMetricsPath(String raw) {
        String path = sanitizeString(raw, "/metrics");
        return path.startsWith("/") ? path : "/" + path;
    }

    private static void append(StringBuilder sb, String key, Object val) {
        sb.append(key).append('\t').append(val == null ? "" : val).append('\n');
    }

    private static int clamp(int value, int min, int max) {
        return Math.max(min, Math.min(max, value));
    }
}
