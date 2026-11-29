package com.example.rustscan;

import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.entity.Player;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

import java.util.List;
import java.util.concurrent.ExecutorService;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class ScanSessionTest {

    private RustScanPlugin plugin;
    private Config config;
    private ExecutorService worker;

    @BeforeEach
    void setup() {
        plugin = mock(RustScanPlugin.class);
        when(plugin.getConfig()).thenReturn(new YamlConfiguration());
        config = new Config(plugin);
        worker = mock(ExecutorService.class);
    }

    private static World mockWorld(String name, int minY, int maxY, double spawnX, double spawnY, double spawnZ) {
        World world = mock(World.class);
        when(world.getName()).thenReturn(name);
        when(world.getMinHeight()).thenReturn(minY);
        when(world.getMaxHeight()).thenReturn(maxY);
        when(world.getSpawnLocation()).thenReturn(new Location(world, spawnX, spawnY, spawnZ));
        return world;
    }

    @Test
    void invalidYRangeMarksDoneAndReportsErrorOnStart() {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        // Rango Y completamente por encima de maxHeight (320) -> minY=400 > maxY=319
        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.LAG,
                List.of(), null, 2, 400, 500, null, null, false, worker, false, false);

        assertTrue(session.isDone(), "una sesión sin targets válidos debe quedar done=true");
        assertEquals(0, session.targetCount());

        session.start();
        verify(sender).sendMessage("§c[RustScan] No hay mundos con un rango Y válido.");
        verifyNoInteractions(worker);
    }

    @Test
    void cancelMarksDoneWhenNoPendingTask() {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, worker, false, false);

        assertFalse(session.isDone());
        session.cancel();
        assertTrue(session.isDone());
    }

    @Test
    void progressTextFormatsModeChunkCountAndPercentage() {
        World world = mockWorld("world", -64, 320, 0, 64, 0);
        CommandSender sender = mock(CommandSender.class);

        // Radio 2 -> lado 5 -> 5x5 = 25 chunks
        ScanSession session = new ScanSession(
                plugin, config, sender, List.of(world), ScanSession.Mode.ENTITIES,
                List.of(), null, 2, null, null, null, null, false, worker, false, false);

        String progress = session.progressText();
        assertTrue(progress.startsWith("Escaneando entities: 0/25 chunks (0%) · "), progress);
        assertTrue(progress.endsWith("s"), progress);
    }

    @Test
    void originUsesPlayerLocationInSameWorldAndSpawnForConsoleOrOtherWorld() {
        World overworld = mockWorld("world", -64, 320, -32.0, 70.0, 48.0);
        World nether = mockWorld("world_nether", 0, 128, 16.0, 80.0, -16.0);

        Player playerInOverworld = mock(Player.class);
        when(playerInOverworld.getWorld()).thenReturn(overworld);
        when(playerInOverworld.getLocation()).thenReturn(new Location(overworld, 35.0, 64.0, -17.0));

        // 1. Player en el mismo mundo -> floorDiv(35, 16)=2, floorDiv(-17, 16)=-2
        ScanSession sameWorld = new ScanSession(
                plugin, config, playerInOverworld, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, worker, false, false);
        assertEquals(2, sameWorld.targetCenterX(0));
        assertEquals(-2, sameWorld.targetCenterZ(0));

        // 2. Player en distinto mundo -> usa spawn del mundo objetivo (nether: 16, -16 -> chunk 1, -1)
        ScanSession otherWorld = new ScanSession(
                plugin, config, playerInOverworld, List.of(nether), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, worker, false, false);
        assertEquals(1, otherWorld.targetCenterX(0));
        assertEquals(-1, otherWorld.targetCenterZ(0));

        // 3. Consola -> usa spawn de overworld (-32, 48 -> chunk -2, 3)
        CommandSender console = mock(CommandSender.class);
        ScanSession consoleSession = new ScanSession(
                plugin, config, console, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, null, null, false, worker, false, false);
        assertEquals(-2, consoleSession.targetCenterX(0));
        assertEquals(3, consoleSession.targetCenterZ(0));

        // 4. Coordenadas explícitas --at -1,16 -> chunk (-1, 1)
        ScanSession explicitAt = new ScanSession(
                plugin, config, playerInOverworld, List.of(overworld), ScanSession.Mode.LAG,
                List.of(), null, 1, null, null, -1, 16, false, worker, false, false);
        assertEquals(-1, explicitAt.targetCenterX(0));
        assertEquals(1, explicitAt.targetCenterZ(0));
    }
}
