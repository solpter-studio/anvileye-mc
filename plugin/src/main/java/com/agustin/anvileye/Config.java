package com.agustin.anvileye;

import org.bukkit.plugin.java.JavaPlugin;

import java.util.List;

/** Lee config.yml de Bukkit y lo sincroniza con el motor Rust en formato TSV. */
public final class Config {

    public final int maxRadius;
    public final int defaultRadius;
    public final int blockMaxRadius;
    public final int maxWorlds;
    public final int chunkBatch;
    public final int blockBudgetMs;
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
        this.maxRadius = clamp(c.getInt("max-radius", 16), 1, 2048);
        this.defaultRadius = clamp(c.getInt("default-radius", 4), 0, maxRadius);
        this.blockMaxRadius = clamp(c.getInt("block-max-radius", 8), 0, maxRadius);
        this.maxWorlds = clamp(c.getInt("scan.max-worlds", 4), 1, 64);
        this.chunkBatch = clamp(c.getInt("scan.batch-chunks", 8), 1, 256);
        this.blockBudgetMs = clamp(c.getInt("scan.block-budget-ms", 4), 1, 50);
        this.blockYMin = c.getInt("scan.block-y-min", -64);
        this.blockYMax = c.getInt("scan.block-y-max", 128);
        this.tileFastPath = c.getBoolean("scan.tile-fast-path", true);
        this.palettePrefilter = c.getBoolean("scan.palette-prefilter", true);
        this.watchEnabled = c.getBoolean("watch.enabled", false);
        this.watchIntervalSeconds = clamp(c.getInt("watch.interval-seconds", 300), 5, 86_400);
        this.watchRadius = clamp(c.getInt("watch.radius", 6), 0, maxRadius);
        this.watchWorlds = List.copyOf(c.getStringList("watch.worlds"));
        this.offlineThreads = clamp(c.getInt("offline.threads", 4), 1, 32);
        int rawOfflineMax = c.getInt("offline.max-radius", 512);
        this.offlineMaxRadius = rawOfflineMax <= 0 ? 512 : clamp(rawOfflineMax, 1, 4096);
        this.offlineSaveBeforeScan = c.getBoolean("offline.save-before-scan", false);

        StringBuilder sb = new StringBuilder(256);
        append(sb, "entity_weight", sanitizeDouble(c.getDouble("lag.entity-weight", 1.0), 0.0, 1e9, 1.0));
        append(sb, "tile_weight", sanitizeDouble(c.getDouble("lag.tile-weight", 2.0), 0.0, 1e9, 2.0));
        append(sb, "hopper_weight", sanitizeDouble(c.getDouble("lag.hopper-weight", 5.0), 0.0, 1e9, 5.0));
        append(sb, "spawner_weight", sanitizeDouble(c.getDouble("lag.spawner-weight", 3.0), 0.0, 1e9, 3.0));
        append(sb, "top_chunks", clamp(c.getInt("lag.top-chunks", 10), 1, 500));
        append(sb, "history_max_entries", clamp(c.getInt("history.max-entries", 20), 1, 200));
        append(sb, "history_dir", sanitizeString(c.getString("history.directory", "history"), "history"));
        append(sb, "export_dir", sanitizeString(c.getString("export.directory", "exports"), "exports"));
        append(sb, "watch_enabled", watchEnabled);
        append(sb, "watch_interval_seconds", watchIntervalSeconds);
        append(sb, "watch_radius", watchRadius);
        append(sb, "watch_lag_threshold", sanitizeDouble(c.getDouble("watch.lag-threshold", 50.0), 0.1, 1e9, 50.0));
        append(sb, "watch_delta_threshold", sanitizeDouble(c.getDouble("watch.delta-threshold", 15.0), 0.1, 1e9, 15.0));
        append(sb, "watch_cooldown_seconds", clamp(c.getInt("watch.cooldown-seconds", 60), 0, 86_400 * 30));
        append(sb, "watch_webhook_url", sanitizeUrl(c.getString("watch.webhook-url", "")));
        append(sb, "metrics_enabled", c.getBoolean("metrics.enabled", false));
        append(sb, "metrics_bind", sanitizeString(c.getString("metrics.bind", "127.0.0.1"), "127.0.0.1"));
        append(sb, "metrics_port", clamp(c.getInt("metrics.port", 9125), 1024, 65535));
        append(sb, "metrics_path", normalizeMetricsPath(c.getString("metrics.path", "/metrics")));
        append(sb, "metrics_web_enabled", c.getBoolean("metrics.web-enabled", true));
        append(sb, "metrics_auth_token", sanitizeString(c.getString("metrics.auth-token", ""), ""));
        append(sb, "offline_threads", offlineThreads);
        append(sb, "health_bloat_kb", clamp(c.getInt("health.bloat-kb", 256), 1, 65_536));
        append(sb, "health_tile_bloat_kb", clamp(c.getInt("health.tile-bloat-kb", 64), 1, 65_536));
        append(sb, "health_entity_threshold", clamp(c.getInt("health.entity-threshold", 50), 1, 1_000_000));
        append(sb, "health_tile_threshold", clamp(c.getInt("health.tile-threshold", 32), 1, 1_000_000));
        append(sb, "health_hopper_threshold", clamp(c.getInt("health.hopper-threshold", 16), 1, 1_000_000));
        append(sb, "health_score_threshold", sanitizeDouble(c.getDouble("health.score-threshold", 50.0), 1.0, 1e9, 50.0));
        if (c.contains("audit.banned-items")) {
            List<String> banned = c.getStringList("audit.banned-items");
            String joined = banned.stream()
                    .map(s -> sanitizeString(s, ""))
                    .filter(s -> !s.isEmpty())
                    .reduce((a, b) -> a + "," + b)
                    .orElse("__EMPTY__");
            append(sb, "audit_banned_items", joined);
        }
        append(sb, "audit_flag_spawn_eggs", c.getBoolean("audit.flag-spawn-eggs", true));
        append(sb, "audit_max_potion_amplifier", clamp(c.getInt("audit.max-potion-amplifier", 4), 0, 255));
        this.nativeTsv = sb.toString();
    }

    public String toNativeTsv() {
        return nativeTsv;
    }

    private static double sanitizeDouble(double val, double min, double max, double fallback) {
        if (!Double.isFinite(val)) return fallback;
        return Math.max(min, Math.min(max, val));
    }

    private static String sanitizeString(String raw, String fallback) {
        if (raw == null) return fallback;
        String cleaned = raw.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ').trim();
        return cleaned.isEmpty() ? fallback : cleaned;
    }

    private static String sanitizeUrl(String raw) {
        if (raw == null) return "";
        String trimmed = raw.trim();
        for (int i = 0; i < trimmed.length(); i++) {
            char ch = trimmed.charAt(i);
            if (ch <= 0x20 || ch == 0x7f) return "";
        }
        return trimmed;
    }

    private static String normalizeMetricsPath(String raw) {
        String path = sanitizeString(raw, "/metrics");
        if (path.indexOf(' ') >= 0 || path.indexOf('?') >= 0) return "/metrics";
        return path.startsWith("/") ? path : "/" + path;
    }

    private static void append(StringBuilder sb, String key, Object val) {
        sb.append(key).append('\t').append(val == null ? "" : val).append('\n');
    }

    private static int clamp(int value, int min, int max) {
        return Math.max(min, Math.min(max, value));
    }
}
