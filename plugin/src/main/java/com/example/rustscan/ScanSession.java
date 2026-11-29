package com.example.rustscan;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.event.ClickEvent;
import net.kyori.adventure.text.event.HoverEvent;
import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Chunk;
import org.bukkit.ChunkSnapshot;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.block.BlockState;
import org.bukkit.block.data.BlockData;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Entity;
import org.bukkit.entity.EntityType;
import org.bukkit.entity.Player;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * Estado y ejecución de un escaneo.
 *
 * <p>Todo el acceso a Bukkit ocurre en el main thread. La recolección se hace
 * por lotes y tanto el desempaquetado de ChunkSnapshot como las llamadas JNI
 * corren en el worker asíncrono; los resultados se aplican en el main thread.</p>
 */
public final class ScanSession {

    public enum Mode { BLOCKS, ENTITIES, LAG }

    private enum PendingKind { BLOCKS_BATCH, TILES, STATS }

    private static final Set<String> TILE_NAMES = Set.of(
            "SPAWNER", "HOPPER", "CHEST", "TRAPPED_CHEST", "ENDER_CHEST",
            "FURNACE", "BLAST_FURNACE", "SMOKER", "BREWING_STAND",
            "DISPENSER", "DROPPER", "BARREL", "BEACON", "LECTERN",
            "JUKEBOX", "CONDUIT", "BELL", "CAMPFIRE", "SOUL_CAMPFIRE",
            "CRAFTER", "TRIAL_SPAWNER", "VAULT", "END_PORTAL", "END_GATEWAY",
            "CHISELED_BOOKSHELF", "COMMAND_BLOCK", "CHAIN_COMMAND_BLOCK",
            "REPEATING_COMMAND_BLOCK", "STRUCTURE_BLOCK", "JIGSAW",
            "FLOWER_POT", "DECORATED_POT");

    private final RustScanPlugin plugin;
    private final Config config;
    private final CommandSender sender;
    private final List<Target> targets;
    private final Mode mode;
    private final List<Material> targetMaterials;
    private final Set<Material> targetMaterialSet;
    private final int[] targetOrdinals;
    private final BlockData[] targetBlockData;
    private final boolean targetIncludesAir;
    private final String targetLabel;
    private final EntityType entityFilter;
    private final int radius;
    private final boolean autoExport;
    private final ExecutorService worker;
    private final boolean quiet;
    private final Consumer<ScanResult> onComplete;
    private final boolean tileFastPath;
    private final boolean palettePrefilter;
    private final String scanId = UUID.randomUUID().toString().substring(0, 8);
    private final long startNanos = System.nanoTime();
    private final int totalChunks;

    private final List<ChunkResult> chunkResults = new ArrayList<>();
    private final Map<String, Long> entityTotals = new LinkedHashMap<>();
    private final Map<String, Long> tileTotals = new LinkedHashMap<>();

    private int targetIndex = 0;
    private int nextChunkInTarget = 0;
    private Target currentTarget;
    private int currentCx;
    private int currentCz;

    private int scannedChunks = 0;
    private int skippedChunks = 0;
    private int paletteSkippedChunks = 0;
    private long emptySectionsSkipped = 0;
    private volatile boolean cancelled = false;
    private boolean done = false;
    private String error = null;

    private long total = 0;
    private Location nearest = null;
    private double nearestDistance = -1.0;
    private long lastProgressNanos = 0;

    private CompletableFuture<?> pending = null;
    private PendingKind pendingKind = null;
    private List<ChunkKey> pendingChunks = List.of();
    private int pendingBatchSize = 0;

    public ScanSession(
            RustScanPlugin plugin,
            Config config,
            CommandSender sender,
            List<World> worlds,
            Mode mode,
            List<Material> targetMaterials,
            EntityType entityFilter,
            int radius,
            Integer yMinOverride,
            Integer yMaxOverride,
            boolean autoExport,
            ExecutorService worker) {
        this(plugin, config, sender, worlds, mode, targetMaterials, entityFilter,
                radius, yMinOverride, yMaxOverride, null, null, autoExport, worker, false, null);
    }

    public ScanSession(
            RustScanPlugin plugin,
            Config config,
            CommandSender sender,
            List<World> worlds,
            Mode mode,
            List<Material> targetMaterials,
            EntityType entityFilter,
            int radius,
            Integer yMinOverride,
            Integer yMaxOverride,
            Integer originXOverride,
            Integer originZOverride,
            boolean autoExport,
            ExecutorService worker,
            boolean quiet,
            Consumer<ScanResult> onComplete) {
        this.plugin = plugin;
        this.config = config;
        this.sender = sender;
        this.mode = mode;
        this.targetMaterials = targetMaterials == null ? List.of() : List.copyOf(targetMaterials);
        this.entityFilter = entityFilter;
        this.radius = Math.max(0, radius);
        this.autoExport = autoExport;
        this.worker = Objects.requireNonNull(worker, "worker");
        this.quiet = quiet;
        this.onComplete = onComplete;

        if (this.targetMaterials.isEmpty()) {
            this.targetMaterialSet = Set.of();
            this.targetOrdinals = new int[0];
            this.targetBlockData = new BlockData[0];
            this.targetIncludesAir = false;
            this.tileFastPath = false;
            this.palettePrefilter = false;
        } else {
            EnumSet<Material> set = EnumSet.noneOf(Material.class);
            set.addAll(this.targetMaterials);
            this.targetMaterialSet = set;
            this.targetOrdinals = new int[this.targetMaterials.size()];
            this.targetBlockData = new BlockData[this.targetMaterials.size()];
            boolean air = false;
            boolean allStateless = true;
            for (int i = 0; i < this.targetMaterials.size(); i++) {
                Material m = this.targetMaterials.get(i);
                this.targetOrdinals[i] = m.ordinal();
                BlockData bd = m.createBlockData();
                this.targetBlockData[i] = bd;
                if (m.isAir()) {
                    air = true;
                }
                if (bd.getAsString().indexOf('[') >= 0) {
                    allStateless = false;
                }
            }
            this.targetIncludesAir = air;
            this.tileFastPath = mode == Mode.BLOCKS
                    && config.tileFastPath
                    && this.targetMaterials.stream().allMatch(ScanSession::isTileMaterial);
            this.palettePrefilter = mode == Mode.BLOCKS
                    && !this.tileFastPath
                    && config.palettePrefilter
                    && allStateless;
        }

        this.targetLabel = switch (mode) {
            case BLOCKS -> String.join(",",
                    this.targetMaterials.stream().map(m -> m.getKey().toString()).toList());
            case ENTITIES -> entityFilter == null ? "all" : entityFilter.name();
            case LAG -> "lag";
        };

        int cfgMin = yMinOverride != null ? yMinOverride : config.blockYMin;
        int cfgMax = yMaxOverride != null ? yMaxOverride : config.blockYMax;

        List<Target> built = new ArrayList<>();
        int chunksSum = 0;
        for (World world : worlds) {
            Location origin = originFor(sender, world, originXOverride, originZOverride);
            int side = this.radius * 2 + 1;
            int centerChunkX = Math.floorDiv(origin.getBlockX(), 16);
            int centerChunkZ = Math.floorDiv(origin.getBlockZ(), 16);
            int minY = Math.max(world.getMinHeight(), Math.min(cfgMin, cfgMax));
            int maxY = Math.min(world.getMaxHeight() - 1, Math.max(cfgMin, cfgMax));
            if (minY > maxY) {
                continue;
            }
            int chunks = side * side;
            built.add(new Target(built.size(), world, origin, centerChunkX, centerChunkZ,
                    side, chunks, world.getMinHeight(), minY, maxY));
            chunksSum += chunks;
        }

        this.targets = List.copyOf(built);
        this.totalChunks = chunksSum;

        if (this.targets.isEmpty()) {
            this.error = "No hay mundos con un rango Y válido.";
            this.done = true;
        }
    }

    private static Location originFor(CommandSender sender, World world, Integer atX, Integer atZ) {
        if (atX != null && atZ != null) {
            double y = sender instanceof Player player && player.getWorld().equals(world)
                    ? player.getLocation().getY()
                    : world.getSpawnLocation().getY();
            return new Location(world, atX, y, atZ);
        }
        if (sender instanceof Player player && player.getWorld().equals(world)) {
            return player.getLocation();
        }
        return world.getSpawnLocation();
    }

    private static boolean isTileMaterial(Material material) {
        String name = material.name();
        if (TILE_NAMES.contains(name)) {
            return true;
        }
        return name.equals("SHULKER_BOX")
                || name.endsWith("_SHULKER_BOX")
                || name.contains("SIGN")
                || name.equals("BED")
                || name.endsWith("_BED")
                || name.equals("BANNER")
                || name.endsWith("_BANNER")
                || name.endsWith("_HEAD")
                || name.endsWith("_SKULL");
    }

    public void start() {
        if (error != null) {
            if (!quiet) {
                sender.sendMessage("§c[RustScan] " + error);
            }
            return;
        }

        if (quiet) {
            plugin.getLogger().info("Escaneo watch " + scanId + " en worker asíncrono ("
                    + targets.size() + " mundo(s), " + totalChunks + " chunks)");
            return;
        }

        String label = switch (mode) {
            case BLOCKS -> "bloques " + targetLabel;
            case ENTITIES -> entityFilter == null ? "entidades" : "entidad " + entityFilter.name();
            case LAG -> "lag";
        };

        String worldLabel;
        if (targets.size() == 1) {
            worldLabel = targets.get(0).world.getName();
        } else {
            List<String> names = targets.stream().map(t -> t.world.getName()).toList();
            worldLabel = targets.size() + " mundos (" + String.join(", ", names) + ")";
        }

        sender.sendMessage("§b[RustScan] §fEscaneando §e" + label
                + " §fen §e" + worldLabel
                + " §7(" + totalChunks + " chunks, radio " + radius + ")");

        if (mode == Mode.BLOCKS) {
            String yInfo = targets.size() == 1
                    ? "Y " + targets.get(0).minY + ".." + targets.get(0).maxY
                    : "Y configurado " + config.blockYMin + ".." + config.blockYMax;
            String path;
            if (tileFastPath) {
                path = "ruta tile entities";
            } else if (palettePrefilter) {
                path = "ruta snapshot async (palette+secciones)";
            } else {
                path = "ruta snapshot async (secciones)";
            }
            sender.sendMessage("§7" + yInfo + " · " + path
                    + " · lote " + config.chunkBatch + " chunks/tick");
        }

        plugin.getLogger().info("Escaneo " + scanId + " en worker asíncrono ("
                + targets.size() + " mundo(s), " + totalChunks + " chunks)");
    }

    public void tick() {
        if (done) {
            return;
        }
        if (error != null) {
            done = true;
            return;
        }

        if (pending != null) {
            if (!pending.isDone()) {
                return;
            }
            applyPending();
            if (error != null || cancelled) {
                done = true;
                updateProgress();
                return;
            }
            // Resultado aplicado: encolamos el siguiente lote en este mismo tick.
        }

        if (cancelled) {
            done = true;
            return;
        }

        try {
            if (mode == Mode.BLOCKS) {
                if (tileFastPath) {
                    tickTiles();
                } else {
                    tickBlocks();
                }
            } else {
                tickStats();
            }
        } catch (Throwable t) {
            fail(t);
            return;
        }

        if (pending == null && !hasMoreChunks()) {
            done = true;
        }
        updateProgress();
    }

    private boolean hasMoreChunks() {
        if (targetIndex >= targets.size()) {
            return false;
        }
        Target current = targets.get(targetIndex);
        if (nextChunkInTarget < current.totalChunks) {
            return true;
        }
        for (int i = targetIndex + 1; i < targets.size(); i++) {
            if (targets.get(i).totalChunks > 0) {
                return true;
            }
        }
        return false;
    }

    private boolean advanceChunk() {
        while (targetIndex < targets.size()) {
            Target t = targets.get(targetIndex);
            if (nextChunkInTarget >= t.totalChunks) {
                targetIndex++;
                nextChunkInTarget = 0;
                continue;
            }

            int index = nextChunkInTarget++;
            currentTarget = t;
            currentCx = t.centerChunkX + (index % t.side) - radius;
            currentCz = t.centerChunkZ + (index / t.side) - radius;
            return true;
        }
        return false;
    }

    private void tickBlocks() {
        int batchSize = Math.max(1, config.chunkBatch);
        int inspectLimit = batchSize * 8;
        List<SnapshotJob> batch = new ArrayList<>(batchSize);
        int inspected = 0;

        while (batch.size() < batchSize && inspected < inspectLimit && advanceChunk()) {
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                continue;
            }

            inspected++;
            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);

            if (palettePrefilter && !chunkContainsAny(chunk, targetBlockData)) {
                paletteSkippedChunks++;
                scannedChunks++;
                chunkResults.add(new ChunkResult(t.world.getName(), currentCx, currentCz));
                continue;
            }

            ChunkSnapshot snap = chunk.getChunkSnapshot(false, false, false);
            batch.add(new SnapshotJob(
                    t.index,
                    currentCx,
                    currentCz,
                    t.worldMinY,
                    t.minY,
                    t.maxY,
                    t.origin.getX(),
                    t.origin.getY(),
                    t.origin.getZ(),
                    snap));
        }

        if (batch.isEmpty()) {
            return;
        }

        submitObject(() -> processBlockBatch(batch), PendingKind.BLOCKS_BATCH, List.of(), batch.size());
    }

    private static boolean chunkContainsAny(Chunk chunk, BlockData[] blockData) {
        for (BlockData bd : blockData) {
            if (chunk.contains(bd)) {
                return true;
            }
        }
        return false;
    }

    /** Ejecutado en RustScan-Worker: desempaqueta solo secciones no vacías y llama a Rust. */
    private BlockBatchOutcome processBlockBatch(List<SnapshotJob> batch) {
        int[] fullSection = new int[4096];
        List<ChunkCount> counts = new ArrayList<>(batch.size());
        long batchTotal = 0;
        long sectionsSkipped = 0;
        int bestTarget = -1;
        int bestX = 0;
        int bestY = 0;
        int bestZ = 0;
        double bestDist = Double.POSITIVE_INFINITY;

        for (SnapshotJob job : batch) {
            if (cancelled) {
                break;
            }

            int firstSec = Math.floorDiv(job.minY, 16);
            int lastSec = Math.floorDiv(job.maxY, 16);
            long chunkCount = 0;

            for (int secY = firstSec; secY <= lastSec; secY++) {
                if (cancelled) {
                    break;
                }

                int secMinY = Math.max(job.minY, secY * 16);
                int secMaxY = Math.min(job.maxY, secY * 16 + 15);
                int sy = (secMinY - job.worldMinY) >> 4;

                if (!targetIncludesAir && job.snapshot.isSectionEmpty(sy)) {
                    sectionsSkipped++;
                    continue;
                }

                int secHeight = secMaxY - secMinY + 1;
                int[] buf = (secHeight == 16) ? fullSection : new int[256 * secHeight];
                int idx = 0;
                for (int y = secMinY; y <= secMaxY; y++) {
                    for (int z = 0; z < 16; z++) {
                        for (int x = 0; x < 16; x++) {
                            buf[idx++] = job.snapshot.getBlockType(x, y, z).ordinal();
                        }
                    }
                }

                String output = NativeBridge.scanChunk(
                        buf,
                        targetOrdinals,
                        job.cx,
                        job.cz,
                        secMinY,
                        secHeight,
                        job.ox,
                        job.oy,
                        job.oz);

                if (output == null) {
                    return BlockBatchOutcome.error("respuesta nula del núcleo Rust");
                }
                String[] parts = output.split("\t");
                if (parts.length < 6 || !parts[0].equals("OK")) {
                    return BlockBatchOutcome.error("Núcleo Rust: " + output);
                }

                long count = Long.parseLong(parts[1]);
                if (count > 0) {
                    chunkCount += count;
                    double dist = Double.parseDouble(parts[5]);
                    if (dist < bestDist) {
                        bestDist = dist;
                        bestTarget = job.targetIndex;
                        bestX = Integer.parseInt(parts[2]);
                        bestY = Integer.parseInt(parts[3]);
                        bestZ = Integer.parseInt(parts[4]);
                    }
                }
            }

            batchTotal += chunkCount;
            counts.add(new ChunkCount(job.targetIndex, job.cx, job.cz, chunkCount));
        }

        return new BlockBatchOutcome(
                null, counts, batchTotal, sectionsSkipped,
                bestTarget, bestX, bestY, bestZ, bestDist);
    }

    private void tickTiles() {
        int batchSize = Math.max(1, config.chunkBatch);
        List<TileBatch> batch = new ArrayList<>(batchSize);

        while (batch.size() < batchSize && advanceChunk()) {
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                continue;
            }

            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);
            List<int[]> tiles = new ArrayList<>();
            for (BlockState state : chunk.getTileEntities(false)) {
                if (!targetMaterialSet.contains(state.getType())) {
                    continue;
                }
                int y = state.getY();
                if (y < t.minY || y > t.maxY) {
                    continue;
                }
                tiles.add(new int[]{state.getX(), y, state.getZ()});
            }

            batch.add(new TileBatch(t.index, currentCx, currentCz,
                    t.origin.getX(), t.origin.getY(), t.origin.getZ(), tiles));
        }

        if (batch.isEmpty()) {
            return;
        }

        String tsv = toTileTsv(batch);
        List<ChunkKey> keys = new ArrayList<>(batch.size());
        for (TileBatch b : batch) {
            keys.add(new ChunkKey(b.targetIndex(), b.cx(), b.cz()));
        }
        submitObject(() -> NativeBridge.scanTiles(tsv), PendingKind.TILES, keys, batch.size());
    }

    private String toTileTsv(List<TileBatch> batch) {
        StringBuilder sb = new StringBuilder(256 * batch.size());
        for (TileBatch b : batch) {
            sb.append("CHUNK\t").append(b.targetIndex())
                    .append('\t').append(b.cx())
                    .append('\t').append(b.cz())
                    .append('\t').append(b.ox())
                    .append('\t').append(b.oy())
                    .append('\t').append(b.oz())
                    .append('\n');
            for (int[] tile : b.tiles()) {
                sb.append("TILE\t").append(tile[0])
                        .append('\t').append(tile[1])
                        .append('\t').append(tile[2])
                        .append('\n');
            }
        }
        return sb.toString();
    }

    private void tickStats() {
        int batchSize = Math.max(1, config.chunkBatch);
        List<ChunkStats> batch = new ArrayList<>(batchSize);

        while (batch.size() < batchSize && advanceChunk()) {
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                continue;
            }

            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);
            ChunkStats stats = new ChunkStats(t.index, currentCx, currentCz);

            for (Entity entity : chunk.getEntities()) {
                if (mode == Mode.ENTITIES && entityFilter != null && entity.getType() != entityFilter) {
                    continue;
                }
                stats.entities.merge(entity.getType().name(), 1, Integer::sum);
                stats.totalEntities++;
            }

            for (BlockState state : chunk.getTileEntities(false)) {
                String name = state.getType().name();
                stats.tiles.merge(name, 1, Integer::sum);
                stats.totalTiles++;
                if (name.equals("HOPPER")) {
                    stats.hoppers++;
                } else if (name.equals("SPAWNER")) {
                    stats.spawners++;
                }
            }

            batch.add(stats);
        }

        if (batch.isEmpty()) {
            return;
        }

        String tsv = toTsv(batch);
        submitObject(() -> NativeBridge.analyzeChunks(tsv), PendingKind.STATS, List.of(), batch.size());
    }

    private String toTsv(List<ChunkStats> batch) {
        StringBuilder sb = new StringBuilder(256 * batch.size());
        sb.append("WEIGHTS\t").append(config.entityWeight)
                .append('\t').append(config.tileWeight)
                .append('\t').append(config.hopperWeight)
                .append('\t').append(config.spawnerWeight)
                .append('\n');

        for (ChunkStats stats : batch) {
            sb.append("CHUNK\t").append(stats.targetIndex)
                    .append('\t').append(stats.x)
                    .append('\t').append(stats.z)
                    .append('\t').append(stats.totalEntities)
                    .append('\t').append(stats.totalTiles)
                    .append('\n');

            for (Map.Entry<String, Integer> entity : stats.entities.entrySet()) {
                sb.append("ENTITY\t").append(stats.targetIndex)
                        .append('\t').append(stats.x)
                        .append('\t').append(stats.z)
                        .append('\t').append(entity.getKey())
                        .append('\t').append(entity.getValue())
                        .append('\n');
            }

            for (Map.Entry<String, Integer> tile : stats.tiles.entrySet()) {
                sb.append("TILE\t").append(stats.targetIndex)
                        .append('\t').append(stats.x)
                        .append('\t').append(stats.z)
                        .append('\t').append(tile.getKey())
                        .append('\t').append(tile.getValue())
                        .append('\n');
            }
        }

        return sb.toString();
    }

    private <T> void submitObject(Supplier<T> task, PendingKind kind, List<ChunkKey> chunks, int batchSize) {
        this.pendingKind = kind;
        this.pendingChunks = chunks;
        this.pendingBatchSize = batchSize;
        try {
            this.pending = CompletableFuture.supplyAsync(task, worker);
        } catch (RuntimeException e) {
            fail(e);
        }
    }

    private void applyPending() {
        CompletableFuture<?> future = pending;
        PendingKind kind = pendingKind;
        List<ChunkKey> keys = pendingChunks;
        int batchSize = pendingBatchSize;

        pending = null;
        pendingKind = null;
        pendingChunks = List.of();
        pendingBatchSize = 0;

        Object raw;
        try {
            raw = future.get();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            fail(e);
            return;
        } catch (ExecutionException e) {
            fail(e.getCause() != null ? e.getCause() : e);
            return;
        }

        if (raw == null) {
            fail(new IllegalStateException("respuesta nula del núcleo Rust"));
            return;
        }

        try {
            switch (kind) {
                case BLOCKS_BATCH -> applyBlockBatch((BlockBatchOutcome) raw);
                case TILES -> applyTiles((String) raw, keys, batchSize);
                case STATS -> applyStats((String) raw, batchSize);
            }
        } catch (Throwable t) {
            fail(t);
        }
    }

    private void applyBlockBatch(BlockBatchOutcome out) {
        if (out.error != null) {
            error = out.error;
            done = true;
            return;
        }

        total += out.total;
        emptySectionsSkipped += out.sectionsSkipped;

        if (out.bestTarget >= 0 && (nearest == null || out.bestDist < nearestDistance)) {
            nearestDistance = out.bestDist;
            Target t = targetAt(out.bestTarget);
            nearest = new Location(t.world, out.bestX + 0.5, out.bestY, out.bestZ + 0.5);
        }

        for (ChunkCount c : out.counts) {
            Target t = targetAt(c.targetIndex);
            ChunkResult result = new ChunkResult(t.world.getName(), c.cx, c.cz);
            result.count = c.count;
            chunkResults.add(result);
        }

        scannedChunks += out.counts.size();
    }

    private void applyTiles(String output, List<ChunkKey> keys, int batchSize) {
        String[] lines = output.split("\n");
        if (lines.length == 0) {
            error = "Respuesta nativa vacía";
            done = true;
            return;
        }

        String[] head = lines[0].split("\t");
        if (head.length < 7 || !head[0].equals("OK")) {
            error = "Núcleo Rust: " + lines[0];
            done = true;
            return;
        }

        long nativeTotal = Long.parseLong(head[1]);
        int nearestTarget = Integer.parseInt(head[2]);
        if (nativeTotal > 0) {
            total += nativeTotal;
            double distance = Double.parseDouble(head[6]);
            if (nearest == null || distance < nearestDistance) {
                nearestDistance = distance;
                Target t = targetAt(nearestTarget);
                nearest = new Location(
                        t.world,
                        Double.parseDouble(head[3]) + 0.5,
                        Double.parseDouble(head[4]),
                        Double.parseDouble(head[5]) + 0.5);
            }
        }

        Map<String, Long> counts = new HashMap<>();
        for (int i = 1; i < lines.length; i++) {
            String line = lines[i];
            if (line.isEmpty()) {
                continue;
            }
            String[] parts = line.split("\t");
            if (parts[0].equals("ERR")) {
                error = "Núcleo Rust: " + line;
                done = true;
                return;
            }
            if (parts[0].equals("CHUNK") && parts.length >= 5) {
                counts.put(parts[1] + ":" + parts[2] + ":" + parts[3], Long.parseLong(parts[4]));
            }
        }

        for (ChunkKey key : keys) {
            long count = counts.getOrDefault(
                    key.targetIndex() + ":" + key.cx() + ":" + key.cz(), 0L);
            Target t = targetAt(key.targetIndex());
            ChunkResult result = new ChunkResult(t.world.getName(), key.cx, key.cz);
            result.count = count;
            chunkResults.add(result);
        }

        scannedChunks += batchSize;
    }

    private void applyStats(String output, int batchSize) {
        for (String line : output.split("\n")) {
            if (line.isEmpty()) {
                continue;
            }
            String[] parts = line.split("\t");
            switch (parts[0]) {
                case "OK" -> {
                    // cabecera
                }
                case "ERR" -> {
                    error = "Núcleo Rust: " + (parts.length > 2 ? parts[2] : line);
                    done = true;
                    return;
                }
                case "ENTITY" -> entityTotals.merge(parts[1], Long.parseLong(parts[2]), Long::sum);
                case "TILE" -> tileTotals.merge(parts[1], Long.parseLong(parts[2]), Long::sum);
                case "CHUNK" -> {
                    int targetIdx = Integer.parseInt(parts[1]);
                    Target t = targetAt(targetIdx);
                    ChunkResult result = new ChunkResult(
                            t.world.getName(),
                            Integer.parseInt(parts[2]),
                            Integer.parseInt(parts[3]));
                    result.score = Double.parseDouble(parts[4]);
                    result.entities = Long.parseLong(parts[5]);
                    result.tiles = Long.parseLong(parts[6]);
                    result.hoppers = Long.parseLong(parts[7]);
                    result.spawners = Long.parseLong(parts[8]);
                    chunkResults.add(result);
                }
                default -> {
                    // línea desconocida: ignorar por compatibilidad
                }
            }
        }

        scannedChunks += batchSize;
    }

    private Target targetAt(int index) {
        if (index >= 0 && index < targets.size()) {
            return targets.get(index);
        }
        return targets.get(0);
    }

    private void fail(Throwable t) {
        plugin.getLogger().severe("Error en escaneo " + scanId + ": " + t);
        t.printStackTrace();
        error = t.getClass().getSimpleName() + ": " + t.getMessage();
        done = true;
        pending = null;
    }

    private void updateProgress() {
        if (quiet) {
            return;
        }
        long now = System.nanoTime();
        if (now - lastProgressNanos < 500_000_000L) {
            return;
        }
        lastProgressNanos = now;

        if (sender instanceof Player player) {
            int pct = totalChunks == 0 ? 100 : (int) Math.min(100, scannedChunks * 100L / totalChunks);
            player.sendActionBar(Component.text(
                    "RustScan " + scannedChunks + "/" + totalChunks + " chunks (" + pct + "%)"));
        }
    }

    public void finish() {
        if (error != null) {
            sender.sendMessage("§c[RustScan] Error: §f" + error);
            return;
        }

        long durationMs = (System.nanoTime() - startNanos) / 1_000_000L;
        long totalEntities = entityTotals.values().stream().mapToLong(Long::longValue).sum();
        long totalTiles = tileTotals.values().stream().mapToLong(Long::longValue).sum();
        long resultTotal = mode == Mode.BLOCKS ? total : totalEntities;
        List<String> worldNames = targets.stream().map(t -> t.world.getName()).toList();

        ScanResult result = new ScanResult(
                scanId,
                mode.name().toLowerCase(Locale.ROOT),
                targetLabel,
                System.currentTimeMillis(),
                worldNames,
                radius,
                scannedChunks,
                skippedChunks,
                durationMs,
                resultTotal,
                nearest,
                entityTotals,
                tileTotals,
                chunkResults);

        plugin.scans().recordResult(result, !cancelled);

        if (quiet) {
            if (!cancelled && onComplete != null) {
                onComplete.accept(result);
            }
            return;
        }

        if (cancelled) {
            sender.sendMessage("§e[RustScan] Escaneo cancelado §7("
                    + scannedChunks + "/" + totalChunks + " chunks, " + durationMs + " ms)");
        } else if (mode == Mode.BLOCKS) {
            sendBlocksSummary(durationMs);
        } else if (mode == Mode.ENTITIES) {
            sendEntitiesSummary(durationMs, totalEntities, totalTiles);
        } else {
            sendLagSummary(durationMs);
        }

        if (skippedChunks > 0) {
            sender.sendMessage("§7Omitidos " + skippedChunks + " chunks no cargados.");
        }

        if (autoExport) {
            try {
                Path path = Exporter.export(result, "json", plugin);
                sender.sendMessage("§7Exportado: §f" + path);
            } catch (Exception e) {
                sender.sendMessage("§cNo se pudo exportar: " + e.getMessage());
            }
        }
    }

    private void sendBlocksSummary(long durationMs) {
        if (total == 0) {
            sender.sendMessage("§b[RustScan] §7No se encontraron §f" + targetLabel
                    + "§7 en " + scannedChunks + " chunks (" + durationMs + " ms).");
            sendOptimizationNote();
            return;
        }

        sender.sendMessage("§a[RustScan] §f" + total + " × §e" + targetLabel
                + " §fen " + scannedChunks + " chunks §7(" + durationMs + " ms, id " + scanId + ")");
        sendOptimizationNote();

        if (nearest != null) {
            String where = targets.size() > 1 ? nearest.getWorld().getName() + " " : "";
            String line = "§7Más cercano: §f" + where
                    + nearest.getBlockX() + ", " + nearest.getBlockY() + ", " + nearest.getBlockZ()
                    + " §7(" + String.format(Locale.ROOT, "%.1f", nearestDistance) + " bloques)";
            sendClickableLocation(sender, line, nearest.getWorld(),
                    nearest.getBlockX(), nearest.getBlockY(), nearest.getBlockZ());
        }

        List<ChunkResult> ranked = new ArrayList<>(chunkResults);
        ranked.removeIf(c -> c.count <= 0);
        ranked.sort(Comparator
                .comparingLong((ChunkResult c) -> c.count).reversed()
                .thenComparing(c -> c.world)
                .thenComparingInt(c -> c.x)
                .thenComparingInt(c -> c.z));

        int limit = Math.min(config.topChunks, ranked.size());
        boolean multi = targets.size() > 1;
        for (int i = 0; i < limit; i++) {
            ChunkResult c = ranked.get(i);
            String unit = c.count == 1 ? "bloque" : "bloques";
            String line = "§7" + (i + 1) + ". §f"
                    + (multi ? c.world + " " : "")
                    + "[" + c.x + "," + c.z + "] §e" + c.count + " §7" + unit;
            sendClickableChunk(sender, line, c.world, c.x, c.z);
        }
    }

    private void sendOptimizationNote() {
        if (paletteSkippedChunks > 0 || emptySectionsSkipped > 0) {
            sender.sendMessage("§7Optimización: palette omitió " + paletteSkippedChunks
                    + " chunks · secciones vacías omitidas: " + emptySectionsSkipped);
        }
    }

    private void sendEntitiesSummary(long durationMs, long totalEntities, long totalTiles) {
        String label = entityFilter == null
                ? "entidades"
                : entityFilter.name().toLowerCase(Locale.ROOT);

        sender.sendMessage("§a[RustScan] §f" + totalEntities + " " + label
                + " §7· §f" + totalTiles + " tile entities"
                + " §7· " + scannedChunks + " chunks"
                + " §7(" + durationMs + " ms, id " + scanId + ")");

        List<Map.Entry<String, Long>> top = new ArrayList<>(entityTotals.entrySet());
        top.sort(Map.Entry.<String, Long>comparingByValue().reversed());

        if (!top.isEmpty()) {
            StringBuilder sb = new StringBuilder("§7Top: §f");
            int limit = Math.min(8, top.size());
            for (int i = 0; i < limit; i++) {
                if (i > 0) {
                    sb.append("§7, §f");
                }
                sb.append(top.get(i).getKey()).append(' ').append(top.get(i).getValue());
            }
            sender.sendMessage(sb.toString());
        }
    }

    private void sendLagSummary(long durationMs) {
        List<ChunkResult> ranked = new ArrayList<>(chunkResults);
        ranked.removeIf(c -> c.score <= 0.0);
        ranked.sort(Comparator
                .comparingDouble((ChunkResult c) -> c.score).reversed()
                .thenComparing(c -> c.world)
                .thenComparingInt(c -> c.x)
                .thenComparingInt(c -> c.z));

        sender.sendMessage("§a[RustScan] §fTop chunks por lag §7("
                + scannedChunks + " chunks, " + durationMs + " ms, id " + scanId + ")");

        int limit = Math.min(config.topChunks, ranked.size());
        if (limit == 0) {
            sender.sendMessage("§7Sin actividad relevante.");
            return;
        }

        boolean multi = targets.size() > 1;
        for (int i = 0; i < limit; i++) {
            ChunkResult c = ranked.get(i);
            String line = "§7" + (i + 1) + ". §f"
                    + (multi ? c.world + " " : "")
                    + "[" + c.x + "," + c.z + "] §e"
                    + String.format(Locale.ROOT, "%.1f", c.score)
                    + " §7(ent " + c.entities + ", tiles " + c.tiles
                    + ", hoppers " + c.hoppers + ", spawners " + c.spawners + ")";
            sendClickableChunk(sender, line, c.world, c.x, c.z);
        }
    }

    static void sendClickableChunk(CommandSender sender, String legacyLine, String worldName, int cx, int cz) {
        if (!(sender instanceof Player)) {
            sender.sendMessage(legacyLine);
            return;
        }
        World world = Bukkit.getWorld(worldName);
        int bx = cx * 16 + 8;
        int bz = cz * 16 + 8;
        int by = world != null ? world.getHighestBlockYAt(bx, bz) + 1 : 64;
        sendClickableLocation(sender, legacyLine, world, bx, by, bz);
    }

    static void sendClickableLocation(CommandSender sender, String legacyLine, World world, int x, int y, int z) {
        if (!(sender instanceof Player player) || world == null) {
            sender.sendMessage(legacyLine);
            return;
        }
        String cmd = player.getWorld().equals(world)
                ? "/tp " + x + " " + y + " " + z
                : "/execute in " + world.getKey() + " run tp @s " + x + " " + y + " " + z;
        Component msg = LegacyComponentSerializer.legacySection().deserialize(legacyLine)
                .clickEvent(ClickEvent.runCommand(cmd))
                .hoverEvent(HoverEvent.showText(Component.text(
                        "Click para teletransportarte a " + world.getName() + " " + x + ", " + y + ", " + z)));
        player.sendMessage(msg);
    }

    public void cancel() {
        this.cancelled = true;
        if (pending == null) {
            this.done = true;
        }
    }

    public boolean isDone() {
        return done;
    }

    public boolean isCancelled() {
        return cancelled;
    }

    public int getTotalChunks() {
        return totalChunks;
    }

    public int getScannedChunks() {
        return scannedChunks;
    }

    public String progressText() {
        int pct = totalChunks == 0 ? 100 : (int) Math.min(100, scannedChunks * 100L / totalChunks);
        double seconds = (System.nanoTime() - startNanos) / 1_000_000_000.0;
        String world = currentTarget != null && targets.size() > 1
                ? " · " + currentTarget.world.getName()
                : "";
        return "Escaneando " + mode.name().toLowerCase(Locale.ROOT)
                + ": " + scannedChunks + "/" + totalChunks + " chunks (" + pct + "%)"
                + world
                + " · " + String.format(Locale.ROOT, "%.1f", seconds) + "s";
    }

    private record ChunkKey(int targetIndex, int cx, int cz) {
    }

    private record ChunkCount(int targetIndex, int cx, int cz, long count) {
    }

    private record SnapshotJob(
            int targetIndex, int cx, int cz, int worldMinY, int minY, int maxY,
            double ox, double oy, double oz, ChunkSnapshot snapshot) {
    }

    private record BlockBatchOutcome(
            String error,
            List<ChunkCount> counts,
            long total,
            long sectionsSkipped,
            int bestTarget,
            int bestX,
            int bestY,
            int bestZ,
            double bestDist) {
        static BlockBatchOutcome error(String message) {
            return new BlockBatchOutcome(message, List.of(), 0, 0, -1, 0, 0, 0, Double.POSITIVE_INFINITY);
        }
    }

    private record TileBatch(int targetIndex, int cx, int cz,
                             double ox, double oy, double oz, List<int[]> tiles) {
    }

    private static final class Target {
        final int index;
        final World world;
        final Location origin;
        final int centerChunkX;
        final int centerChunkZ;
        final int side;
        final int totalChunks;
        final int worldMinY;
        final int minY;
        final int maxY;

        Target(int index, World world, Location origin, int centerChunkX, int centerChunkZ,
               int side, int totalChunks, int worldMinY, int minY, int maxY) {
            this.index = index;
            this.world = world;
            this.origin = origin;
            this.centerChunkX = centerChunkX;
            this.centerChunkZ = centerChunkZ;
            this.side = side;
            this.totalChunks = totalChunks;
            this.worldMinY = worldMinY;
            this.minY = minY;
            this.maxY = maxY;
        }
    }
}
