package com.example.rustscan;

import org.bukkit.Chunk;
import org.bukkit.ChunkSnapshot;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.Server;
import org.bukkit.World;
import org.bukkit.block.BlockState;
import org.bukkit.block.data.BlockData;
import org.bukkit.command.CommandSender;
import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.entity.Entity;
import org.bukkit.entity.EntityType;
import org.bukkit.entity.Player;
import org.bukkit.scheduler.BukkitScheduler;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;

import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.logging.Logger;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.ArgumentMatchers.*;
import static org.mockito.Mockito.*;

class ScanSessionTest {

    private RustScanPlugin plugin;
    private Config config;
    private ExecutorService syncWorker;
    private NativeBridge.Backend nativeApi;

    @BeforeEach
    void setup() {
        plugin = mock(RustScanPlugin.class);
        when(plugin.getConfig()).thenReturn(new YamlConfiguration());
        when(plugin.getLogger()).thenReturn(mock(Logger.class));
        Server server = mock(Server.class);
        BukkitScheduler scheduler = mock(BukkitScheduler.class);
        when(plugin.getServer()).thenReturn(server);
        when(server.getScheduler()).thenReturn(scheduler);
        when(scheduler.runTask(eq(plugin), any(Runnable.class))).thenAnswer(inv -> {
            ((Runnable) inv.getArgument(1)).run();
            return null;
        });
        ScanManager mgr = mock(ScanManager.class);
        doAnswer(inv -> {
            ((Runnable) inv.getArgument(0)).run();
            return null;
        }).when(mgr).runOnMain(any(Runnable.class));
        when(plugin.scans()).thenReturn(mgr);

        config = new Config(plugin);
        syncWorker = Executors.newSingleThreadExecutor();
        nativeApi = mock(NativeBridge.Backend.class);
        when(nativeApi.beginScan(any(), any(), any(), anyInt(), anyInt())).thenReturn("test0001");
        when(nativeApi.recordEmptyChunks(any(), any())).thenReturn("OK\t1");
        when(nativeApi.feedBlockSection(any(), any(), anyInt(), anyInt(), any(), any(),
                anyInt(), anyInt(), anyDouble(), anyDouble(), anyDouble(), anyBoolean(), anyLong()))
                .thenReturn("OK");
        when(nativeApi.feedTiles(any(), any())).thenReturn("OK\t1");
        when(nativeApi.feedStats(any(), any())).thenReturn("OK\t1");
        when(nativeApi.finishScan(any(), anyLong(), anyInt(), anyInt(), anyBoolean(),
                anyBoolean(), anyBoolean(), anyBoolean())).thenReturn("OK\n");
    }

    private static World mockWorld(String name, int minY, int maxY, double spawnX, double spawnY, double spawnZ) {
        World world = mock(World.class);
        when(world.getName()).thenReturn(name);
        when(world.getMinHeight()).thenReturn(minY);
        when(world.getMaxHeight()).thenReturn(maxY);
        when(world.getSpawnLocation()).thenReturn(new Location(world, spawnX, spawnY, spawnZ));
        return world;
    }

    @org.junit.jupiter.api.AfterEach
    void teardown() {
        if (syncWorker != null) syncWorker.shutdownNow();
    }

    private static void driveToCompletion(ScanSession session) throws Exception {
        for (int i = 0; i < 600 && !session.isDone(); i++) {
            session.tick();
            Thread.sleep(5);
        }
        assertTrue(session.isDone(), "la sesión debió finalizar");
    }

    @Test
    void invalidYRangeMarksDoneAndReportsErrorOnStart() {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.LAG,
                List.of(), null, 2, 400, 500, null, null, false, syncWorker, false, false,
                nativeApi, m -> mock(BlockData.class));

        assertTrue(session.isDone());
        assertEquals(0, session.targetCount());

        session.start();
        verify(sender).sendMessage("§c[RustScan] No hay mundos con un rango Y válido.");
        verifyNoInteractions(nativeApi);
        syncWorker.shutdownNow();
    }

    @Test
    void progressTextFormatsModeChunkCountAndPercentage() {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.ENTITIES,
                List.of(), null, 2, null, null, null, null, false, syncWorker, false, false,
                nativeApi, m -> mock(BlockData.class));

        String progress = session.progressText();
        assertTrue(progress.startsWith("Escaneando entities: 0/25 chunks (0%) · "), progress);
        assertTrue(progress.endsWith("s"), progress);
        syncWorker.shutdownNow();
    }

    @Test
    void originUsesPlayerLocationInSameWorldAndSpawnForConsoleOrOtherWorld() {
        World overworld = mockWorld("world", -64, 320, -32.0, 70.0, 48.0);
        World nether = mockWorld("world_nether", 0, 128, 16.0, 80.0, -16.0);

        Player playerInOverworld = mock(Player.class);
        when(playerInOverworld.getWorld()).thenReturn(overworld);
        when(playerInOverworld.getLocation()).thenReturn(new Location(overworld, 35.0, 64.0, -17.0));

        ScanSession sameWorld = new ScanSession(
                plugin, config, playerInOverworld, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, syncWorker, false, false);
        assertEquals(2, sameWorld.targetCenterX(0));
        assertEquals(-2, sameWorld.targetCenterZ(0));

        ScanSession otherWorld = new ScanSession(
                plugin, config, playerInOverworld, List.of(nether), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, syncWorker, false, false);
        assertEquals(1, otherWorld.targetCenterX(0));
        assertEquals(-1, otherWorld.targetCenterZ(0));

        CommandSender console = mock(CommandSender.class);
        ScanSession consoleSession = new ScanSession(
                plugin, config, console, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, syncWorker, false, false);
        assertEquals(-2, consoleSession.targetCenterX(0));
        assertEquals(3, consoleSession.targetCenterZ(0));

        ScanSession explicitAt = new ScanSession(
                plugin, config, playerInOverworld, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, -1, 16, false, syncWorker, false, false);
        assertEquals(-1, explicitAt.targetCenterX(0));
        assertEquals(1, explicitAt.targetCenterZ(0));
        syncWorker.shutdownNow();
    }

    @Test
    void tickBlocksPalettePrefilterSkipsEmptyChunksAndUnpacksNonEmptySections() throws Exception {
        World world = mockWorld("world", 0, 64, 0, 16, 0);
        CommandSender sender = mock(CommandSender.class);

        // Radio 1 -> 9 chunks en -1..1 x -1..1:
        // (-1,-1): cargado, palette NO contiene -> recordEmptyChunks (sin snapshot!)
        // (0,0): cargado, palette SÍ contiene -> 2 secciones (sy=0 vacía, sy=1 con DIAMOND_BLOCK)
        // resto (7 chunks): no cargados -> skippedChunks == 7
        Chunk emptyPaletteChunk = mock(Chunk.class);
        when(emptyPaletteChunk.contains(any(BlockData.class))).thenReturn(false);

        Chunk hotChunk = mock(Chunk.class);
        when(hotChunk.contains(any(BlockData.class))).thenReturn(true);
        ChunkSnapshot snap = mock(ChunkSnapshot.class);
        when(snap.isSectionEmpty(0)).thenReturn(true);
        when(snap.isSectionEmpty(1)).thenReturn(false);
        when(snap.getBlockType(anyInt(), anyInt(), anyInt())).thenReturn(Material.AIR);
        when(snap.getBlockType(3, 16, 4)).thenReturn(Material.DIAMOND_BLOCK);
        when(hotChunk.getChunkSnapshot(false, false, false)).thenReturn(snap);

        when(world.isChunkLoaded(anyInt(), anyInt())).thenReturn(false);
        when(world.isChunkLoaded(-1, -1)).thenReturn(true);
        when(world.isChunkLoaded(0, 0)).thenReturn(true);
        when(world.getChunkAt(-1, -1)).thenReturn(emptyPaletteChunk);
        when(world.getChunkAt(0, 0)).thenReturn(hotChunk);

        BlockData diamondBd = mock(BlockData.class);
        when(diamondBd.getAsString()).thenReturn("minecraft:diamond_block");

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.BLOCKS,
                List.of(Material.DIAMOND_BLOCK), null, 1, 0, 31, null, null,
                false, syncWorker, false, false, nativeApi, m -> diamondBd);

        session.start();
        driveToCompletion(session);
        session.finish();
        syncWorker.shutdown();
        syncWorker.awaitTermination(2, java.util.concurrent.TimeUnit.SECONDS);

        // Verifica que el chunk rechazado por palette nunca tomó ChunkSnapshot
        verify(emptyPaletteChunk, never()).getChunkSnapshot(anyBoolean(), anyBoolean(), anyBoolean());
        verify(nativeApi).recordEmptyChunks("test0001", "world\t-1\t-1\n");

        // Verifica que solo la sección sy=1 (minY=16, height=16) se desempaquetó y envió a Rust
        ArgumentCaptor<int[]> idsCap = ArgumentCaptor.forClass(int[].class);
        verify(nativeApi).feedBlockSection(
                eq("test0001"), eq("world"), eq(0), eq(0), idsCap.capture(),
                eq(new int[]{Material.DIAMOND_BLOCK.ordinal()}),
                eq(16), eq(16), anyDouble(), anyDouble(), anyDouble(), eq(false), eq(0L));
        int[] unpacked = idsCap.getValue();
        assertEquals(4096, unpacked.length);
        assertEquals(Material.DIAMOND_BLOCK.ordinal(), unpacked[4 * 16 + 3]); // y=16(ly=0), z=4, x=3

        // Verifica cierre del chunk reportando 1 sección vacía omitida (sy=0)
        verify(nativeApi).feedBlockSection(
                eq("test0001"), eq("world"), eq(0), eq(0), eq(new int[0]),
                any(), eq(0), eq(0), anyDouble(), anyDouble(), anyDouble(), eq(true), eq(1L));

        // Verifica skippedChunks=7 y paletteSkipped=1 en finishScan
        verify(nativeApi).finishScan(
                eq("test0001"), anyLong(), eq(7), eq(1), eq(false), eq(false), eq(false), eq(false));
    }

    @Test
    void tickTilesFiltersByMaterialAndYRangeUsingNoSnapshotApi() throws Exception {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        BlockState hopperInRange = mock(BlockState.class);
        when(hopperInRange.getType()).thenReturn(Material.HOPPER);
        when(hopperInRange.getX()).thenReturn(5);
        when(hopperInRange.getY()).thenReturn(60);
        when(hopperInRange.getZ()).thenReturn(7);

        BlockState hopperOutOfY = mock(BlockState.class);
        when(hopperOutOfY.getType()).thenReturn(Material.HOPPER);
        when(hopperOutOfY.getY()).thenReturn(120); // fuera de 50..80

        BlockState chestOtherMat = mock(BlockState.class);
        when(chestOtherMat.getType()).thenReturn(Material.CHEST);

        Chunk chunk = mock(Chunk.class);
        when(chunk.getTileEntities(false)).thenReturn(new BlockState[]{hopperInRange, hopperOutOfY, chestOtherMat});
        when(world.isChunkLoaded(0, 0)).thenReturn(true);
        when(world.getChunkAt(0, 0)).thenReturn(chunk);

        BlockData hopperBd = mock(BlockData.class);
        when(hopperBd.getAsString()).thenReturn("minecraft:hopper[enabled=true,facing=down]");

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.BLOCKS,
                List.of(Material.HOPPER), null, 0, 50, 80, null, null,
                false, syncWorker, false, false, nativeApi, m -> hopperBd);

        session.start();
        driveToCompletion(session);
        syncWorker.shutdown();
        syncWorker.awaitTermination(2, java.util.concurrent.TimeUnit.SECONDS);

        // Debe usar getTileEntities(false) y NUNCA getChunkSnapshot() ni getTileEntities()
        verify(chunk).getTileEntities(false);
        verify(chunk, never()).getTileEntities();
        verify(chunk, never()).getChunkSnapshot(anyBoolean(), anyBoolean(), anyBoolean());

        ArgumentCaptor<String> tsvCap = ArgumentCaptor.forClass(String.class);
        verify(nativeApi).feedTiles(eq("test0001"), tsvCap.capture());
        String tsv = tsvCap.getValue();
        assertTrue(tsv.contains("CHUNK\tworld\t0\t0\t"), tsv);
        assertTrue(tsv.contains("TILE\t5\t60\t7\n"), tsv);
        assertFalse(tsv.contains("120"), "tile fuera de rango Y no debió enviarse: " + tsv);
    }

    @Test
    void tickStatsFiltersEntitiesAndCollectsTileEntities() throws Exception {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        Entity z1 = mock(Entity.class);
        when(z1.getType()).thenReturn(EntityType.ZOMBIE);
        Entity z2 = mock(Entity.class);
        when(z2.getType()).thenReturn(EntityType.ZOMBIE);
        Entity cow = mock(Entity.class);
        when(cow.getType()).thenReturn(EntityType.COW);

        BlockState hopper = mock(BlockState.class);
        when(hopper.getType()).thenReturn(Material.HOPPER);

        Chunk chunk = mock(Chunk.class);
        when(chunk.getEntities()).thenReturn(new Entity[]{z1, z2, cow});
        when(chunk.getTileEntities(false)).thenReturn(new BlockState[]{hopper});
        when(world.isChunkLoaded(0, 0)).thenReturn(true);
        when(world.getChunkAt(0, 0)).thenReturn(chunk);

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.ENTITIES,
                List.of(), EntityType.ZOMBIE, 0, null, null, null, null,
                false, syncWorker, false, false, nativeApi, m -> mock(BlockData.class));

        session.start();
        driveToCompletion(session);
        syncWorker.shutdown();
        syncWorker.awaitTermination(2, java.util.concurrent.TimeUnit.SECONDS);

        ArgumentCaptor<String> tsvCap = ArgumentCaptor.forClass(String.class);
        verify(nativeApi).feedStats(eq("test0001"), tsvCap.capture());
        String tsv = tsvCap.getValue();
        assertTrue(tsv.contains("CHUNK\tworld\t0\t0\t2\t1\n"), tsv);
        assertTrue(tsv.contains("ENTITY\tworld\t0\t0\tZOMBIE\t2\n"), tsv);
        assertFalse(tsv.contains("COW"), "COW debió filtrarse por entityFilter=ZOMBIE: " + tsv);
        assertTrue(tsv.contains("TILE\tworld\t0\t0\tHOPPER\t1\n"), tsv);
    }

    @Test
    void applyPendingHandlesNativeErrorAndWorkerException() throws Exception {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        Chunk chunk = mock(Chunk.class);
        when(chunk.getEntities()).thenReturn(new Entity[0]);
        when(chunk.getTileEntities(false)).thenReturn(new BlockState[0]);
        when(world.isChunkLoaded(0, 0)).thenReturn(true);
        when(world.getChunkAt(0, 0)).thenReturn(chunk);

        // 1. Respuesta nativa ERR
        CommandSender sender1 = mock(CommandSender.class);
        when(nativeApi.feedStats(any(), any())).thenReturn("ERR\t1\tfallo nativo simulado");
        ScanSession s1 = new ScanSession(
                plugin, config, sender1, List.of(world), ScanSession.Mode.LAG,
                List.of(), null, 0, null, null, null, null,
                false, syncWorker, false, false, nativeApi, m -> mock(BlockData.class));
        s1.start();
        driveToCompletion(s1);
        s1.finish();
        verify(sender1).sendMessage("§c[RustScan] Error: §fNúcleo Rust: ERR\t1\tfallo nativo simulado");

        // 2. Excepción lanzada en el worker
        CommandSender sender2 = mock(CommandSender.class);
        when(nativeApi.feedStats(any(), any())).thenThrow(new IllegalStateException("crash worker"));
        ScanSession s2 = new ScanSession(
                plugin, config, sender2, List.of(world), ScanSession.Mode.LAG,
                List.of(), null, 0, null, null, null, null,
                false, syncWorker, false, false, nativeApi, m -> mock(BlockData.class));
        s2.start();
        driveToCompletion(s2);
        s2.finish();
        verify(sender2).sendMessage("§c[RustScan] Error: §fIllegalStateException: crash worker");
        syncWorker.shutdownNow();
    }
}
