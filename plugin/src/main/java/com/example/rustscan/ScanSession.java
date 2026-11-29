package com.example.rustscan;

import net.kyori.adventure.text.Component;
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

import java.util.ArrayList;
import java.util.EnumSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.function.Function;
import java.util.function.Supplier;

/**
 * Colector fino de Bukkit para un escaneo. Toda la acumulación, análisis,
 * historial, métricas y alertas ocurren en el motor Rust.
 */
public final class ScanSession {

    public enum Mode { BLOCKS, ENTITIES, LAG }

    private static final Set<String> TILE_NAMES = Set.of(
            "SPAWNER", "HOPPER", "CHEST", "TRAPPED_CHEST", "ENDER_CHEST",
            "FURNACE", "BLAST_FURNACE", "SMOKER", "BREWING_STAND",
            "DISPENSER", "DROPPER", "BARREL", "BEACON", "LECTERN",
            "JUKEBOX", "CONDUIT", "BELL", "CAMPFIRE", "SOUL_CAMPFIRE",
            "CRAFTER", "TRIAL_SPAWNER", "VAULT", "END_PORTAL", "END_GATEWAY",
            "CHISELED_BOOKSHELF", "COMMAND_BLOCK", "CHAIN_COMMAND_BLOCK",
            "REPEATING_COMMAND_BLOCK", "STRUCTURE_BLOCK", "JIGSAW",
            "DECORATED_POT");

    private final RustScanPlugin plugin;
    private final Config config;
    private final CommandSender sender;
    private final List<Target> targets;
    private final Mode mode;
    private final Set<Material> targetSet;
    private final int[] targetOrdinals;
    private final BlockData[] targetBlockData;
    private final boolean targetIncludesAir;
    private final String targetLabel;
    private final EntityType entityFilter;
    private final int radius;
    private final boolean autoExport;
    private final ExecutorService worker;
    private final NativeBridge.Backend nativeApi;
    private final boolean isWatch;
    private final boolean manualWatch;
    private final boolean tileFastPath;
    private final boolean palettePrefilter;
    private final int totalChunks;
    private final long startNanos = System.nanoTime();

    private String scanId;
    private int targetIndex = 0;
    private int nextChunkInTarget = 0;
    private Target currentTarget;
    private int currentCx;
    private int currentCz;
    private int scannedChunks = 0;
    private int skippedChunks = 0;
    private int paletteSkippedChunks = 0;
    private long lastProgressNanos = 0;

    private volatile boolean cancelled = false;
    private boolean done = false;
    private String error = null;
    private boolean errorReported = false;
    private CompletableFuture<String> pending = null;
    private int pendingCount = 0;

    public ScanSession(
            RustScanPlugin plugin,
            Config config,
            CommandSender sender,
            List<World> worlds,
            Mode mode,
            List<Material> materials,
            EntityType entityFilter,
            int radius,
            Integer yMinOverride,
            Integer yMaxOverride,
            Integer atX,
            Integer atZ,
            boolean autoExport,
            ExecutorService worker,
            boolean isWatch,
            boolean manualWatch) {
        this(plugin, config, sender, worlds, mode, materials, entityFilter, radius,
                yMinOverride, yMaxOverride, atX, atZ, autoExport, worker, isWatch, manualWatch,
                NativeBridge.DEFAULT, Material::createBlockData);
    }

    ScanSession(
            RustScanPlugin plugin,
            Config config,
            CommandSender sender,
            List<World> worlds,
            Mode mode,
            List<Material> materials,
            EntityType entityFilter,
            int radius,
            Integer yMinOverride,
            Integer yMaxOverride,
            Integer atX,
            Integer atZ,
            boolean autoExport,
            ExecutorService worker,
            boolean isWatch,
            boolean manualWatch,
            NativeBridge.Backend nativeApi,
            Function<Material, BlockData> blockDataFactory) {
        this.plugin = plugin;
        this.config = config;
        this.sender = sender;
        this.mode = mode;
        this.entityFilter = entityFilter;
        this.radius = Math.max(0, radius);
        this.autoExport = autoExport;
        this.worker = worker;
        this.nativeApi = nativeApi;
        this.isWatch = isWatch;
        this.manualWatch = manualWatch;

        List<Material> mats = materials == null ? List.of() : materials;
        if (mats.isEmpty()) {
            this.targetSet = Set.of();
            this.targetOrdinals = new int[0];
            this.targetBlockData = new BlockData[0];
            this.targetIncludesAir = false;
            this.tileFastPath = false;
            this.palettePrefilter = false;
        } else {
            EnumSet<Material> set = EnumSet.noneOf(Material.class);
            set.addAll(mats);
            this.targetSet = set;
            this.targetOrdinals = new int[mats.size()];
            this.targetBlockData = new BlockData[mats.size()];
            boolean air = false;
            boolean stateless = true;
            for (int i = 0; i < mats.size(); i++) {
                Material m = mats.get(i);
                targetOrdinals[i] = m.ordinal();
                BlockData bd = blockDataFactory.apply(m);
                targetBlockData[i] = bd;
                if (isAirMaterial(m)) air = true;
                if (bd.getAsString().indexOf('[') >= 0) stateless = false;
            }
            this.targetIncludesAir = air;
            this.tileFastPath = mode == Mode.BLOCKS && config.tileFastPath
                    && mats.stream().allMatch(ScanSession::isTileMaterial);
            this.palettePrefilter = mode == Mode.BLOCKS && !this.tileFastPath
                    && config.palettePrefilter && stateless;
        }

        this.targetLabel = switch (mode) {
            case BLOCKS -> String.join(",", mats.stream().map(m -> m.getKey().toString()).toList());
            case ENTITIES -> entityFilter == null ? "all" : entityFilter.name();
            case LAG -> "lag";
        };

        int cfgMin = yMinOverride != null ? yMinOverride : config.blockYMin;
        int cfgMax = yMaxOverride != null ? yMaxOverride : config.blockYMax;
        List<Target> built = new ArrayList<>();
        int sum = 0;
        for (World w : worlds) {
            Location origin = originFor(sender, w, atX, atZ);
            int side = this.radius * 2 + 1;
            int minY = Math.max(w.getMinHeight(), Math.min(cfgMin, cfgMax));
            int maxY = Math.min(w.getMaxHeight() - 1, Math.max(cfgMin, cfgMax));
            if (minY > maxY) continue;
            built.add(new Target(w, origin, Math.floorDiv(origin.getBlockX(), 16),
                    Math.floorDiv(origin.getBlockZ(), 16), side, side * side,
                    w.getMinHeight(), minY, maxY));
            sum += side * side;
        }
        this.targets = List.copyOf(built);
        this.totalChunks = sum;

        if (this.targets.isEmpty()) {
            this.error = "No hay mundos con un rango Y válido.";
            this.done = true;
        }
    }

    static Location originFor(CommandSender sender, World world, Integer atX, Integer atZ) {
        if (atX != null && atZ != null) {
            double y = sender instanceof Player p && p.getWorld().equals(world)
                    ? p.getLocation().getY() : world.getSpawnLocation().getY();
            return new Location(world, atX, y, atZ);
        }
        if (sender instanceof Player p && p.getWorld().equals(world)) {
            return p.getLocation();
        }
        return world.getSpawnLocation();
    }

    private static boolean isAirMaterial(Material m) {
        return m == Material.AIR || m == Material.CAVE_AIR || m == Material.VOID_AIR;
    }

    private static boolean isTileMaterial(Material m) {
        String n = m.name();
        if (n.equals("PISTON_HEAD")) return false;
        return TILE_NAMES.contains(n) || n.equals("SHULKER_BOX") || n.endsWith("_SHULKER_BOX")
                || n.contains("SIGN") || n.equals("BED") || n.endsWith("_BED")
                || n.equals("BANNER") || n.endsWith("_BANNER")
                || n.endsWith("_HEAD") || n.endsWith("_SKULL");
    }

    public void start() {
        if (error != null) {
            if (!isWatch) {
                sender.sendMessage("§c[RustScan] " + error);
                errorReported = true;
            }
            return;
        }

        String worldsCsv = String.join(",", targets.stream().map(t -> cleanTsv(t.world.getName())).toList());
        String startedId = nativeApi.beginScan(
                mode.name().toLowerCase(Locale.ROOT), cleanTsv(targetLabel), worldsCsv, radius, totalChunks);
        if (startedId == null || startedId.isEmpty() || startedId.startsWith("ERR")) {
            error = "No se pudo iniciar sesión nativa: " + startedId;
            done = true;
            if (!isWatch) {
                sender.sendMessage("§c[RustScan] " + error);
                errorReported = true;
            }
            return;
        }
        this.scanId = startedId;

        if (isWatch) {
            plugin.getLogger().info("Escaneo watch " + scanId + " en worker asíncrono ("
                    + targets.size() + " mundo(s), " + totalChunks + " chunks)");
            return;
        }

        String label = switch (mode) {
            case BLOCKS -> "bloques " + targetLabel;
            case ENTITIES -> entityFilter == null ? "entidades" : "entidad " + entityFilter.name();
            case LAG -> "lag";
        };
        String worldLabel = targets.size() == 1
                ? targets.get(0).world.getName()
                : targets.size() + " mundos (" + String.join(", ",
                        targets.stream().map(t -> t.world.getName()).toList()) + ")";

        sender.sendMessage("§b[RustScan] §fEscaneando §e" + label + " §fen §e" + worldLabel
                + " §7(" + totalChunks + " chunks, radio " + radius + ")");

        if (mode == Mode.BLOCKS) {
            String yInfo = targets.size() == 1
                    ? "Y " + targets.get(0).minY + ".." + targets.get(0).maxY
                    : "Y " + targets.stream().mapToInt(t -> t.minY).min().orElse(config.blockYMin)
                            + ".." + targets.stream().mapToInt(t -> t.maxY).max().orElse(config.blockYMax);
            String path = tileFastPath ? "ruta tile entities"
                    : (palettePrefilter ? "ruta snapshot async (palette+secciones)"
                            : "ruta snapshot async (secciones)");
            sender.sendMessage("§7" + yInfo + " · " + path + " · lote " + config.chunkBatch + " chunks/tick");
        }
        plugin.getLogger().info("Escaneo " + scanId + " en worker asíncrono ("
                + targets.size() + " mundo(s), " + totalChunks + " chunks)");
    }

    public void tick() {
        if (done || error != null) {
            done = true;
            return;
        }
        if (pending != null) {
            if (!pending.isDone()) return;
            applyPending();
            if (error != null || cancelled) {
                done = true;
                updateProgress();
                return;
            }
        }
        if (cancelled) {
            done = true;
            return;
        }

        try {
            if (mode == Mode.BLOCKS) {
                if (tileFastPath) tickTiles();
                else tickBlocks();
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
        if (targetIndex >= targets.size()) return false;
        if (nextChunkInTarget < targets.get(targetIndex).totalChunks) return true;
        for (int i = targetIndex + 1; i < targets.size(); i++) {
            if (targets.get(i).totalChunks > 0) return true;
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
            int idx = nextChunkInTarget++;
            currentTarget = t;
            currentCx = t.centerX + (idx % t.side) - radius;
            currentCz = t.centerZ + (idx / t.side) - radius;
            return true;
        }
        return false;
    }

    private void tickBlocks() {
        int batchSize = Math.max(1, config.chunkBatch);
        int inspectLimit = Math.max(batchSize * 8, 64);
        long budgetDeadline = System.nanoTime() + config.blockBudgetMs * 1_000_000L;
        List<SnapshotJob> batch = new ArrayList<>(batchSize);
        StringBuilder emptyTsv = new StringBuilder();
        int inspected = 0;
        int emptyCount = 0;

        while (batch.size() < batchSize && inspected < inspectLimit && advanceChunk()) {
            inspected++;
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                if (inspected >= 16 && System.nanoTime() >= budgetDeadline) break;
                continue;
            }
            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);
            if (palettePrefilter && !chunkContainsAny(chunk, targetBlockData)) {
                paletteSkippedChunks++;
                emptyCount++;
                emptyTsv.append(cleanTsv(t.world.getName())).append('\t').append(currentCx)
                        .append('\t').append(currentCz).append('\n');
                if (System.nanoTime() >= budgetDeadline) break;
                continue;
            }
            batch.add(new SnapshotJob(cleanTsv(t.world.getName()), currentCx, currentCz,
                    t.worldMinY, t.minY, t.maxY,
                    t.origin.getX(), t.origin.getY(), t.origin.getZ(),
                    chunk.getChunkSnapshot(false, false, false)));
            if (System.nanoTime() >= budgetDeadline) break;
        }

        if (emptyCount > 0) {
            String emptyRes = nativeApi.recordEmptyChunks(scanId, emptyTsv.toString());
            if (emptyRes == null || emptyRes.startsWith("ERR")) {
                error = "Núcleo Rust: " + emptyRes;
                done = true;
                return;
            }
            scannedChunks += emptyCount;
        }
        if (!batch.isEmpty()) {
            submit(() -> processSnapshotsInRust(batch), batch.size());
        }
    }

    private String processSnapshotsInRust(List<SnapshotJob> batch) {
        int[] fullSection = new int[4096];
        for (SnapshotJob job : batch) {
            if (cancelled) break;
            int firstSec = Math.floorDiv(job.minY, 16);
            int lastSec = Math.floorDiv(job.maxY, 16);
            long emptySecs = 0;
            boolean sentAny = false;

            for (int secY = firstSec; secY <= lastSec; secY++) {
                if (cancelled) break;
                int secMinY = Math.max(job.minY, secY * 16);
                int secMaxY = Math.min(job.maxY, secY * 16 + 15);
                int sy = (secMinY - job.worldMinY) >> 4;
                if (!targetIncludesAir && job.snap.isSectionEmpty(sy)) {
                    emptySecs++;
                    continue;
                }
                int secHeight = secMaxY - secMinY + 1;
                int[] buf = secHeight == 16 ? fullSection : new int[256 * secHeight];
                int idx = 0;
                for (int y = secMinY; y <= secMaxY; y++) {
                    for (int z = 0; z < 16; z++) {
                        for (int x = 0; x < 16; x++) {
                            buf[idx++] = job.snap.getBlockType(x, y, z).ordinal();
                        }
                    }
                }
                String res = nativeApi.feedBlockSection(
                        scanId, job.world, job.cx, job.cz, buf, targetOrdinals,
                        secMinY, secHeight, job.ox, job.oy, job.oz, false, 0L);
                if (res == null || res.startsWith("ERR")) return res;
                sentAny = true;
            }
            if (!cancelled) {
                String res = nativeApi.feedBlockSection(
                        scanId, job.world, job.cx, job.cz, new int[0], targetOrdinals,
                        0, 0, job.ox, job.oy, job.oz, true, emptySecs);
                if (res == null || res.startsWith("ERR")) return res;
            }
            if (!sentAny && cancelled) break;
        }
        return "OK";
    }

    private void tickTiles() {
        int batchSize = Math.max(1, config.chunkBatch);
        int inspectLimit = Math.max(batchSize * 16, 128);
        long budgetDeadline = System.nanoTime() + config.blockBudgetMs * 1_000_000L;
        StringBuilder sb = new StringBuilder(256 * batchSize);
        int count = 0;
        int inspected = 0;

        while (count < batchSize && inspected < inspectLimit && advanceChunk()) {
            inspected++;
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                if (inspected >= 16 && System.nanoTime() >= budgetDeadline) break;
                continue;
            }
            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);
            sb.append("CHUNK\t").append(cleanTsv(t.world.getName())).append('\t').append(currentCx)
                    .append('\t').append(currentCz).append('\t').append(t.origin.getX())
                    .append('\t').append(t.origin.getY()).append('\t').append(t.origin.getZ()).append('\n');
            for (BlockState state : chunk.getTileEntities(false)) {
                if (!targetSet.contains(state.getType())) continue;
                int y = state.getY();
                if (y < t.minY || y > t.maxY) continue;
                sb.append("TILE\t").append(state.getX()).append('\t').append(y)
                        .append('\t').append(state.getZ()).append('\n');
            }
            count++;
            if (System.nanoTime() >= budgetDeadline) break;
        }

        if (count > 0) {
            String tsv = sb.toString();
            submit(() -> nativeApi.feedTiles(scanId, tsv), count);
        }
    }

    private void tickStats() {
        int batchSize = Math.max(1, config.chunkBatch);
        int inspectLimit = Math.max(batchSize * 16, 128);
        long budgetDeadline = System.nanoTime() + config.blockBudgetMs * 1_000_000L;
        StringBuilder sb = new StringBuilder(256 * batchSize);
        int count = 0;
        int inspected = 0;

        while (count < batchSize && inspected < inspectLimit && advanceChunk()) {
            inspected++;
            Target t = currentTarget;
            if (!t.world.isChunkLoaded(currentCx, currentCz)) {
                skippedChunks++;
                if (inspected >= 16 && System.nanoTime() >= budgetDeadline) break;
                continue;
            }
            Chunk chunk = t.world.getChunkAt(currentCx, currentCz);
            Map<String, Integer> entities = new LinkedHashMap<>();
            Map<String, Integer> tiles = new LinkedHashMap<>();
            int entTotal = 0;
            int tileTotal = 0;

            for (Entity e : chunk.getEntities()) {
                if (mode == Mode.ENTITIES && entityFilter != null && e.getType() != entityFilter) {
                    continue;
                }
                entities.merge(e.getType().name(), 1, Integer::sum);
                entTotal++;
            }
            for (BlockState s : chunk.getTileEntities(false)) {
                tiles.merge(s.getType().name(), 1, Integer::sum);
                tileTotal++;
            }

            String w = cleanTsv(t.world.getName());
            sb.append("CHUNK\t").append(w).append('\t').append(currentCx).append('\t')
                    .append(currentCz).append('\t').append(entTotal).append('\t').append(tileTotal).append('\n');
            for (var e : entities.entrySet()) {
                sb.append("ENTITY\t").append(w).append('\t').append(currentCx).append('\t')
                        .append(currentCz).append('\t').append(e.getKey()).append('\t').append(e.getValue()).append('\n');
            }
            for (var e : tiles.entrySet()) {
                sb.append("TILE\t").append(w).append('\t').append(currentCx).append('\t')
                        .append(currentCz).append('\t').append(e.getKey()).append('\t').append(e.getValue()).append('\n');
            }
            count++;
            if (System.nanoTime() >= budgetDeadline) break;
        }

        if (count > 0) {
            String tsv = sb.toString();
            submit(() -> nativeApi.feedStats(scanId, tsv), count);
        }
    }

    private static boolean chunkContainsAny(Chunk chunk, BlockData[] bds) {
        for (BlockData bd : bds) {
            if (chunk.contains(bd)) return true;
        }
        return false;
    }

    private void submit(Supplier<String> task, int batchCount) {
        this.pendingCount = batchCount;
        try {
            this.pending = CompletableFuture.supplyAsync(task, worker);
        } catch (RuntimeException e) {
            fail(e);
        }
    }

    private void applyPending() {
        CompletableFuture<String> future = pending;
        int batchCount = pendingCount;
        pending = null;
        pendingCount = 0;
        try {
            String res = future.get();
            if (res == null || res.startsWith("ERR")) {
                error = "Núcleo Rust: " + res;
                done = true;
                return;
            }
            scannedChunks += batchCount;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            fail(e);
        } catch (ExecutionException e) {
            fail(e.getCause() != null ? e.getCause() : e);
        } catch (java.util.concurrent.CancellationException e) {
            fail(e);
        }
    }

    private void fail(Throwable t) {
        plugin.getLogger().severe("Error en escaneo " + scanId + ": " + t);
        error = t.getClass().getSimpleName() + ": " + t.getMessage();
        done = true;
        pending = null;
    }

    private void updateProgress() {
        if (isWatch) return;
        long now = System.nanoTime();
        if (now - lastProgressNanos < 500_000_000L) return;
        lastProgressNanos = now;
        int processed = scannedChunks + skippedChunks;
        int pct = totalChunks == 0 ? 100 : (int) Math.min(100, processed * 100L / totalChunks);
        if (sender instanceof Player player) {
            player.sendActionBar(Component.text(
                    "RustScan " + processed + "/" + totalChunks + " chunks (" + pct + "%)"));
        }
    }

    public void finish() {
        long durationMs = (System.nanoTime() - startNanos) / 1_000_000L;
        String id = scanId;
        int skipped = skippedChunks;
        int palSkipped = paletteSkippedChunks;
        boolean wasCancelled = cancelled;

        if (error != null) {
            if (!errorReported && !isWatch) {
                sender.sendMessage("§c[RustScan] Error: §f" + error);
            }
            // Limpia la sesión activa en Rust si llegó a iniciarse para evitar fugas en active_scans
            if (id != null && !id.isEmpty() && !id.startsWith("ERR")) {
                try {
                    worker.execute(() -> nativeApi.finishScan(
                            id, durationMs, skipped, palSkipped, true, false, isWatch, manualWatch));
                } catch (RuntimeException ignored) {}
            }
            return;
        }

        try {
            worker.execute(() -> {
                String out;
                try {
                    out = nativeApi.finishScan(
                            id, durationMs, skipped, palSkipped, wasCancelled, autoExport, isWatch, manualWatch);
                } catch (Throwable t) {
                    out = "ERR\t1\tError al finalizar escaneo: " + t.getMessage();
                }
                String finalOut = out;
                ScanManager mgr = plugin.scans();
                if (mgr != null) {
                    mgr.runOnMain(() -> mgr.renderNativeOutput(sender, finalOut));
                }
            });
        } catch (RuntimeException ignored) {}
    }

    private static String cleanTsv(String s) {
        return s == null ? "" : s.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
    }

    public void cancel() {
        this.cancelled = true;
        if (pending == null) this.done = true;
    }

    public boolean isDone() {
        return done;
    }

    int targetCount() {
        return targets.size();
    }

    int targetCenterX(int index) {
        return targets.get(index).centerX;
    }

    int targetCenterZ(int index) {
        return targets.get(index).centerZ;
    }

    public String progressText() {
        int pct = totalChunks == 0 ? 100 : (int) Math.min(100, scannedChunks * 100L / totalChunks);
        double secs = (System.nanoTime() - startNanos) / 1_000_000_000.0;
        String world = currentTarget != null && targets.size() > 1
                ? " · " + currentTarget.world.getName() : "";
        return "Escaneando " + mode.name().toLowerCase(Locale.ROOT)
                + ": " + scannedChunks + "/" + totalChunks + " chunks (" + pct + "%)"
                + world + " · " + String.format(Locale.ROOT, "%.1f", secs) + "s";
    }

    private record SnapshotJob(
            String world, int cx, int cz, int worldMinY, int minY, int maxY,
            double ox, double oy, double oz, ChunkSnapshot snap) {}

    private record Target(
            World world, Location origin, int centerX, int centerZ, int side,
            int totalChunks, int worldMinY, int minY, int maxY) {}
}
