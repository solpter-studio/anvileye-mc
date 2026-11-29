package com.example.rustscan;

import org.bukkit.Bukkit;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.block.data.BlockData;
import org.bukkit.command.Command;
import org.bukkit.command.CommandExecutor;
import org.bukkit.command.CommandSender;
import org.bukkit.command.TabCompleter;
import org.bukkit.entity.EntityType;
import org.bukkit.entity.Player;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.function.Function;
import java.util.function.Predicate;
import java.util.function.Supplier;

/** Comando /rscan y autocompletado; delega toda la lógica al motor Rust. */
public final class ScanCommand implements CommandExecutor, TabCompleter {

    private final RustScanPlugin plugin;
    private final Supplier<List<String>> materialSupplier;
    private final Function<Material, BlockData> blockDataFactory;
    private final Predicate<Material> isBlockPredicate;

    public ScanCommand(RustScanPlugin plugin) {
        this(plugin, ScanCommand::materialNames, Material::createBlockData, Material::isBlock);
    }

    ScanCommand(RustScanPlugin plugin, Supplier<List<String>> materialSupplier) {
        this(plugin, materialSupplier, Material::createBlockData, Material::isBlock);
    }

    ScanCommand(
            RustScanPlugin plugin,
            Supplier<List<String>> materialSupplier,
            Function<Material, BlockData> blockDataFactory,
            Predicate<Material> isBlockPredicate) {
        this.plugin = plugin;
        this.materialSupplier = materialSupplier;
        this.blockDataFactory = blockDataFactory;
        this.isBlockPredicate = isBlockPredicate;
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

        switch (args[0].toLowerCase(Locale.ROOT)) {
            case "blocks" -> { if (require(sender, "rustscan.scan")) startBlocks(sender, args); }
            case "entities" -> { if (require(sender, "rustscan.scan")) startEntities(sender, args); }
            case "lag" -> { if (require(sender, "rustscan.scan")) startLag(sender, args); }
            case "status" -> plugin.scans().status(sender);
            case "cancel" -> { if (require(sender, "rustscan.cancel")) plugin.scans().cancel(sender); }
            case "export" -> { if (require(sender, "rustscan.export")) export(sender, args); }
            case "history" -> history(sender, args);
            case "diff" -> {
                String a = args.length > 1 ? args[1] : "";
                String b = args.length > 2 ? args[2] : "";
                plugin.scans().diff(sender, a, b);
            }
            case "clusters" -> {
                String id = args.length > 1 ? args[1] : "";
                plugin.scans().clusters(sender, id);
            }
            case "heatmap" -> heatmap(sender, args);
            case "watch" -> { if (require(sender, "rustscan.admin")) watch(sender, args); }
            case "metrics" -> {
                if (require(sender, "rustscan.admin")) {
                    plugin.scans().metrics(sender);
                }
            }
            case "reload" -> { if (require(sender, "rustscan.admin")) plugin.scans().reload(sender); }
            default -> usage(sender);
        }
        return true;
    }

    private void startBlocks(CommandSender sender, String[] args) {
        Parsed p = parse(args, 1);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        if (p.pos.isEmpty()) {
            sender.sendMessage("§cUso: /rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]");
            return;
        }
        List<Material> mats = parseMaterials(sender, p.pos.get(0));
        if (mats == null) return;
        Config cfg = plugin.scans().config();
        int radius = parseRadius(sender, p.pos.size() > 1 ? p.pos.get(1) : null, cfg.defaultRadius, cfg.blockMaxRadius);
        if (radius < 0) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.BLOCKS,
                mats, null, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false, NativeBridge.DEFAULT, blockDataFactory));
    }

    private void startEntities(CommandSender sender, String[] args) {
        Parsed p = parse(args, 1);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        int radius = parseRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.defaultRadius, cfg.maxRadius);
        if (radius < 0) return;
        EntityType filter = null;
        if (p.entityType != null) {
            filter = parseEntityType(p.entityType);
            if (filter == null) { sender.sendMessage("§cEntidad inválida: " + p.entityType); return; }
        }
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.ENTITIES,
                List.of(), filter, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false));
    }

    private void startLag(CommandSender sender, String[] args) {
        Parsed p = parse(args, 1);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        int radius = parseRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.defaultRadius, cfg.maxRadius);
        if (radius < 0) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.LAG,
                List.of(), null, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false));
    }

    private void launch(CommandSender sender, ScanSession session) {
        if (!plugin.scans().start(session)) {
            sender.sendMessage("§c[RustScan] Ya hay un escaneo en curso. Usa §f/rscan cancel§c o espera.");
        }
    }

    private void export(CommandSender sender, String[] args) {
        String fmt = args.length > 1 ? args[1].toLowerCase(Locale.ROOT) : "json";
        if (!fmt.equals("json") && !fmt.equals("csv")) {
            sender.sendMessage("§cFormato inválido. Usa json o csv.");
            return;
        }
        String id = args.length > 2 ? args[2] : "";
        plugin.scans().export(sender, id, fmt);
    }

    private void history(CommandSender sender, String[] args) {
        int limit = 10;
        if (args.length > 1) {
            try { limit = Integer.parseInt(args[1]); }
            catch (NumberFormatException e) { sender.sendMessage("§cLímite inválido: " + args[1]); return; }
        }
        plugin.scans().history(sender, limit);
    }

    private void heatmap(CommandSender sender, String[] args) {
        Parsed p = parse(args, 1);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        String id = p.pos.isEmpty() ? "" : p.pos.get(0);
        String world = p.worlds.isEmpty() ? "" : p.worlds.get(0);
        plugin.scans().heatmap(sender, id, world);
    }

    private void watch(CommandSender sender, String[] args) {
        String action = args.length > 1 ? args[1].toLowerCase(Locale.ROOT) : "status";
        switch (action) {
            case "status" -> plugin.scans().watchStatus(sender);
            case "on", "enable" -> plugin.scans().setWatchEnabled(true, sender);
            case "off", "disable" -> plugin.scans().setWatchEnabled(false, sender);
            case "now", "run" -> plugin.scans().triggerWatch(sender, true);
            default -> sender.sendMessage("§cUso: /rscan watch <status|on|off|now>");
        }
    }

    private Parsed parse(String[] args, int start) {
        Parsed p = new Parsed();
        for (int i = start; i < args.length; i++) {
            String arg = args[i];
            try {
                switch (arg) {
                    case "--world" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --world."; return p; }
                        for (String name : args[i].split(",")) {
                            if (!name.trim().isEmpty()) p.worlds.add(name.trim());
                        }
                        if (p.worlds.isEmpty()) { p.error = "--world necesita al menos un mundo."; return p; }
                    }
                    case "--all-worlds" -> p.allWorlds = true;
                    case "--export" -> p.export = true;
                    case "--type" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --type."; return p; }
                        p.entityType = args[i];
                    }
                    case "--y" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --y (min:max)."; return p; }
                        String[] r = args[i].split(":", 2);
                        if (r.length != 2) { p.error = "Formato de --y inválido. Usa min:max."; return p; }
                        p.yMin = Integer.parseInt(r[0]);
                        p.yMax = Integer.parseInt(r[1]);
                    }
                    case "--at" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --at (x,z)."; return p; }
                        String[] c = args[i].split(",", 2);
                        if (c.length != 2) { p.error = "Formato de --at inválido. Usa x,z."; return p; }
                        p.atX = Integer.parseInt(c[0].trim());
                        p.atZ = Integer.parseInt(c[1].trim());
                    }
                    default -> {
                        if (arg.startsWith("--")) { p.error = "Flag desconocida: " + arg; return p; }
                        p.pos.add(arg);
                    }
                }
            } catch (NumberFormatException e) {
                p.error = "Número inválido en: " + arg;
                return p;
            }
        }
        if (p.allWorlds && !p.worlds.isEmpty()) p.error = "Usa --world o --all-worlds, no ambos.";
        return p;
    }

    private List<Material> parseMaterials(CommandSender sender, String raw) {
        List<Material> mats = new ArrayList<>();
        for (String tok : raw.split(",")) {
            String t = tok.trim();
            if (t.isEmpty()) continue;
            Material m = Material.matchMaterial(t);
            if (m == null || !isBlockPredicate.test(m)) { sender.sendMessage("§cMaterial inválido: " + t); return null; }
            if (!mats.contains(m)) mats.add(m);
        }
        if (mats.isEmpty()) { sender.sendMessage("§cMaterial inválido: " + raw); return null; }
        return mats;
    }

    private static int parseRadius(CommandSender sender, String arg, int defVal, int max) {
        int val = defVal;
        if (arg != null) {
            try { val = Integer.parseInt(arg); }
            catch (NumberFormatException e) { sender.sendMessage("§cRadio inválido: " + arg); return -1; }
        }
        if (val < 0) val = 0;
        if (val > max) {
            sender.sendMessage("§7Radio máximo permitido: " + max + ". Se usará " + max + ".");
            val = max;
        }
        return val;
    }

    private List<World> resolveWorlds(CommandSender sender, Parsed p) {
        List<World> out = new ArrayList<>();
        if (p.allWorlds) {
            out.addAll(Bukkit.getWorlds());
        } else if (!p.worlds.isEmpty()) {
            for (String name : p.worlds) {
                World w = Bukkit.getWorld(name);
                if (w == null) { sender.sendMessage("§cMundo no encontrado: " + name); return null; }
                if (!out.contains(w)) out.add(w);
            }
        } else if (sender instanceof Player player) {
            out.add(player.getWorld());
        } else if (!Bukkit.getWorlds().isEmpty()) {
            out.add(Bukkit.getWorlds().get(0));
        }
        if (out.isEmpty()) { sender.sendMessage("§cNo hay mundos disponibles."); return null; }
        int max = plugin.scans().config().maxWorlds;
        if (out.size() > max) {
            sender.sendMessage("§cDemasiados mundos: " + out.size() + " (máximo " + max + ").");
            return null;
        }
        return out;
    }

    private static EntityType parseEntityType(String name) {
        String n = name.toLowerCase(Locale.ROOT);
        if (n.startsWith("minecraft:")) n = n.substring("minecraft:".length());
        try { return EntityType.valueOf(n.toUpperCase(Locale.ROOT)); }
        catch (IllegalArgumentException e) { return null; }
    }

    private static boolean require(CommandSender sender, String perm) {
        if (!sender.hasPermission(perm)) { sender.sendMessage("§cNo tienes permiso: " + perm); return false; }
        return true;
    }

    private static void usage(CommandSender sender) {
        sender.sendMessage("§bRustScan §7- comandos:");
        sender.sendMessage("§f/rscan blocks <mat[,mat]> [radio] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan entities [radio] [--type <tipo>] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan lag [radio] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan clusters [id] §7| §f/rscan heatmap [id] [--world <w>]");
        sender.sendMessage("§f/rscan history [n] §7| §f/rscan diff [idA] [idB] §7| §f/rscan export [json|csv]");
        sender.sendMessage("§f/rscan watch <status|on|off|now> §7| §f/rscan metrics §7| §f/rscan reload");
        sender.sendMessage("§f/rscan status §7| §f/rscan cancel");
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command cmd, String alias, String[] args) {
        if (args.length == 1) {
            return filter(List.of("blocks", "entities", "lag", "clusters", "heatmap",
                    "status", "cancel", "export", "history", "diff", "watch", "metrics",
                    "reload", "help"), args[0]);
        }
        String sub = args[0].toLowerCase(Locale.ROOT);
        String last = args[args.length - 1];

        if (args.length == 2) {
            return switch (sub) {
                case "blocks" -> commaSuggestions(materialSupplier.get(), last);
                case "entities" -> filter(entityNames(), last);
                case "export" -> filter(List.of("json", "csv"), last);
                case "diff", "clusters", "heatmap" -> filter(plugin.scans().historyIds(), last);
                case "watch" -> filter(List.of("status", "on", "off", "now"), last);
                default -> List.of();
            };
        }
        if (args.length == 3 && sub.equals("diff")) {
            return filter(plugin.scans().historyIds(), last);
        }
        String prev = args[args.length - 2];
        if (prev.equals("--world")) return commaSuggestions(worldNames(), last);
        if (prev.equals("--type")) return filter(entityNames(), last);
        if (last.startsWith("-")) {
            List<String> flags = new ArrayList<>(List.of("--world", "--all-worlds", "--export", "--at"));
            if (sub.equals("blocks")) flags.add("--y");
            if (sub.equals("entities")) flags.add("--type");
            return filter(flags, last);
        }
        return List.of();
    }

    private static List<String> worldNames() {
        return Bukkit.getWorlds().stream().map(World::getName).sorted().toList();
    }

    private static List<String> commaSuggestions(List<String> pool, String last) {
        int comma = last.lastIndexOf(',');
        if (comma < 0) return filter(pool, last);
        String base = last.substring(0, comma + 1);
        return filter(pool, last.substring(comma + 1).trim()).stream().map(n -> base + n).toList();
    }

    private static List<String> materialNames() {
        List<String> out = new ArrayList<>();
        for (Material m : Material.values()) {
            if (m.isBlock() && !m.isLegacy()) out.add(m.getKey().toString());
        }
        return out;
    }

    private static List<String> entityNames() {
        List<String> out = new ArrayList<>();
        for (EntityType t : EntityType.values()) out.add(t.name().toLowerCase(Locale.ROOT));
        return out;
    }

    private static List<String> filter(List<String> values, String prefix) {
        String p = prefix.toLowerCase(Locale.ROOT);
        return values.stream().filter(v -> v.toLowerCase(Locale.ROOT).startsWith(p))
                .sorted().limit(50).toList();
    }

    private static final class Parsed {
        final List<String> pos = new ArrayList<>();
        final List<String> worlds = new ArrayList<>();
        Integer yMin, yMax, atX, atZ;
        boolean export, allWorlds;
        String entityType, error;
    }
}
