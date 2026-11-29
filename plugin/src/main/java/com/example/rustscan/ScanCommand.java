package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandExecutor;
import org.bukkit.command.CommandSender;
import org.bukkit.command.TabCompleter;
import org.bukkit.entity.EntityType;
import org.bukkit.entity.Player;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** Comando /rscan y su autocompletado. */
public final class ScanCommand implements CommandExecutor, TabCompleter {

    private final RustScanPlugin plugin;

    public ScanCommand(RustScanPlugin plugin) {
        this.plugin = plugin;
    }

    @Override
    public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        if (!sender.hasPermission("rustscan.use")) {
            sender.sendMessage("§cNo tienes permiso para usar RustScan.");
            return true;
        }

        if (args.length == 0) {
            usage(sender);
            return true;
        }

        String sub = args[0].toLowerCase(Locale.ROOT);
        switch (sub) {
            case "blocks" -> {
                if (require(sender, "rustscan.scan")) {
                    blocks(sender, args);
                }
            }
            case "entities" -> {
                if (require(sender, "rustscan.scan")) {
                    entities(sender, args);
                }
            }
            case "lag" -> {
                if (require(sender, "rustscan.scan")) {
                    lag(sender, args);
                }
            }
            case "status" -> plugin.scans().status(sender);
            case "cancel" -> {
                if (require(sender, "rustscan.cancel")) {
                    plugin.scans().cancel(sender);
                }
            }
            case "export" -> {
                if (require(sender, "rustscan.export")) {
                    export(sender, args);
                }
            }
            case "history" -> history(sender, args);
            case "diff" -> diff(sender, args);
            case "clusters" -> clusters(sender, args);
            case "heatmap" -> heatmap(sender, args);
            case "watch" -> {
                if (require(sender, "rustscan.admin")) {
                    watch(sender, args);
                }
            }
            case "metrics" -> {
                if (require(sender, "rustscan.admin")) {
                    plugin.scans().metrics().status(sender);
                }
            }
            case "reload" -> {
                if (require(sender, "rustscan.admin")) {
                    plugin.scans().reload(sender);
                }
            }
            case "help" -> usage(sender);
            default -> usage(sender);
        }

        return true;
    }

    private void blocks(CommandSender sender, String[] args) {
        Parsed parsed = parse(args, 1);
        if (parsed.error != null) {
            sender.sendMessage("§c" + parsed.error);
            return;
        }
        if (parsed.positional.isEmpty()) {
            sender.sendMessage("§cUso: /rscan blocks <material[,material]> [radio] [--y min:max] "
                    + "[--world <mundo[,mundo]>|--all-worlds] [--export]");
            return;
        }

        List<Material> targets = parseMaterials(sender, parsed.positional.get(0));
        if (targets == null) {
            return;
        }

        Config config = plugin.scans().config();
        int radius = parseRadius(sender,
                parsed.positional.size() > 1 ? parsed.positional.get(1) : null,
                config.defaultRadius,
                config.blockMaxRadius);
        if (radius < 0) {
            return;
        }

        List<World> worlds = resolveWorlds(sender, parsed);
        if (worlds == null) {
            return;
        }

        ScanSession session = new ScanSession(
                plugin,
                config,
                sender,
                worlds,
                ScanSession.Mode.BLOCKS,
                targets,
                null,
                radius,
                parsed.yMin,
                parsed.yMax,
                parsed.atX,
                parsed.atZ,
                parsed.export,
                plugin.scans().worker(),
                false,
                null);

        start(sender, session);
    }

    private static List<Material> parseMaterials(CommandSender sender, String raw) {
        List<Material> materials = new ArrayList<>();
        for (String token : raw.split(",")) {
            String trimmed = token.trim();
            if (trimmed.isEmpty()) {
                continue;
            }
            Material mat = Material.matchMaterial(trimmed);
            if (mat == null || !mat.isBlock()) {
                sender.sendMessage("§cMaterial inválido: " + trimmed);
                return null;
            }
            if (!materials.contains(mat)) {
                materials.add(mat);
            }
        }
        if (materials.isEmpty()) {
            sender.sendMessage("§cMaterial inválido: " + raw);
            return null;
        }
        return materials;
    }

    private void entities(CommandSender sender, String[] args) {
        Parsed parsed = parse(args, 1);
        if (parsed.error != null) {
            sender.sendMessage("§c" + parsed.error);
            return;
        }

        Config config = plugin.scans().config();
        int radius = parseRadius(sender,
                parsed.positional.isEmpty() ? null : parsed.positional.get(0),
                config.defaultRadius,
                config.maxRadius);
        if (radius < 0) {
            return;
        }

        EntityType filter = null;
        if (parsed.entityType != null) {
            filter = parseEntityType(parsed.entityType);
            if (filter == null) {
                sender.sendMessage("§cEntidad inválida: " + parsed.entityType);
                return;
            }
        }

        List<World> worlds = resolveWorlds(sender, parsed);
        if (worlds == null) {
            return;
        }

        ScanSession session = new ScanSession(
                plugin,
                config,
                sender,
                worlds,
                ScanSession.Mode.ENTITIES,
                List.of(),
                filter,
                radius,
                parsed.yMin,
                parsed.yMax,
                parsed.atX,
                parsed.atZ,
                parsed.export,
                plugin.scans().worker(),
                false,
                null);

        start(sender, session);
    }

    private void lag(CommandSender sender, String[] args) {
        Parsed parsed = parse(args, 1);
        if (parsed.error != null) {
            sender.sendMessage("§c" + parsed.error);
            return;
        }

        Config config = plugin.scans().config();
        int radius = parseRadius(sender,
                parsed.positional.isEmpty() ? null : parsed.positional.get(0),
                config.defaultRadius,
                config.maxRadius);
        if (radius < 0) {
            return;
        }

        List<World> worlds = resolveWorlds(sender, parsed);
        if (worlds == null) {
            return;
        }

        ScanSession session = new ScanSession(
                plugin,
                config,
                sender,
                worlds,
                ScanSession.Mode.LAG,
                List.of(),
                null,
                radius,
                parsed.yMin,
                parsed.yMax,
                parsed.atX,
                parsed.atZ,
                parsed.export,
                plugin.scans().worker(),
                false,
                null);

        start(sender, session);
    }

    private void history(CommandSender sender, String[] args) {
        int limit = 10;
        if (args.length > 1) {
            try {
                limit = Integer.parseInt(args[1]);
            } catch (NumberFormatException e) {
                sender.sendMessage("§cLímite inválido: " + args[1]);
                return;
            }
        }
        plugin.scans().showHistory(sender, limit);
    }

    private void diff(CommandSender sender, String[] args) {
        String idA = args.length > 1 ? args[1] : null;
        String idB = args.length > 2 ? args[2] : null;
        plugin.scans().diff(sender, idA, idB);
    }

    private void clusters(CommandSender sender, String[] args) {
        String id = args.length > 1 ? args[1] : null;
        plugin.scans().clusters(sender, id);
    }

    private void heatmap(CommandSender sender, String[] args) {
        Parsed parsed = parse(args, 1);
        if (parsed.error != null) {
            sender.sendMessage("§c" + parsed.error);
            return;
        }
        String id = parsed.positional.isEmpty() ? null : parsed.positional.get(0);
        String worldFilter = parsed.worldNames.isEmpty() ? null : parsed.worldNames.get(0);
        plugin.scans().heatmap(sender, id, worldFilter);
    }

    private void watch(CommandSender sender, String[] args) {
        String action = args.length > 1 ? args[1].toLowerCase(Locale.ROOT) : "status";
        switch (action) {
            case "status" -> plugin.scans().watch().status(sender);
            case "on", "enable" -> plugin.scans().watch().setEnabled(true, sender);
            case "off", "disable" -> plugin.scans().watch().setEnabled(false, sender);
            case "now", "run" -> plugin.scans().watch().trigger(sender, true);
            default -> sender.sendMessage("§cUso: /rscan watch <status|on|off|now>");
        }
    }

    private void start(CommandSender sender, ScanSession session) {
        if (!plugin.scans().start(session)) {
            sender.sendMessage("§c[RustScan] Ya hay un escaneo en curso. Usa §f/rscan cancel§c o espera.");
        }
    }

    private void export(CommandSender sender, String[] args) {
        String format = args.length > 1 ? args[1].toLowerCase(Locale.ROOT) : "json";
        if (!format.equals("json") && !format.equals("csv")) {
            sender.sendMessage("§cFormato inválido. Usa json o csv.");
            return;
        }
        plugin.scans().exportLast(sender, format);
    }

    private Parsed parse(String[] args, int start) {
        Parsed parsed = new Parsed();

        for (int i = start; i < args.length; i++) {
            String arg = args[i];
            try {
                switch (arg) {
                    case "--world" -> {
                        if (++i >= args.length) {
                            parsed.error = "Falta el valor de --world.";
                            return parsed;
                        }
                        boolean added = false;
                        for (String name : args[i].split(",")) {
                            String trimmed = name.trim();
                            if (!trimmed.isEmpty()) {
                                parsed.worldNames.add(trimmed);
                                added = true;
                            }
                        }
                        if (!added) {
                            parsed.error = "--world necesita al menos un mundo.";
                            return parsed;
                        }
                    }
                    case "--all-worlds" -> parsed.allWorlds = true;
                    case "--export" -> parsed.export = true;
                    case "--type" -> {
                        if (++i >= args.length) {
                            parsed.error = "Falta el valor de --type.";
                            return parsed;
                        }
                        parsed.entityType = args[i];
                    }
                    case "--y" -> {
                        if (++i >= args.length) {
                            parsed.error = "Falta el valor de --y (min:max).";
                            return parsed;
                        }
                        String[] range = args[i].split(":", 2);
                        if (range.length != 2) {
                            parsed.error = "Formato de --y inválido. Usa min:max.";
                            return parsed;
                        }
                        parsed.yMin = Integer.parseInt(range[0]);
                        parsed.yMax = Integer.parseInt(range[1]);
                    }
                    case "--at" -> {
                        if (++i >= args.length) {
                            parsed.error = "Falta el valor de --at (x,z).";
                            return parsed;
                        }
                        String[] coords = args[i].split(",", 2);
                        if (coords.length != 2) {
                            parsed.error = "Formato de --at inválido. Usa x,z (ej: --at 32,32).";
                            return parsed;
                        }
                        parsed.atX = Integer.parseInt(coords[0].trim());
                        parsed.atZ = Integer.parseInt(coords[1].trim());
                    }
                    default -> {
                        if (arg.startsWith("--")) {
                            parsed.error = "Flag desconocida: " + arg;
                            return parsed;
                        }
                        parsed.positional.add(arg);
                    }
                }
            } catch (NumberFormatException e) {
                parsed.error = "Número inválido en: " + arg;
                return parsed;
            }
        }

        if (parsed.allWorlds && !parsed.worldNames.isEmpty()) {
            parsed.error = "Usa --world o --all-worlds, no ambos.";
        }

        return parsed;
    }

    private int parseRadius(CommandSender sender, String arg, int defaultValue, int max) {
        int value = defaultValue;
        if (arg != null) {
            try {
                value = Integer.parseInt(arg);
            } catch (NumberFormatException e) {
                sender.sendMessage("§cRadio inválido: " + arg);
                return -1;
            }
        }

        if (value < 0) {
            value = 0;
        }
        if (value > max) {
            sender.sendMessage("§7Radio máximo permitido: " + max + ". Se usará " + max + ".");
            value = max;
        }
        return value;
    }

    private List<World> resolveWorlds(CommandSender sender, Parsed parsed) {
        List<World> worlds = new ArrayList<>();

        if (parsed.allWorlds) {
            worlds.addAll(Bukkit.getWorlds());
        } else if (!parsed.worldNames.isEmpty()) {
            for (String name : parsed.worldNames) {
                World world = Bukkit.getWorld(name);
                if (world == null) {
                    sender.sendMessage("§cMundo no encontrado: " + name);
                    return null;
                }
                if (!worlds.contains(world)) {
                    worlds.add(world);
                }
            }
        } else if (sender instanceof Player player) {
            worlds.add(player.getWorld());
        } else if (!Bukkit.getWorlds().isEmpty()) {
            worlds.add(Bukkit.getWorlds().get(0));
        }

        if (worlds.isEmpty()) {
            sender.sendMessage("§cNo hay mundos disponibles.");
            return null;
        }

        int max = plugin.scans().config().maxWorlds;
        if (worlds.size() > max) {
            sender.sendMessage("§cDemasiados mundos: " + worlds.size()
                    + " (máximo " + max + ").");
            return null;
        }

        return worlds;
    }

    private EntityType parseEntityType(String name) {
        String normalized = name.toLowerCase(Locale.ROOT);
        if (normalized.startsWith("minecraft:")) {
            normalized = normalized.substring("minecraft:".length());
        }
        try {
            return EntityType.valueOf(normalized.toUpperCase(Locale.ROOT));
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    private boolean require(CommandSender sender, String permission) {
        if (!sender.hasPermission(permission)) {
            sender.sendMessage("§cNo tienes permiso: " + permission);
            return false;
        }
        return true;
    }

    private void usage(CommandSender sender) {
        sender.sendMessage("§bRustScan §7- comandos:");
        sender.sendMessage("§f/rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z] "
                + "[--world <mundo[,mundo]>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan entities [radio] [--type <tipo>] [--at x,z] "
                + "[--world <mundo[,mundo]>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan lag [radio] [--at x,z] "
                + "[--world <mundo[,mundo]>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan clusters [id] §7| §f/rscan heatmap [id] [--world <mundo>]");
        sender.sendMessage("§f/rscan history [n] §7| §f/rscan diff [idA] [idB] §7| §f/rscan export [json|csv]");
        sender.sendMessage("§f/rscan watch <status|on|off|now> §7| §f/rscan metrics §7| §f/rscan reload");
        sender.sendMessage("§f/rscan status §7| §f/rscan cancel");
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command command, String alias, String[] args) {
        if (args.length == 1) {
            return filter(List.of("blocks", "entities", "lag", "clusters", "heatmap",
                    "status", "cancel", "export", "history", "diff", "watch", "metrics",
                    "reload", "help"), args[0]);
        }

        String sub = args[0].toLowerCase(Locale.ROOT);
        String last = args[args.length - 1];

        if (args.length == 2) {
            if (sub.equals("blocks")) {
                return commaSuggestions(materialNames(), last);
            }
            if (sub.equals("entities")) {
                return filter(entityNames(), last);
            }
            if (sub.equals("export")) {
                return filter(List.of("json", "csv"), last);
            }
            if (sub.equals("diff") || sub.equals("clusters") || sub.equals("heatmap")) {
                return filter(plugin.scans().history().ids(), last);
            }
            if (sub.equals("watch")) {
                return filter(List.of("status", "on", "off", "now"), last);
            }
        }

        if (args.length == 3 && sub.equals("diff")) {
            return filter(plugin.scans().history().ids(), last);
        }

        if (last.equals("--world") && args.length >= 3) {
            return worldNames();
        }

        if (args.length >= 2) {
            String previous = args[args.length - 2];
            if (previous.equals("--world")) {
                return commaSuggestions(worldNames(), last);
            }
            if (previous.equals("--type")) {
                return filter(entityNames(), last);
            }
        }

        if (last.startsWith("-")) {
            List<String> flags = new ArrayList<>(List.of("--world", "--all-worlds", "--export", "--at"));
            if (sub.equals("blocks")) {
                flags.add("--y");
            }
            if (sub.equals("entities")) {
                flags.add("--type");
            }
            return filter(flags, last);
        }

        return List.of();
    }

    private static List<String> worldNames() {
        return Bukkit.getWorlds().stream().map(World::getName).sorted().toList();
    }

    private static List<String> commaSuggestions(List<String> pool, String last) {
        int comma = last.lastIndexOf(',');
        if (comma < 0) {
            return filter(pool, last);
        }
        String base = last.substring(0, comma + 1);
        String prefix = last.substring(comma + 1).trim();
        return filter(pool, prefix).stream().map(name -> base + name).toList();
    }

    private static List<String> materialNames() {
        List<String> names = new ArrayList<>();
        for (Material material : Material.values()) {
            if (material.isBlock() && !material.isLegacy()) {
                names.add(material.getKey().toString());
            }
        }
        return names;
    }

    private static List<String> entityNames() {
        List<String> names = new ArrayList<>();
        for (EntityType type : EntityType.values()) {
            names.add(type.name().toLowerCase(Locale.ROOT));
        }
        return names;
    }

    private static List<String> filter(List<String> values, String prefix) {
        String p = prefix.toLowerCase(Locale.ROOT);
        return values.stream()
                .filter(value -> value.toLowerCase(Locale.ROOT).startsWith(p))
                .sorted()
                .limit(50)
                .toList();
    }

    private static final class Parsed {
        final List<String> positional = new ArrayList<>();
        final List<String> worldNames = new ArrayList<>();
        Integer yMin;
        Integer yMax;
        Integer atX;
        Integer atZ;
        boolean export;
        boolean allWorlds;
        String entityType;
        String error;
    }
}
