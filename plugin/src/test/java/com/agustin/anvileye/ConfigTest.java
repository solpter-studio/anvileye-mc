package com.agustin.anvileye;

import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.plugin.java.JavaPlugin;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class ConfigTest {

    @Test
    void clampsInvalidValuesAndBuildsNativeTsv() {
        YamlConfiguration yaml = new YamlConfiguration();
        yaml.set("max-radius", 12);
        yaml.set("default-radius", 50); // clamp -> 12
        yaml.set("block-max-radius", -3); // clamp -> 0
        yaml.set("scan.max-worlds", 0); // min -> 1
        yaml.set("scan.batch-chunks", -2); // min -> 1
        yaml.set("lag.entity-weight", -1.5); // min -> 0.0
        yaml.set("lag.hopper-weight", 6.5);
        yaml.set("history.max-entries", 500); // clamp -> 200
        yaml.set("watch.enabled", true);
        yaml.set("watch.interval-seconds", 1); // min -> 5
        yaml.set("watch.radius", 99); // clamp -> 12
        yaml.set("watch.worlds", List.of("world", "world_nether"));
        yaml.set("watch.lag-threshold", 0.0); // min -> 0.1
        yaml.set("watch.delta-threshold", -4.0); // min -> 0.1
        yaml.set("watch.cooldown-seconds", -10); // min -> 0
        yaml.set("watch.webhook-url", "http://127.0.0.1:9999/hook");
        yaml.set("metrics.enabled", true);
        yaml.set("metrics.bind", "127.0.0.1");
        yaml.set("metrics.port", 80); // clamp -> 1024
        yaml.set("metrics.path", "/prom");
        yaml.set("offline.threads", 99); // clamp -> 32
        yaml.set("offline.max-radius", -10); // negativo -> default seguro 512
        yaml.set("offline.save-before-scan", true);

        JavaPlugin plugin = mock(JavaPlugin.class);
        when(plugin.getConfig()).thenReturn(yaml);

        Config cfg = new Config(plugin);
        assertEquals(12, cfg.maxRadius);
        assertEquals(12, cfg.defaultRadius);
        assertEquals(0, cfg.blockMaxRadius);
        assertEquals(1, cfg.maxWorlds);
        assertEquals(1, cfg.chunkBatch);
        assertTrue(cfg.watchEnabled);
        assertEquals(5, cfg.watchIntervalSeconds);
        assertEquals(12, cfg.watchRadius);
        assertEquals(List.of("world", "world_nether"), cfg.watchWorlds);
        assertEquals(32, cfg.offlineThreads);
        assertEquals(512, cfg.offlineMaxRadius);
        assertTrue(cfg.offlineSaveBeforeScan);

        String tsv = cfg.toNativeTsv();
        assertTrue(tsv.contains("entity_weight\t0.0\n"), tsv);
        assertTrue(tsv.contains("hopper_weight\t6.5\n"), tsv);
        assertTrue(tsv.contains("history_max_entries\t200\n"), tsv);
        assertTrue(tsv.contains("watch_enabled\ttrue\n"), tsv);
        assertTrue(tsv.contains("watch_interval_seconds\t5\n"), tsv);
        assertTrue(tsv.contains("watch_lag_threshold\t0.1\n"), tsv);
        assertTrue(tsv.contains("watch_delta_threshold\t0.1\n"), tsv);
        assertTrue(tsv.contains("watch_cooldown_seconds\t0\n"), tsv);
        assertTrue(tsv.contains("metrics_port\t1024\n"), tsv);
        assertTrue(tsv.contains("metrics_path\t/prom\n"), tsv);
        assertTrue(tsv.contains("offline_threads\t32\n"), tsv);
    }

    @Test
    void usesDefaultValuesWhenConfigIsEmpty() {
        YamlConfiguration empty = new YamlConfiguration();
        JavaPlugin plugin = mock(JavaPlugin.class);
        when(plugin.getConfig()).thenReturn(empty);

        Config cfg = new Config(plugin);
        assertEquals(16, cfg.maxRadius);
        assertEquals(4, cfg.defaultRadius);
        assertEquals(8, cfg.blockMaxRadius);
        assertEquals(4, cfg.maxWorlds);
        assertEquals(8, cfg.chunkBatch);
        assertEquals(-64, cfg.blockYMin);
        assertEquals(128, cfg.blockYMax);
        assertTrue(cfg.tileFastPath);
        assertTrue(cfg.palettePrefilter);
        assertFalse(cfg.watchEnabled);
        assertEquals(300, cfg.watchIntervalSeconds);
        assertEquals(6, cfg.watchRadius);
        assertTrue(cfg.watchWorlds.isEmpty());
        assertEquals(4, cfg.offlineThreads);
        assertEquals(512, cfg.offlineMaxRadius);
        assertFalse(cfg.offlineSaveBeforeScan);

        String tsv = cfg.toNativeTsv();
        assertTrue(tsv.contains("entity_weight\t1.0\n"), tsv);
        assertTrue(tsv.contains("tile_weight\t2.0\n"), tsv);
        assertTrue(tsv.contains("hopper_weight\t5.0\n"), tsv);
        assertTrue(tsv.contains("spawner_weight\t3.0\n"), tsv);
        assertTrue(tsv.contains("top_chunks\t10\n"), tsv);
        assertTrue(tsv.contains("history_max_entries\t20\n"), tsv);
        assertTrue(tsv.contains("history_dir\thistory\n"), tsv);
        assertTrue(tsv.contains("export_dir\texports\n"), tsv);
        assertTrue(tsv.contains("watch_enabled\tfalse\n"), tsv);
        assertTrue(tsv.contains("watch_lag_threshold\t50.0\n"), tsv);
        assertTrue(tsv.contains("watch_delta_threshold\t15.0\n"), tsv);
        assertTrue(tsv.contains("watch_cooldown_seconds\t60\n"), tsv);
        assertTrue(tsv.contains("watch_webhook_url\t\n"), tsv);
        assertTrue(tsv.contains("metrics_enabled\tfalse\n"), tsv);
        assertTrue(tsv.contains("metrics_bind\t127.0.0.1\n"), tsv);
        assertTrue(tsv.contains("metrics_port\t9125\n"), tsv);
        assertTrue(tsv.contains("metrics_path\t/metrics\n"), tsv);
        assertTrue(tsv.contains("metrics_web_enabled\ttrue\n"), tsv);
        assertTrue(tsv.contains("metrics_auth_token\t\n"), tsv);
        assertTrue(tsv.contains("offline_threads\t4\n"), tsv);
        assertTrue(tsv.contains("health_bloat_kb\t256\n"), tsv);
        assertTrue(tsv.contains("health_tile_bloat_kb\t64\n"), tsv);
        assertTrue(tsv.contains("health_entity_threshold\t50\n"), tsv);
        assertTrue(tsv.contains("health_tile_threshold\t32\n"), tsv);
        assertTrue(tsv.contains("health_hopper_threshold\t16\n"), tsv);
        assertTrue(tsv.contains("health_score_threshold\t50.0\n"), tsv);
        assertTrue(tsv.contains("audit_flag_spawn_eggs\ttrue\n"), tsv);
        assertTrue(tsv.contains("audit_max_potion_amplifier\t4\n"), tsv);
    }

    @Test
    void normalizesMetricsPathWithoutLeadingSlash() {
        JavaPlugin plugin = mock(JavaPlugin.class);

        YamlConfiguration noSlash = new YamlConfiguration();
        noSlash.set("metrics.path", "custom/prom");
        when(plugin.getConfig()).thenReturn(noSlash);
        assertTrue(new Config(plugin).toNativeTsv().contains("metrics_path\t/custom/prom\n"));

        YamlConfiguration blank = new YamlConfiguration();
        blank.set("metrics.path", "   ");
        when(plugin.getConfig()).thenReturn(blank);
        assertTrue(new Config(plugin).toNativeTsv().contains("metrics_path\t/metrics\n"));

        YamlConfiguration withSlash = new YamlConfiguration();
        withSlash.set("metrics.path", "  /telemetry  ");
        when(plugin.getConfig()).thenReturn(withSlash);
        assertTrue(new Config(plugin).toNativeTsv().contains("metrics_path\t/telemetry\n"));
    }

    @Test
    void sanitizesNullAndWhitespaceWebhookUrl() {
        JavaPlugin plugin = mock(JavaPlugin.class);

        YamlConfiguration nullUrl = new YamlConfiguration();
        nullUrl.set("watch.webhook-url", null);
        when(plugin.getConfig()).thenReturn(nullUrl);
        assertTrue(new Config(plugin).toNativeTsv().contains("watch_webhook_url\t\n"));

        YamlConfiguration spacesOnly = new YamlConfiguration();
        spacesOnly.set("watch.webhook-url", "   \t  ");
        when(plugin.getConfig()).thenReturn(spacesOnly);
        assertTrue(new Config(plugin).toNativeTsv().contains("watch_webhook_url\t\n"));

        YamlConfiguration padded = new YamlConfiguration();
        padded.set("watch.webhook-url", "  http://127.0.0.1:9999/hook \r\n ");
        when(plugin.getConfig()).thenReturn(padded);
        assertTrue(new Config(plugin).toNativeTsv()
                .contains("watch_webhook_url\thttp://127.0.0.1:9999/hook\n"));

        // CRLF o espacios internos en URL se rechazan completamente (anti HTTP smuggling)
        YamlConfiguration crlf = new YamlConfiguration();
        crlf.set("watch.webhook-url", "http://127.0.0.1:9999/hook\r\nX-Injected: 1");
        when(plugin.getConfig()).thenReturn(crlf);
        assertTrue(new Config(plugin).toNativeTsv().contains("watch_webhook_url\t\n"));

        // -.inf, NaN, 1e308 y TSV injection en directorios se sanitizan
        YamlConfiguration hostile = new YamlConfiguration();
        hostile.set("lag.hopper-weight", Double.NEGATIVE_INFINITY);
        hostile.set("lag.entity-weight", Double.NaN);
        hostile.set("lag.tile-weight", 1e308);
        hostile.set("export.directory", "exports\ntop_chunks\t1");
        when(plugin.getConfig()).thenReturn(hostile);
        String tsv = new Config(plugin).toNativeTsv();
        assertTrue(tsv.contains("hopper_weight\t5.0\n"), tsv);
        assertTrue(tsv.contains("entity_weight\t1.0\n"), tsv);
        assertTrue(tsv.contains("tile_weight\t1.0E9\n"), tsv);
        assertFalse(tsv.contains("\ntop_chunks\t1\n"), tsv);
        // audit.banned-items: [] emite sentinel explícito __EMPTY__ para permitir desactivar la lista
        YamlConfiguration emptyBanned = new YamlConfiguration();
        emptyBanned.set("audit.banned-items", List.of());
        when(plugin.getConfig()).thenReturn(emptyBanned);
        assertTrue(new Config(plugin).toNativeTsv().contains("audit_banned_items\t__EMPTY__\n"));
    }
}
