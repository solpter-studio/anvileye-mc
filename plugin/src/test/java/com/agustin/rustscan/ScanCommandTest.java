package com.agustin.rustscan;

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
        when(op.hasPermission(anyString())).thenReturn(true);
        when(manager.historyIds()).thenReturn(List.of("aa112233", "bb445566"));

        List<String> root = command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"h"});
        assertEquals(List.of("health", "heatmap", "help", "history"), root);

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
    void delegatesSubcommandsAndUsageToScanManager() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        command.onCommand(op, bukkitCmd, "rscan", new String[]{});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"help"});
        command.onCommand(op, bukkitCmd, "rscan", new String[]{"subcomando_raro"});
        verify(op, times(3)).sendMessage("§bRustScan §7- comandos:");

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
        when(op.hasPermission(anyString())).thenReturn(true);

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

    @Test
    void happyPathsLaunchLagEntitiesClampRadiusAndReportActiveScanRejection() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);
        when(manager.worker()).thenReturn(mock(java.util.concurrent.ExecutorService.class));

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getMinHeight()).thenReturn(-64);
        when(world.getMaxHeight()).thenReturn(320);
        when(world.getSpawnLocation()).thenReturn(new org.bukkit.Location(world, 0, 64, 0));

        ArgumentCaptor<ScanSession> sessions = ArgumentCaptor.forClass(ScanSession.class);
        when(manager.start(sessions.capture())).thenReturn(true, true, false);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);

            // 1. lag con radio negativo -> clamp a 0 (1 chunk) y --at 32,-16 -> chunk (2,-1)
            command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "-5", "--at", "32,-16"});

            // 2. entities con radio > max (99 -> 16) y --type minecraft:zombie
            command.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"entities", "99", "--type", "minecraft:zombie", "--world", "world", "--export"});

            // 3. start() devuelve false -> avisa que ya hay escaneo activo
            command.onCommand(op, bukkitCmd, "rscan", new String[]{"lag", "1"});
        }

        assertEquals(3, sessions.getAllValues().size());
        ScanSession lagSess = sessions.getAllValues().get(0);
        assertEquals(2, lagSess.targetCenterX(0));
        assertEquals(-1, lagSess.targetCenterZ(0));
        assertTrue(lagSess.progressText().contains("0/1 chunks"), lagSess.progressText());

        ScanSession entSess = sessions.getAllValues().get(1);
        assertTrue(entSess.progressText().contains("0/1089 chunks"), entSess.progressText());

        verify(op).sendMessage("§7Radio máximo permitido: 16. Se usará 16.");
        verify(op).sendMessage("§c[RustScan] Ya hay un escaneo en curso. Usa §f/rscan cancel§c o espera.");
    }

    @Test
    void blocksHappyPathDeduplicatesMaterialsAndRejectsNonBlockItems() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);
        when(manager.worker()).thenReturn(mock(java.util.concurrent.ExecutorService.class));
        when(manager.start(any())).thenReturn(true);

        org.bukkit.block.data.BlockData mockBd = mock(org.bukkit.block.data.BlockData.class);
        when(mockBd.getAsString()).thenReturn("minecraft:stone");
        ScanCommand blockCmd = new ScanCommand(
                plugin,
                () -> List.of("minecraft:stone"),
                m -> mockBd,
                m -> m != org.bukkit.Material.DIAMOND);

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getMinHeight()).thenReturn(-64);
        when(world.getMaxHeight()).thenReturn(320);
        when(world.getSpawnLocation()).thenReturn(new org.bukkit.Location(world, 0, 64, 0));

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));

            // Ítem no-bloque (DIAMOND es item, no bloque) debe ser rechazado
            blockCmd.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "diamond", "1"});
            verify(op).sendMessage("§cMaterial inválido: diamond");
            verify(manager, never()).start(any());

            // Material duplicado "stone,stone" deduplica y lanza con radio clampeado a blockMaxRadius=8
            blockCmd.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "stone,stone", "50"});
            verify(op).sendMessage("§7Radio máximo permitido: 8. Se usará 8.");
            ArgumentCaptor<ScanSession> cap = ArgumentCaptor.forClass(ScanSession.class);
            verify(manager).start(cap.capture());
            assertTrue(cap.getValue().progressText().contains("0/289 chunks"));
        }
    }

    @Test
    void offlineShortcutAndFlagsBuildTsvWithWorldPathSaveAndAllRadius() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getMinHeight()).thenReturn(-64);
        when(world.getMaxHeight()).thenReturn(320);
        when(world.getSpawnLocation()).thenReturn(new org.bukkit.Location(world, 0, 64, 0));
        java.io.File fakeWorldDir = java.nio.file.Path.of("target", "fake-world").toAbsolutePath().toFile();
        when(world.getWorldFolder()).thenReturn(fakeWorldDir);

        ArgumentCaptor<String> reqCap = ArgumentCaptor.forClass(String.class);
        @SuppressWarnings("unchecked")
        ArgumentCaptor<List<World>> saveCap = ArgumentCaptor.forClass(List.class);
        when(manager.startOffline(eq(op), reqCap.capture(), saveCap.capture(), anyString()))
                .thenReturn(true, true);

        ScanCommand offlineCmd = new ScanCommand(
                plugin,
                () -> List.of("minecraft:stone", "minecraft:diamond_block"),
                m -> mock(org.bukkit.block.data.BlockData.class),
                m -> true);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);

            // /rscan offline sin subcomando muestra uso
            offlineCmd.onCommand(op, bukkitCmd, "rscan", new String[]{"offline"});
            verify(op).sendMessage(contains("Uso: /rscan offline <blocks|entities|lag|items|players|health|audit>"));

            // 1. /rscan offline blocks minecraft:stone all --save --export
            offlineCmd.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"offline", "blocks", "minecraft:stone", "all", "--save", "--export", "--y", "-64:16"});

            // 2. /rscan lag 9999 --offline --at 32,-16 -> radio clampeado a offlineMaxRadius=512
            offlineCmd.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"lag", "9999", "--offline", "--at", "32,-16"});
        }

        List<String> reqs = reqCap.getAllValues();
        assertEquals(2, reqs.size());
        assertTrue(reqs.get(0).contains("mode\tblocks\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("targets\tminecraft:stone\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("radius\t-1\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("y_range\t-64\t16\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("auto_export\ttrue\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("world\tworld\t" + java.nio.file.Path.of("target", "fake-world").toAbsolutePath() + "\n"), reqs.get(0));
        assertEquals(List.of(world), saveCap.getAllValues().get(0));

        assertTrue(reqs.get(1).contains("mode\tlag\n"), reqs.get(1));
        assertTrue(reqs.get(1).contains("radius\t512\n"), reqs.get(1));
        assertTrue(reqs.get(1).contains("center\t2\t-1\n"), reqs.get(1));
        assertTrue(saveCap.getAllValues().get(1).isEmpty());
        verify(op).sendMessage("§7Radio máximo offline permitido: 512. Se usará 512.");

        // Tab-complete para offline
        assertEquals(List.of("audit", "blocks", "entities", "health", "items", "lag", "players"),
                command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"offline", ""}));
        assertEquals(List.of("all"),
                command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"offline", "lag", "a"}));
        assertTrue(command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"items", "minecraft:diamond", "--"})
                .contains("--min"));
        assertTrue(command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"items", "minecraft:diamond", "--"})
                .contains("--players"));
        assertTrue(command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"health", "all", "--"})
                .contains("--bloat-kb"));
        assertTrue(command.onTabComplete(op, bukkitCmd, "rscan", new String[]{"audit", "all", "--"})
                .contains("--no-players"));
    }

    @Test
    void playersAuditWebAndIncludePlayersFlagsBuildExpectedRequests() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        java.io.File fakeWorldDir = java.nio.file.Path.of("target", "fake-world").toAbsolutePath().toFile();
        java.io.File fakeServerDir = java.nio.file.Path.of("target", "server-root").toAbsolutePath().toFile();
        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getMinHeight()).thenReturn(-64);
        when(world.getMaxHeight()).thenReturn(320);
        when(world.getSpawnLocation()).thenReturn(new org.bukkit.Location(world, 0, 64, 0));
        when(world.getWorldFolder()).thenReturn(fakeWorldDir);

        ArgumentCaptor<String> reqCap = ArgumentCaptor.forClass(String.class);
        when(manager.startOffline(eq(op), reqCap.capture(), anyList(), anyString())).thenReturn(true);

        ScanCommand cmd = new ScanCommand(
                plugin,
                () -> List.of("minecraft:stone"),
                () -> List.of("minecraft:netherite_ingot"),
                m -> mock(org.bukkit.block.data.BlockData.class),
                m -> true,
                m -> true);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));
            bukkit.when(Bukkit::getWorldContainer).thenReturn(fakeServerDir);

            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"web"});
            verify(manager).metrics(op);

            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"players", "diamond", "--min", "5"});
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"items", "diamond", "all", "--players"});
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"audit", "all"});
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"audit", "2", "--no-players"});
        }

        List<String> reqs = reqCap.getAllValues();
        assertEquals(4, reqs.size());
        assertTrue(reqs.get(0).contains("mode\tplayers\n") && reqs.get(0).contains("include_players\ttrue\n"));
        assertTrue(reqs.get(0).contains("server_dir\t" + fakeServerDir.toPath().toAbsolutePath() + "\n"));
        assertTrue(reqs.get(1).contains("mode\titems\n") && reqs.get(1).contains("include_players\ttrue\n"));
        assertTrue(reqs.get(2).contains("mode\taudit\n") && reqs.get(2).contains("include_players\ttrue\n"));
        assertTrue(reqs.get(3).contains("mode\taudit\n") && !reqs.get(3).contains("include_players\ttrue\n"));
        assertFalse(ScanManager.isFolia());

        // TabComplete sin permiso rustscan.use no filtra historial ni subcomandos
        CommandSender unpriv = mock(CommandSender.class);
        when(unpriv.hasPermission(anyString())).thenReturn(false);
        assertTrue(cmd.onTabComplete(unpriv, bukkitCmd, "rscan", new String[]{""}).isEmpty());
        assertTrue(cmd.onTabComplete(unpriv, bukkitCmd, "rscan", new String[]{"diff", ""}).isEmpty());

        // Flags accesibles incluso en arg 2/3 (ej. /rscan lag --<TAB>)
        assertTrue(cmd.onTabComplete(op, bukkitCmd, "rscan", new String[]{"lag", "--"}).contains("--offline"));
        assertTrue(cmd.onTabComplete(op, bukkitCmd, "rscan", new String[]{"offline", "lag", "--"}).contains("--save"));

        // Materiales LEGACY_* rechazados en /rscan blocks
        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"blocks", "legacy_stone"});
            verify(op).sendMessage("§cMaterial inválido: legacy_stone");
        }
    }

    @Test
    void itemsAndHealthCommandsBuildOfflineRequestsAndValidateFlags() {
        CommandSender op = mock(CommandSender.class);
        when(op.hasPermission(anyString())).thenReturn(true);

        World world = mock(World.class);
        when(world.getName()).thenReturn("world");
        when(world.getMinHeight()).thenReturn(-64);
        when(world.getMaxHeight()).thenReturn(320);
        when(world.getSpawnLocation()).thenReturn(new org.bukkit.Location(world, 0, 64, 0));
        java.io.File fakeWorldDir = java.nio.file.Path.of("target", "fake-world").toAbsolutePath().toFile();
        when(world.getWorldFolder()).thenReturn(fakeWorldDir);

        ArgumentCaptor<String> reqCap = ArgumentCaptor.forClass(String.class);
        when(manager.startOffline(eq(op), reqCap.capture(), anyList(), anyString())).thenReturn(true);

        ScanCommand cmd = new ScanCommand(
                plugin,
                () -> List.of("minecraft:stone"),
                () -> List.of("minecraft:netherite_ingot"),
                m -> mock(org.bukkit.block.data.BlockData.class),
                m -> true,
                m -> true);

        try (MockedStatic<Bukkit> bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(Bukkit::getWorlds).thenReturn(List.of(world));
            bukkit.when(() -> Bukkit.getWorld("world")).thenReturn(world);

            // Sin argumento muestra uso
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"items"});
            verify(op).sendMessage(contains("Uso: /rscan items"));

            // EntityType.UNKNOWN es rechazado como entidad inválida
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"entities", "1", "--type", "unknown"});
            verify(op).sendMessage("§cEntidad inválida: unknown");

            // Offline blocks con --y completamente fuera de rango del mundo es rechazado
            when(world.getMinHeight()).thenReturn(-64);
            when(world.getMaxHeight()).thenReturn(320);
            cmd.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"blocks", "stone", "1", "--offline", "--y", "400:500"});
            verify(op).sendMessage("§c[RustScan] No hay mundos con un rango Y válido.");

            // Flags sin valor devuelven error claro
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"items", "diamond", "--min"});
            verify(op).sendMessage("§cFalta el valor de --min.");
            cmd.onCommand(op, bukkitCmd, "rscan", new String[]{"health", "--bloat-kb"});
            verify(op).sendMessage("§cFalta el valor de --bloat-kb.");

            // Happy paths: /rscan items diamond all --min 32 --export y /rscan offline health 4 --bloat-kb 128
            cmd.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"items", "diamond", "all", "--min", "32", "--export"});
            cmd.onCommand(op, bukkitCmd, "rscan",
                    new String[]{"offline", "health", "4", "--bloat-kb", "128"});
        }

        List<String> reqs = reqCap.getAllValues();
        assertEquals(2, reqs.size());
        assertTrue(reqs.get(0).contains("mode\titems\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("targets\tminecraft:diamond\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("min_count\t32\n"), reqs.get(0));
        assertTrue(reqs.get(0).contains("auto_export\ttrue\n"), reqs.get(0));

        assertTrue(reqs.get(1).contains("mode\thealth\n"), reqs.get(1));
        assertTrue(reqs.get(1).contains("radius\t4\n"), reqs.get(1));
        assertTrue(reqs.get(1).contains("bloat_kb\t128\n"), reqs.get(1));
    }
}
