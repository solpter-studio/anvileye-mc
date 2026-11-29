package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.configuration.file.YamlConfiguration;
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
        YamlConfiguration yaml = new YamlConfiguration();
        yaml.set("scan.max-worlds", 2);
        when(plugin.getConfig()).thenReturn(yaml);
        Config cfg = new Config(plugin);
        when(manager.config()).thenReturn(cfg);
        command = new ScanCommand(plugin, () -> List.of(
                "minecraft:stone",
                "minecraft:diamond_block",
                "minecraft:diamond_ore",
                "minecraft:hopper"));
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

    @Test
    void showsUsageForEmptyArgsHelpAndUnknownSubcommand() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission("rustscan.use")).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"help"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"subcomando_raro"});

        verify(op, times(3)).sendMessage("§bRustScan §7- comandos:");
        verifyNoInteractions(manager);
    }

    @Test
    void delegatesSubcommandsToScanManager() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{"status"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"reload"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"cancel"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"heatmap"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"heatmap", "id01", "--world", "world_nether"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch", "on"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch", "off"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch", "now"});

        verify(manager).status(op);
        verify(manager).reload(op);
        verify(manager).cancel(op);
        verify(manager).heatmap(op, "", "");
        verify(manager).heatmap(op, "id01", "world_nether");
        verify(manager).setWatchEnabled(true, op);
        verify(manager).setWatchEnabled(false, op);
        verify(manager).triggerWatch(op, true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{"diff"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"diff", "aa11"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"diff", "aa11", "bb22"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"clusters"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"clusters", "cc33"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"metrics"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch", "status"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"watch"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"export", "csv", "ee55"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"history", "5"});

        verify(manager).diff(op, "", "");
        verify(manager).diff(op, "aa11", "");
        verify(manager).diff(op, "aa11", "bb22");
        verify(manager).clusters(op, "");
        verify(manager).clusters(op, "cc33");
        verify(manager).metrics(op);
        verify(manager, times(2)).watchStatus(op);
        verify(manager).export(op, "ee55", "csv");
        verify(manager).history(op, 5);
    }

    @Test
    void blocksMissingMaterialAndMissingFlagValuesReturnExactErrors() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--world"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--world", ",,,"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--type"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--y"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone", "--at"});

        verify(op).sendMessage(
                "§cUso: /rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]");
        verify(op).sendMessage("§cFalta el valor de --world.");
        verify(op).sendMessage("§c--world necesita al menos un mundo.");
        verify(op).sendMessage("§cFalta el valor de --type.");
        verify(op).sendMessage("§cFalta el valor de --y (min:max).");
        verify(op).sendMessage("§cFalta el valor de --at (x,z).");
        verify(manager, never()).start(any());
    }

    @Test
    void entitiesInvalidTypeAndNonNumericRadiusDoNotStartSession() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{"entities", "--type", "entidad_falsa"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"entities", "abc"});

        verify(op).sendMessage("§cEntidad inválida: entidad_falsa");
        verify(op).sendMessage("§cRadio inválido: abc");
        verify(manager, never()).start(any());
    }

    @Test
    void lagWorldResolutionRejectsMissingWorldNoWorldsAndTooManyWorlds() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        World w1 = mock(World.class);
        World w2 = mock(World.class);
        World w3 = mock(World.class);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("fantasma")).thenReturn(null);
            command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--world", "fantasma"});
            verify(op).sendMessage("§cMundo no encontrado: fantasma");

            bukkit.when(Bukkit::getWorlds).thenReturn(List.of());
            command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag"});
            verify(op).sendMessage("§cNo hay mundos disponibles.");

            // En setup() configuramos scan.max-worlds = 2; 3 mundos deben ser rechazados
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(w1, w2, w3));
            command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "--all-worlds"});
            verify(op).sendMessage("§cDemasiados mundos: 3 (máximo 2).");
        }
        verify(manager, never()).start(any());
    }

    @Test
    void tabCompleteCoversExportTypeWorldSingleBlocksCommaAndOutOfRange() {
        CommandSender op = mock(CommandSender.class);

        assertEquals(List.of("csv", "json"),
                command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"export", ""}));
        assertEquals(List.of("json"),
                command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"export", "j"}));

        List<String> entTypes = command.onTabComplete(
                op, bukkitCmd, "rscan", new String[]{"entities", "2", "--type", "zomb"});
        assertTrue(entTypes.contains("zombie"), entTypes.toString());

        World w1 = mock(World.class);
        when(w1.getName()).thenReturn("world");
        World w2 = mock(World.class);
        when(w2.getName()).thenReturn("world_nether");
        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(w1, w2));
            List<String> firstWorld = command.onTabComplete(
                    op, bukkitCmd, "rscan", new String[]{"lag", "2", "--world", "world"});
            assertEquals(List.of("world", "world_nether"), firstWorld);
        }

        List<String> blockComma = command.onTabComplete(
                op, bukkitCmd, "rscan", new String[]{"blocks", "minecraft:stone,minecraft:diamond_b"});
        assertTrue(blockComma.contains("minecraft:stone,minecraft:diamond_block"), blockComma.toString());
        assertFalse(blockComma.contains("minecraft:stone,minecraft:diamond"), blockComma.toString());

        assertTrue(command.onTabComplete(
                op, bukkitCmd, "rscan", new String[]{"status", "extra", "mas"}).isEmpty());
    }
}
