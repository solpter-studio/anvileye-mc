package com.example.rustscan;

import org.bukkit.Location;

import java.util.List;
import java.util.Map;

/** Resultado completo de un escaneo, usado por export, history y diff. */
public final class ScanResult {

    public final String scanId;
    public final String type;
    public final String targetLabel;
    public final long timestampMs;
    /** Nombres de los mundos separados por coma, para compatibilidad. */
    public final String world;
    public final List<String> worlds;
    public final int radius;
    public final int chunksScanned;
    public final int chunksSkipped;
    public final long durationMs;
    public final long total;
    public final Location nearest;
    public final Map<String, Long> entityTotals;
    public final Map<String, Long> tileTotals;
    public final List<ChunkResult> chunks;

    public ScanResult(
            String scanId,
            String type,
            String targetLabel,
            long timestampMs,
            List<String> worlds,
            int radius,
            int chunksScanned,
            int chunksSkipped,
            long durationMs,
            long total,
            Location nearest,
            Map<String, Long> entityTotals,
            Map<String, Long> tileTotals,
            List<ChunkResult> chunks) {
        this.scanId = scanId;
        this.type = type;
        this.targetLabel = targetLabel == null ? type : targetLabel;
        this.timestampMs = timestampMs;
        this.worlds = List.copyOf(worlds);
        this.world = String.join(", ", worlds);
        this.radius = radius;
        this.chunksScanned = chunksScanned;
        this.chunksSkipped = chunksSkipped;
        this.durationMs = durationMs;
        this.total = total;
        this.nearest = nearest;
        this.entityTotals = Map.copyOf(entityTotals);
        this.tileTotals = Map.copyOf(tileTotals);
        this.chunks = List.copyOf(chunks);
    }
}
