package com.example.rustscan;

import java.util.LinkedHashMap;
import java.util.Map;

/** Datos recolectados de un chunk antes de enviarlos al núcleo Rust. */
public final class ChunkStats {

    public final int targetIndex;
    public final int x;
    public final int z;
    public final Map<String, Integer> entities = new LinkedHashMap<>();
    public final Map<String, Integer> tiles = new LinkedHashMap<>();
    public int totalEntities;
    public int totalTiles;
    public int hoppers;
    public int spawners;

    public ChunkStats(int targetIndex, int x, int z) {
        this.targetIndex = targetIndex;
        this.x = x;
        this.z = z;
    }
}
