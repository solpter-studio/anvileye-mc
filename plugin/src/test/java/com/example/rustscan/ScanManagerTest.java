package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.scheduler.BukkitScheduler;
import org.bukkit.scheduler.BukkitTask;
import org.junit.jupiter.api.Test;
import org.mockito.MockedStatic;

import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.logging.Logger;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.ArgumentMatchers.*;
import static org.mockito.Mockito.*;

class ScanManagerTest {

    private static World mockWorld(String name) {
        World w = mock(World.class);
        when(w.getName()).thenReturn(name);
        when(w.getMinHeight()).thenReturn(-64);
        when(w.getMaxHeight()).thenReturn(320);
        when(w.getSpawnLocation()).thenReturn(new Location(w, 0, 64, 0));
        return w;
    }

    @Test
    void startRejectsConcurrentScanAndStatusCancelWork() {
        RustScanPlugin plugin = mock(RustScanPlugin.class);
        when(plugin.getConfig()).thenReturn(new YamlConfiguration());
        when(plugin.getLogger()).thenReturn(mock(Logger.class));
        Config cfg = new Config(plugin);
        ExecutorService worker = mock(ExecutorService.class);
        NativeBridge.Backend api = mock(NativeBridge.Backend.class);
        when(api.getHistoryIds()).thenReturn("aa11\nbb22\n");

        ScanManager manager = new ScanManager(plugin, cfg, worker, api);
        CommandSender sender = mock(CommandSender.class);

        // Sin escaneo activo
        manager.status(sender);
        manager.cancel(sender);
        verify(sender).sendMessage("§b[RustScan] §7No hay ningún escaneo activo.");
        verify(sender).sendMessage("§7[RustScan] No hay ningún escaneo que cancelar.");
        assertEquals(List.of("aa11", "bb22"), manager.historyIds());

        ScanSession s1 = mock(ScanSession.class);
        when(s1.progressText()).thenReturn("Escaneando lag: 10/25 chunks (40%) · 0.5s");
        ScanSession s2 = mock(ScanSession.class);
        BukkitScheduler scheduler = mock(BukkitScheduler.class);
        BukkitTask task = mock(BukkitTask.class);
        when(scheduler.runTaskTimer(eq(plugin), any(Runnable.class), eq(1L), eq(1L))).thenReturn(task);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getScheduler).thenReturn(scheduler);

            assertTrue(manager.start(s1));
            assertFalse(manager.start(s2), "no debe permitir un segundo escaneo simultáneo");
            verify(s1).start();
            verify(s2, never()).start();

            manager.status(sender);
            verify(sender).sendMessage("§b[RustScan] §fEscaneando lag: 10/25 chunks (40%) · 0.5s");

            manager.cancel(sender);
            verify(s1).cancel();
            verify(sender).sendMessage("§e[RustScan] Cancelando el escaneo...");
        }
    }

    @Test
    void triggerWatchRespectsConfiguredWorldsMaxWorldsAndActiveScan() {
        RustScanPlugin plugin = mock(RustScanPlugin.class);
        YamlConfiguration yaml = new YamlConfiguration();
        yaml.set("scan.max-worlds", 2);
        yaml.set("watch.radius", 1);
        yaml.set("watch.worlds", List.of("world", "world_nether", "world_the_end"));
        when(plugin.getConfig()).thenReturn(yaml);
        when(plugin.getLogger()).thenReturn(mock(Logger.class));

        Config cfg = new Config(plugin);
        ExecutorService worker = mock(ExecutorService.class);
        NativeBridge.Backend api = mock(NativeBridge.Backend.class);
        when(api.beginScan(any(), any(), any(), anyInt(), anyInt())).thenReturn("watch001");

        ScanManager manager = new ScanManager(plugin, cfg, worker, api);
        CommandSender initiator = mock(CommandSender.class);
        World w1 = mockWorld("world");
        World w2 = mockWorld("world_nether");
        World w3 = mockWorld("world_the_end");
        BukkitScheduler scheduler = mock(BukkitScheduler.class);
        when(scheduler.runTaskTimer(eq(plugin), any(Runnable.class), eq(1L), eq(1L)))
                .thenReturn(mock(BukkitTask.class));

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getScheduler).thenReturn(scheduler);
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(w1);
            bukkit.when(() -> Bukkit.getWorld("world_nether")).thenReturn(w2);
            bukkit.when(() -> Bukkit.getWorld("world_the_end")).thenReturn(w3);

            // Primera llamada manual arranca watch limitado a max-worlds=2 (world,world_nether)
            manager.triggerWatch(initiator, true);
            verify(api).beginScan("lag", "lag", "world,world_nether", 1, 18);
            verify(initiator).sendMessage("§b[RustScan] §7Ejecutando comprobación watch (2 mundo(s), radio 1)...");

            // Mientras hay escaneo activo: automático omite en silencio, manual avisa al usuario
            CommandSender autoSender = mock(CommandSender.class);
            manager.triggerWatch(autoSender, false);
            verifyNoInteractions(autoSender);

            manager.triggerWatch(initiator, true);
            verify(initiator).sendMessage(
                    "§c[RustScan] Ya hay un escaneo activo; no se puede ejecutar watch ahora.");
        }
    }
}
