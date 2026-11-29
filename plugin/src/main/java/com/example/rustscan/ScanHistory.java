package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * Historial acotado de escaneos, persistido en TSV ligero en
 * plugins/RustScan/history/ para soportar /rscan history y /rscan diff
 * incluso entre reinicios.
 */
public final class ScanHistory {

    private final RustScanPlugin plugin;
    private final List<ScanResult> entries = new ArrayList<>();

    public ScanHistory(RustScanPlugin plugin) {
        this.plugin = plugin;
    }

    public void load(Config config) {
        entries.clear();
        Path dir = historyDir(config);
        Path index = dir.resolve("index.tsv");
        if (!Files.exists(index)) {
            return;
        }
        try {
            List<String> lines = Files.readAllLines(index);
            for (String line : lines) {
                String id = line.trim();
                if (id.isEmpty()) {
                    continue;
                }
                Path file = dir.resolve(id + ".tsv");
                if (!Files.exists(file)) {
                    continue;
                }
                ScanResult loaded = readEntry(file);
                if (loaded != null) {
                    entries.add(loaded);
                }
            }
            trim(config);
        } catch (IOException e) {
            plugin.getLogger().warning("No se pudo cargar el historial: " + e.getMessage());
        }
    }

    public void record(ScanResult result, Config config) {
        entries.add(result);
        Path dir = historyDir(config);
        try {
            Files.createDirectories(dir);
            Files.writeString(dir.resolve(result.scanId + ".tsv"), serialize(result));
            trim(config);
            writeIndex(dir);
        } catch (IOException e) {
            plugin.getLogger().warning("No se pudo guardar el historial: " + e.getMessage());
        }
    }

    public List<ScanResult> recent(int limit) {
        int n = Math.min(Math.max(1, limit), entries.size());
        List<ScanResult> out = new ArrayList<>(n);
        for (int i = entries.size() - 1; i >= entries.size() - n; i--) {
            out.add(entries.get(i));
        }
        return out;
    }

    public List<String> ids() {
        List<String> out = new ArrayList<>(entries.size());
        for (int i = entries.size() - 1; i >= 0; i--) {
            out.add(entries.get(i).scanId);
        }
        return out;
    }

    public ScanResult find(String idOrPrefix) {
        if (idOrPrefix == null || idOrPrefix.isEmpty()) {
            return null;
        }
        String needle = idOrPrefix.toLowerCase(Locale.ROOT);
        ScanResult match = null;
        for (int i = entries.size() - 1; i >= 0; i--) {
            ScanResult r = entries.get(i);
            String id = r.scanId.toLowerCase(Locale.ROOT);
            if (id.equals(needle)) {
                return r;
            }
            if (id.startsWith(needle)) {
                if (match != null) {
                    return null; // ambiguo
                }
                match = r;
            }
        }
        return match;
    }

    /** Devuelve los dos escaneos más recientes del mismo tipo (A = anterior, B = más reciente). */
    public ScanResult[] findLatestPair() {
        if (entries.size() < 2) {
            return null;
        }
        ScanResult newest = entries.get(entries.size() - 1);
        for (int i = entries.size() - 2; i >= 0; i--) {
            ScanResult candidate = entries.get(i);
            if (candidate.type.equals(newest.type)) {
                return new ScanResult[]{candidate, newest};
            }
        }
        return null;
    }

    private void trim(Config config) {
        Path dir = historyDir(config);
        while (entries.size() > config.historyMaxEntries) {
            ScanResult evicted = entries.remove(0);
            try {
                Files.deleteIfExists(dir.resolve(evicted.scanId + ".tsv"));
            } catch (IOException ignored) {
                // mejor esfuerzo
            }
        }
    }

    private void writeIndex(Path dir) throws IOException {
        StringBuilder sb = new StringBuilder();
        for (ScanResult r : entries) {
            sb.append(r.scanId).append('\n');
        }
        Files.writeString(dir.resolve("index.tsv"), sb.toString());
    }

    private Path historyDir(Config config) {
        return plugin.getDataFolder().toPath().resolve(config.historyDirectory);
    }

    private static String serialize(ScanResult r) {
        StringBuilder sb = new StringBuilder(512);
        sb.append("META\t").append(clean(r.scanId))
                .append('\t').append(clean(r.type))
                .append('\t').append(clean(r.targetLabel))
                .append('\t').append(r.timestampMs)
                .append('\t').append(clean(String.join(",", r.worlds)))
                .append('\t').append(r.radius)
                .append('\t').append(r.chunksScanned)
                .append('\t').append(r.chunksSkipped)
                .append('\t').append(r.durationMs)
                .append('\t').append(r.total)
                .append('\n');

        if (r.nearest != null && r.nearest.getWorld() != null) {
            sb.append("NEAREST\t").append(clean(r.nearest.getWorld().getName()))
                    .append('\t').append(r.nearest.getBlockX())
                    .append('\t').append(r.nearest.getBlockY())
                    .append('\t').append(r.nearest.getBlockZ())
                    .append('\n');
        }
        for (Map.Entry<String, Long> e : r.entityTotals.entrySet()) {
            sb.append("ENTITY\t").append(clean(e.getKey()))
                    .append('\t').append(e.getValue()).append('\n');
        }
        for (Map.Entry<String, Long> e : r.tileTotals.entrySet()) {
            sb.append("TILE\t").append(clean(e.getKey()))
                    .append('\t').append(e.getValue()).append('\n');
        }
        for (ChunkResult c : r.chunks) {
            if (c.count == 0 && c.score == 0.0 && c.entities == 0 && c.tiles == 0) {
                continue;
            }
            sb.append("CHUNK\t").append(clean(c.world))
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
        return sb.toString();
    }

    private static ScanResult readEntry(Path file) {
        try {
            List<String> lines = Files.readAllLines(file);
            String scanId = null;
            String type = null;
            String target = null;
            long ts = 0;
            List<String> worlds = List.of();
            int radius = 0;
            int scanned = 0;
            int skipped = 0;
            long duration = 0;
            long total = 0;
            Location nearest = null;
            Map<String, Long> entities = new LinkedHashMap<>();
            Map<String, Long> tiles = new LinkedHashMap<>();
            List<ChunkResult> chunks = new ArrayList<>();

            for (String line : lines) {
                if (line.isEmpty()) {
                    continue;
                }
                String[] p = line.split("\t", -1);
                switch (p[0]) {
                    case "META" -> {
                        if (p.length < 11) {
                            return null;
                        }
                        scanId = p[1];
                        type = p[2];
                        target = p[3];
                        ts = Long.parseLong(p[4]);
                        worlds = p[5].isEmpty()
                                ? List.of()
                                : Arrays.asList(p[5].split(","));
                        radius = Integer.parseInt(p[6]);
                        scanned = Integer.parseInt(p[7]);
                        skipped = Integer.parseInt(p[8]);
                        duration = Long.parseLong(p[9]);
                        total = Long.parseLong(p[10]);
                    }
                    case "NEAREST" -> {
                        if (p.length >= 5) {
                            World w = Bukkit.getWorld(p[1]);
                            if (w != null) {
                                nearest = new Location(w,
                                        Double.parseDouble(p[2]) + 0.5,
                                        Double.parseDouble(p[3]),
                                        Double.parseDouble(p[4]) + 0.5);
                            }
                        }
                    }
                    case "ENTITY" -> {
                        if (p.length >= 3) {
                            entities.put(p[1], Long.parseLong(p[2]));
                        }
                    }
                    case "TILE" -> {
                        if (p.length >= 3) {
                            tiles.put(p[1], Long.parseLong(p[2]));
                        }
                    }
                    case "CHUNK" -> {
                        if (p.length >= 10) {
                            ChunkResult c = new ChunkResult(p[1],
                                    Integer.parseInt(p[2]),
                                    Integer.parseInt(p[3]));
                            c.count = Long.parseLong(p[4]);
                            c.score = Double.parseDouble(p[5]);
                            c.entities = Long.parseLong(p[6]);
                            c.tiles = Long.parseLong(p[7]);
                            c.hoppers = Long.parseLong(p[8]);
                            c.spawners = Long.parseLong(p[9]);
                            chunks.add(c);
                        }
                    }
                    default -> {
                        // ignorar
                    }
                }
            }

            if (scanId == null || type == null) {
                return null;
            }
            return new ScanResult(scanId, type, target, ts, worlds, radius,
                    scanned, skipped, duration, total, nearest, entities, tiles, chunks);
        } catch (Exception e) {
            return null;
        }
    }

    private static String clean(String s) {
        return s == null ? "" : s.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
    }
}
