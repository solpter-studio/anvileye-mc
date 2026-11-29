package com.example.rustscan;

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
    }
}
