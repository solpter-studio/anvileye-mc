package com.agustin.rustscan;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.TextComponent;
import net.kyori.adventure.text.event.ClickEvent;
import net.kyori.adventure.text.format.NamedTextColor;
import org.bukkit.Bukkit;
import org.bukkit.NamespacedKey;
import org.bukkit.World;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;
import org.mockito.MockedStatic;

import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class ScanManagerRenderTest {

    @Test
    void clickableLocationUsesDirectTpInSameWorldAndExecuteInCrossWorld() {
        World overworld = mock(World.class);
        when(overworld.getName()).thenReturn("world");
        when(overworld.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));

        World nether = mock(World.class);
        when(nether.getName()).thenReturn("world_nether");
        when(nether.getKey()).thenReturn(NamespacedKey.minecraft("the_nether"));

        Player player = mock(Player.class);
        when(player.getWorld()).thenReturn(overworld);

        ScanManager.sendClickableLocation(player, "§7Más cercano: §f0, -60, 0", overworld, 0, -60, 0);
        ScanManager.sendClickableLocation(player, "§7Nether: §f0, 80, 0", nether, 0, 80, 0);

        ArgumentCaptor<Component> cap = ArgumentCaptor.forClass(Component.class);
        verify(player, times(2)).sendMessage(cap.capture());

        Component same = cap.getAllValues().get(0);
        assertNotNull(same.clickEvent());
        assertEquals(ClickEvent.Action.RUN_COMMAND, same.clickEvent().action());
        assertEquals("/tp 0 -60 0", same.clickEvent().value());
        assertNotNull(same.hoverEvent());

        Component cross = cap.getAllValues().get(1);
        assertNotNull(cross.clickEvent());
        assertEquals("/execute in minecraft:the_nether run tp @s 0 80 0", cross.clickEvent().value());
    }

    @Test
    void renderHeatmapBuildsColoredClickableCellsForPlayersAndAsciiForConsole() {
        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
        when(world.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(world.getHighestBlockYAt(anyInt(), anyInt())).thenReturn(63);

        Player player = mock(Player.class);
        when(player.getWorld()).thenReturn(world);

        String hmOutput = "OK\n"
                + "HEADER\tworld\t0\t1\t0\t0\t30.00\t0\t0\tabcd1234\tlag\n"
                + "ROW\t0\t█.\t4,0\n"
                + "CELL\t0\t0\t4\t30.00\t25\t2\n";

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);

            ScanManager.renderHeatmap(player, hmOutput);

            ArgumentCaptor<Component> compCap = ArgumentCaptor.forClass(Component.class);
            verify(player, times(1)).sendMessage(compCap.capture());
            Component row = compCap.getValue();
            assertEquals(2, row.children().size(), "debe tener 2 celdas para X 0..1");

            TextComponent hot = (TextComponent) row.children().get(0);
            assertEquals("■", hot.content());
            assertEquals(NamedTextColor.RED, hot.color());
            assertNotNull(hot.clickEvent());
            assertEquals("/tp 8 64 8", hot.clickEvent().value());
            assertNotNull(hot.hoverEvent());

            TextComponent empty = (TextComponent) row.children().get(1);
            assertEquals(".", empty.content());
            assertEquals(NamedTextColor.DARK_GRAY, empty.color());
            assertNotNull(empty.clickEvent());
            assertEquals("/tp 24 64 8", empty.clickEvent().value());
        }

        CommandSender console = mock(CommandSender.class);
        ScanManager.renderHeatmap(console, hmOutput);
        ArgumentCaptor<String> consoleMsgs = ArgumentCaptor.forClass(String.class);
        verify(console, times(3)).sendMessage(consoleMsgs.capture());
        List<String> lines = consoleMsgs.getAllValues();
        assertTrue(lines.get(0).contains("Heatmap §eworld"));
        assertEquals("Z  0 | █. |", lines.get(1));
        assertTrue(lines.get(2).contains("Leyenda:"));
    }

    @Test
    void heatmapCellCoversAllSixLevelsTooltipsAndNullWorld() {
        World overworld = mock(World.class);
        when(overworld.getName()).thenReturn("world");
        when(overworld.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
        when(overworld.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(overworld.getHighestBlockYAt(8, 8)).thenReturn(70);

        World nether = mock(World.class);
        when(nether.getName()).thenReturn("world_nether");
        when(nether.getKey()).thenReturn(NamespacedKey.minecraft("the_nether"));
        when(nether.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(nether.getHighestBlockYAt(8, 8)).thenReturn(90);

        Player player = mock(Player.class);
        when(player.getWorld()).thenReturn(overworld);

        TextComponent hole = (TextComponent) ScanManager.heatmapCell(player, overworld, "world", 0, 0, -1, null);
        assertEquals(" ", hole.content());
        assertEquals(NamedTextColor.DARK_GRAY, hole.color());
        assertNull(hole.clickEvent());
        assertNull(hole.hoverEvent());

        TextComponent lvl0 = (TextComponent) ScanManager.heatmapCell(player, overworld, "world", 0, 0, 0, null);
        assertEquals(".", lvl0.content());
        assertEquals(NamedTextColor.DARK_GRAY, lvl0.color());
        assertEquals("/tp 8 71 8", lvl0.clickEvent().value());
        TextComponent hover0 = (TextComponent) lvl0.hoverEvent().value();
        assertTrue(hover0.content().contains("sin actividad (click TP)"), hover0.content());

        TextComponent lvl1 = (TextComponent) ScanManager.heatmapCell(player, overworld, "world", 0, 0, 1, null);
        TextComponent lvl2 = (TextComponent) ScanManager.heatmapCell(player, overworld, "world", 0, 0, 2, null);
        TextComponent lvl3 = (TextComponent) ScanManager.heatmapCell(player, overworld, "world", 0, 0, 3, null);
        String[] info = new String[]{"CELL", "0", "0", "4", "42.50", "18", "4"};
        TextComponent lvl4Cross = (TextComponent) ScanManager.heatmapCell(player, nether, "world_nether", 0, 0, 4, info);

        assertEquals(NamedTextColor.GREEN, lvl1.color());
        assertEquals(NamedTextColor.YELLOW, lvl2.color());
        assertEquals(NamedTextColor.GOLD, lvl3.color());
        assertEquals(NamedTextColor.RED, lvl4Cross.color());
        assertEquals("■", lvl4Cross.content());
        assertEquals("/execute in minecraft:the_nether run tp @s 8 91 8", lvl4Cross.clickEvent().value());
        TextComponent hover4 = (TextComponent) lvl4Cross.hoverEvent().value();
        assertTrue(hover4.content().contains("valor 42.50 (ent 18, tiles 4)"), hover4.content());

        TextComponent nullWorld = (TextComponent) ScanManager.heatmapCell(player, null, "unloaded", 0, 0, 3, info);
        assertEquals("■", nullWorld.content());
        assertEquals(NamedTextColor.GOLD, nullWorld.color());
        assertNull(nullWorld.clickEvent());
        assertNull(nullWorld.hoverEvent());
    }

    @Test
    void renderHeatmapHandlesNullEmptyErrAndMissingHeader() {
        CommandSender sender = mock(CommandSender.class);

        ScanManager.renderHeatmap(sender, null);
        ScanManager.renderHeatmap(sender, "");
        ScanManager.renderHeatmap(sender, "ERR\t1\tsin chunks");
        verify(sender, times(2)).sendMessage("§c[RustScan] Error en heatmap: §fsin respuesta");
        verify(sender).sendMessage("§c[RustScan] Error en heatmap: §fsin chunks");

        CommandSender silent = mock(CommandSender.class);
        ScanManager.renderHeatmap(silent, "OK\nROW\t0\t.\t0\n");
        verifyNoInteractions(silent);
    }

    @Test
    void sendClickableChunkCalculatesCenterForPlayerAndSendsPlainTextToConsole() {
        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
        when(world.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(world.getHighestBlockYAt(-24, 56)).thenReturn(70);

        Player player = mock(Player.class);
        when(player.getWorld()).thenReturn(world);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);
            // chunk (-2, 3) -> centro bx = -2*16+8 = -24, bz = 3*16+8 = 56, by = 70+1 = 71
            ScanManager.sendClickableChunk(player, "§71. §f[-2,3] §e15.0", "world", -2, 3);
        }

        ArgumentCaptor<Component> cap = ArgumentCaptor.forClass(Component.class);
        verify(player).sendMessage(cap.capture());
        assertEquals("/tp -24 71 56", cap.getValue().clickEvent().value());

        CommandSender console = mock(CommandSender.class);
        ScanManager.sendClickableChunk(console, "§71. §f[-2,3] §e15.0", "world", -2, 3);
        verify(console).sendMessage("§71. §f[-2,3] §e15.0");
    }

    @Test
    void renderNativeOutputHandlesAllProtocolDirectivesAndIgnoresBlankOrOk() {
        RustScanPlugin plugin = mock(RustScanPlugin.class);
        Logger logger = mock(Logger.class);
        when(plugin.getLogger()).thenReturn(logger);

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
        when(world.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(world.getHighestBlockYAt(8, 8)).thenReturn(63);

        Player player = mock(Player.class);
        when(player.getWorld()).thenReturn(world);

        List<String> webhooks = new ArrayList<>();
        String nativeOut = ""
                + "OK\n"
                + "\n"
                + "LINE\t§aResumen listo\n"
                + "ERR\t1\tfallo controlado\n"
                + "INFO\tServidor iniciado\n"
                + "WARN\tPuerto ocupado\n"
                + "CLICK_LOC\tworld\t10\t65\t-5\t§7Bloque cercano\n"
                + "CLICK_CHUNK\tworld\t0\t0\t§7Chunk caliente\n"
                + "HTTPS_WEBHOOK\thttps://hooks.example.test/abc\t{\"ok\":true}\n"
                + "UNKNOWN\tignorado\n";

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);
            ScanManager.renderNativeOutput(plugin, player, nativeOut,
                    (url, json) -> webhooks.add(url + "|" + json));
        }

        verify(player).sendMessage("§aResumen listo");
        verify(player).sendMessage("§c[RustScan] fallo controlado");
        verify(logger).info("Servidor iniciado");
        verify(logger).warning("Puerto ocupado");

        ArgumentCaptor<Component> clicks = ArgumentCaptor.forClass(Component.class);
        verify(player, times(2)).sendMessage(clicks.capture());
        assertEquals("/tp 10 65 -5", clicks.getAllValues().get(0).clickEvent().value());
        assertEquals("/tp 8 64 8", clicks.getAllValues().get(1).clickEvent().value());
        assertEquals(List.of("https://hooks.example.test/abc|{\"ok\":true}"), webhooks);
    }

    @Test
    void renderNativeOutputAlertLogsWarningAndNotifiesOnlyPermittedPlayers() {
        RustScanPlugin plugin = mock(RustScanPlugin.class);
        Logger logger = mock(Logger.class);
        when(plugin.getLogger()).thenReturn(logger);

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
        when(world.isChunkLoaded(anyInt(), anyInt())).thenReturn(true);
        when(world.getHighestBlockYAt(24, -8)).thenReturn(68);

        Player admin = mock(Player.class);
        when(admin.hasPermission("rustscan.alerts")).thenReturn(true);
        when(admin.getWorld()).thenReturn(world);

        Player regular = mock(Player.class);
        when(regular.hasPermission("rustscan.alerts")).thenReturn(false);
        when(regular.getWorld()).thenReturn(world);

        CommandSender console = mock(CommandSender.class);
        String alertOut = "OK\n"
                + "ALERT\tworld\t1\t-1\t[RustScan ALERTA] Pico de lag +12.0\n"
                + "ALERT\t\t0\t0\t[RustScan ALERTA] Alerta global\n";

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);
            bukkit.when(Bukkit::getOnlinePlayers).thenAnswer(inv -> List.of(admin, regular));

            ScanManager.renderNativeOutput(plugin, console, alertOut, null);
        }

        verify(logger).warning("[RustScan ALERTA] Pico de lag +12.0");
        verify(logger).warning("[RustScan ALERTA] Alerta global");

        ArgumentCaptor<Component> cap = ArgumentCaptor.forClass(Component.class);
        verify(admin).sendMessage(cap.capture());
        assertEquals("/tp 24 69 -8", cap.getValue().clickEvent().value());
        verify(admin).sendMessage("§c[RustScan ALERTA] Alerta global");

        verify(regular, never()).sendMessage(any(Component.class));
        verify(regular, never()).sendMessage(anyString());
        verifyNoInteractions(console);
    }
}
