package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;
import org.mockito.MockedStatic;

import java.util.List;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class ScanCommandTest {

    private RustScanPlugin plugin;
    private ScanManager manager;
    private ScanCommand command;
    private Command bukkitCmd;

    @BeforeEach
    void setup() {
        plugin = mock(RustScanPlugin.class);
        manager = mock(ScanManager.class);
        when(plugin.scans()).thenReturn(manager);
        command = new ScanCommand(plugin);
        bukkitCmd = mock(Command.class);
    }

    @Test
    void enforcesPermissionsForEverySubcommand() {
        CommandSender noUse = mock(CommandSender.class);
        when(noUse.hasPermission("rustscan.use")).thenReturn(false);
        command.onCommand(noUse, bukkitCmd, "rscan", new String[]{"status"});
        verify(noUse).sendMessage("§cNo tienes permiso para usar RustScan.");
        verifyNoInteractions(manager);

        CommandSender basicOnly = mock(CommandSender.class);
        when(basicOnly.hasPermission("rustscan.use")).thenReturn(true);
        when(basicOnly.hasPermission("rustscan.scan")).thenReturn(false);
        when(basicOnly.hasPermission("rustscan.cancel")).thenReturn(false);
        when(basicOnly.hasPermission("rustscan.export")).thenReturn(false);
        when(basicOnly.hasPermission("rustscan.admin")).thenReturn(false);

        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"lag"});
        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"cancel"});
        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"export", "json"});
        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"watch", "status"});
        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"metrics"});
        command.onCommand(basicOnly, bukkitCmd, "rscan", new String[]{"reload"});

        verify(basicOnly).sendMessage("§cNo tienes permiso: rustscan.scan");
        verify(basicOnly).sendMessage("§cNo tienes permiso: rustscan.cancel");
        verify(basicOnly).sendMessage("§cNo tienes permiso: rustscan.export");
        verify(basicOnly, times(3)).sendMessage("§cNo tienes permiso: rustscan.admin");
        verifyNoInteractions(manager);
    }

    @Test
    void rejectsMalformedFlagsAndArguments() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--unknown"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--world", "world", "--all-worlds"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--y", "notarange"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--at", "onlyx"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--at", "abc,10"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"export", "xml"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"history", "abc"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch", "bogus"});

        ArgumentCaptor<String> msgs = ArgumentCaptor.forClass(String.class);
        verify(op, atLeast(8)).sendMessage(msgs.capture());
        List<String> all = msgs.getAllValues();
        assertTrue(all.stream().anyMatch(m -> m.contains("Flag desconocida: --unknown")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Usa --world o --all-worlds")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Formato de --y inválido")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Formato de --at inválido")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Número inválido")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Formato inválido. Usa json o csv.")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Límite inválido")), all.toString());
        assertTrue(all.stream().anyMatch(m -> m.contains("Uso: /rscan watch")), all.toString());
    }

    @Test
    void tabCompleteCoversSubcommandsHistoryWorldsAndFlags() {
        CommandSender op = mock(CommandSender.class);
        when(manager.historyIds()).thenReturn(List.of("aa112233", "bb445566"));

        List<String> root = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"h"});
        assertEquals(List.of("heatmap", "help", "history"), root);

        List<String> diffArg1 = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"diff", "aa"});
        assertEquals(List.of("aa112233"), diffArg1);

        List<String> diffArg2 = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"diff", "aa112233", "bb"});
        assertEquals(List.of("bb445566"), diffArg2);

        List<String> clusters = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"clusters", ""});
        assertEquals(List.of("aa112233", "bb445566"), clusters);

        List<String> watch = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"watch", "o"});
        assertEquals(List.of("off", "on"), watch);

        List<String> flagsBlocks = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--"});
        assertTrue(flagsBlocks.contains("--y"));
        assertTrue(flagsBlocks.contains("--at"));
        assertTrue(flagsBlocks.contains("--world"));
        assertFalse(flagsBlocks.contains("--type"));

        List<String> flagsEnt = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"entities", "2", "--"});
        assertTrue(flagsEnt.contains("--type"));
        assertFalse(flagsEnt.contains("--y"));

        World w1 = mock(World.class);
        when(w1.getName()).thenReturn("world");
        World w2 = mock(World.class);
        when(w2.getName()).thenReturn("world_nether");
        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(w1, w2));
            List<String> commaWorlds = command.onTabComplete(
                    op, bukkitCmd, "rscan", new String[]{"lag", "2", "--world", "world,world_"});
            assertEquals(List.of("world,world_nether"), commaWorlds);
        }
    }
}
