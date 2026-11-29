package com.example.rustscan;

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

import java.util.List;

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
    void consoleReceivesPlainLegacyTextWithoutAdventureClickEvents() {
        CommandSender console = mock(CommandSender.class);
        World overworld = mock(World.class);

        ScanManager.sendClickableLocation(console, "§7Más cercano: §f0, -60, 0", overworld, 0, -60, 0);
        verify(console).sendMessage("§7Más cercano: §f0, -60, 0");
    }

    @Test
    void renderHeatmapBuildsColoredClickableCellsForPlayersAndAsciiForConsole() {
        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getKey()).thenReturn(NamespacedKey.minecraft("overworld"));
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

        // Consola recibe ASCII plano
        CommandSender console = mock(CommandSender.class);
        ScanManager.renderHeatmap(console, hmOutput);
        ArgumentCaptor<String> consoleMsgs = ArgumentCaptor.forClass(String.class);
        verify(console, times(3)).sendMessage(consoleMsgs.capture());
        List<String> lines = consoleMsgs.getAllValues();
        assertTrue(lines.get(0).contains("Heatmap §eworld"));
        assertEquals("Z  0 | █. |", lines.get(1));
        assertTrue(lines.get(2).contains("Leyenda:"));
    }
}
