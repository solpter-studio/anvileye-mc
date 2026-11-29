package com.example.rustscan;

/** Resultado agregado de un chunk. */
public final class ChunkResult {

    public final String world;
    public final int x;
    public final int z;
    public long count;
    public double score;
    public long entities;
    public long tiles;
    public long hoppers;
    public long spawners;

    public ChunkResult(String world, int x, int z) {
        this.world = world;
        this.x = x;
        this.z = z;
    }
}
