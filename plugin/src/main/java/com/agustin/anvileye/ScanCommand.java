package com.agustin.anvileye;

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

    private final AnvilEyePlugin plugin;
    private final Supplier<List<String>> materialSupplier;
    private final Supplier<List<String>> itemSupplier;
    private final Function<Material, BlockData> blockDataFactory;
    private final Predicate<Material> isBlockPredicate;
    private final Predicate<Material> isItemPredicate;

    public ScanCommand(AnvilEyePlugin plugin) {
        this(plugin, ScanCommand::materialNames, ScanCommand::itemNames,
                Material::createBlockData, Material::isBlock, Material::isItem);
    }

    ScanCommand(AnvilEyePlugin plugin, Supplier<List<String>> materialSupplier) {
        this(plugin, materialSupplier, materialSupplier,
                Material::createBlockData, Material::isBlock, Material::isItem);
    }

    ScanCommand(
            AnvilEyePlugin plugin,
            Supplier<List<String>> materialSupplier,
            Function<Material, BlockData> blockDataFactory,
            Predicate<Material> isBlockPredicate) {
        this(plugin, materialSupplier, materialSupplier,
                blockDataFactory, isBlockPredicate, m -> !m.isLegacy());
    }

    ScanCommand(
            AnvilEyePlugin plugin,
            Supplier<List<String>> materialSupplier,
            Supplier<List<String>> itemSupplier,
            Function<Material, BlockData> blockDataFactory,
            Predicate<Material> isBlockPredicate,
            Predicate<Material> isItemPredicate) {
        this.plugin = plugin;
        this.materialSupplier = materialSupplier;
        this.itemSupplier = itemSupplier;
        this.blockDataFactory = blockDataFactory;
        this.isBlockPredicate = isBlockPredicate;
        this.isItemPredicate = isItemPredicate;
    }

    @Override
    public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        if (!sender.hasPermission("anvileye.use")) {
            sender.sendMessage("§cNo tienes permiso para usar AnvilEye.");
            return true;
        }
        if (args.length == 0) {
            usage(sender);
            return true;
        }

        switch (args[0].toLowerCase(Locale.ROOT)) {
            case "blocks" -> { if (require(sender, "anvileye.scan")) startBlocks(sender, args, 1, false); }
            case "entities" -> { if (require(sender, "anvileye.scan")) startEntities(sender, args, 1, false); }
            case "lag" -> { if (require(sender, "anvileye.scan")) startLag(sender, args, 1, false); }
            case "items" -> { if (require(sender, "anvileye.scan")) startItems(sender, args, 1); }
            case "players" -> { if (require(sender, "anvileye.scan")) startPlayers(sender, args, 1); }
            case "health" -> { if (require(sender, "anvileye.scan")) startHealth(sender, args, 1); }
            case "audit" -> { if (require(sender, "anvileye.scan")) startAudit(sender, args, 1); }
            case "offline" -> { if (require(sender, "anvileye.scan")) startOfflineShortcut(sender, args); }
            case "status" -> plugin.scans().status(sender);
            case "cancel" -> { if (require(sender, "anvileye.cancel")) plugin.scans().cancel(sender); }
            case "export" -> { if (require(sender, "anvileye.export")) export(sender, args); }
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
            case "watch" -> { if (require(sender, "anvileye.admin")) watch(sender, args); }
            case "metrics", "web" -> {
                if (require(sender, "anvileye.admin")) {
                    plugin.scans().metrics(sender);
                }
            }
            case "reload" -> { if (require(sender, "anvileye.admin")) plugin.scans().reload(sender); }
            default -> usage(sender);
        }
        return true;
    }

    private void startOfflineShortcut(CommandSender sender, String[] args) {
        if (args.length < 2) {
            sender.sendMessage("§cUso: /rscan offline <blocks|entities|lag|items|players|health|audit> ... [--at x,z] [--world <w>|--all-worlds] [--save] [--export]");
            return;
        }
        switch (args[1].toLowerCase(Locale.ROOT)) {
            case "blocks" -> startBlocks(sender, args, 2, true);
            case "entities" -> startEntities(sender, args, 2, true);
            case "lag" -> startLag(sender, args, 2, true);
            case "items" -> startItems(sender, args, 2);
            case "players" -> startPlayers(sender, args, 2);
            case "health" -> startHealth(sender, args, 2);
            case "audit" -> startAudit(sender, args, 2);
            default -> sender.sendMessage("§cUso: /rscan offline <blocks|entities|lag|items|players|health|audit> ... [--at x,z] [--world <w>|--all-worlds] [--save] [--export]");
        }
    }

    private void startItems(CommandSender sender, String[] args, int parseStart) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        if (p.pos.isEmpty()) {
            sender.sendMessage("§cUso: /rscan items <item[,item]> [all|radio] [--players] [--min N] [--at x,z] [--world <w>|--all-worlds] [--save] [--export]");
            return;
        }
        List<Material> mats = parseItemMaterials(sender, p.pos.get(0));
        if (mats == null) return;
        Config cfg = plugin.scans().config();
        int radius = parseOfflineRadius(sender, p.pos.size() > 1 ? p.pos.get(1) : null, cfg.offlineMaxRadius);
        if (radius < -1) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launchOffline(sender, cfg, "items", mats, null, worlds, radius, p);
    }

    private void startPlayers(CommandSender sender, String[] args, int parseStart) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        if (p.pos.isEmpty()) {
            sender.sendMessage("§cUso: /rscan players <item[,item]> [--min N] [--world <w>] [--export]");
            return;
        }
        List<Material> mats = parseItemMaterials(sender, p.pos.get(0));
        if (mats == null) return;
        Config cfg = plugin.scans().config();
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        p.includePlayers = true;
        launchOffline(sender, cfg, "players", mats, null, worlds, -1, p);
    }

    private void startHealth(CommandSender sender, String[] args, int parseStart) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        int radius = parseOfflineRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.offlineMaxRadius);
        if (radius < -1) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launchOffline(sender, cfg, "health", List.of(), null, worlds, radius, p);
    }

    private void startAudit(CommandSender sender, String[] args, int parseStart) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        int radius = parseOfflineRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.offlineMaxRadius);
        if (radius < -1) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        if (!p.noPlayers) p.includePlayers = true;
        launchOffline(sender, cfg, "audit", List.of(), null, worlds, radius, p);
    }

    private void startBlocks(CommandSender sender, String[] args, int parseStart, boolean forceOffline) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        if (p.pos.isEmpty()) {
            sender.sendMessage("§cUso: /rscan blocks <material[,material]> [radio] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]");
            return;
        }
        List<Material> mats = parseMaterials(sender, p.pos.get(0));
        if (mats == null) return;
        Config cfg = plugin.scans().config();
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        if (forceOffline || p.offline) {
            int radius = parseOfflineRadius(sender, p.pos.size() > 1 ? p.pos.get(1) : null, cfg.offlineMaxRadius);
            if (radius < -1) return;
            launchOffline(sender, cfg, "blocks", mats, null, worlds, radius, p);
            return;
        }
        int radius = parseRadius(sender, p.pos.size() > 1 ? p.pos.get(1) : null, cfg.defaultRadius, cfg.blockMaxRadius);
        if (radius < 0) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.BLOCKS,
                mats, null, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false, NativeBridge.DEFAULT, blockDataFactory));
    }

    private void startEntities(CommandSender sender, String[] args, int parseStart, boolean forceOffline) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        EntityType filter = null;
        if (p.entityType != null) {
            filter = parseEntityType(p.entityType);
            if (filter == null) { sender.sendMessage("§cEntidad inválida: " + p.entityType); return; }
        }
        if (forceOffline || p.offline) {
            int radius = parseOfflineRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.offlineMaxRadius);
            if (radius < -1) return;
            List<World> worlds = resolveWorlds(sender, p);
            if (worlds == null) return;
            launchOffline(sender, cfg, "entities", List.of(), filter, worlds, radius, p);
            return;
        }
        int radius = parseRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.defaultRadius, cfg.maxRadius);
        if (radius < 0) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.ENTITIES,
                List.of(), filter, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false));
    }

    private void startLag(CommandSender sender, String[] args, int parseStart, boolean forceOffline) {
        Parsed p = parse(args, parseStart);
        if (p.error != null) { sender.sendMessage("§c" + p.error); return; }
        Config cfg = plugin.scans().config();
        if (forceOffline || p.offline) {
            int radius = parseOfflineRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.offlineMaxRadius);
            if (radius < -1) return;
            List<World> worlds = resolveWorlds(sender, p);
            if (worlds == null) return;
            launchOffline(sender, cfg, "lag", List.of(), null, worlds, radius, p);
            return;
        }
        int radius = parseRadius(sender, p.pos.isEmpty() ? null : p.pos.get(0), cfg.defaultRadius, cfg.maxRadius);
        if (radius < 0) return;
        List<World> worlds = resolveWorlds(sender, p);
        if (worlds == null) return;
        launch(sender, new ScanSession(plugin, cfg, sender, worlds, ScanSession.Mode.LAG,
                List.of(), null, radius, p.yMin, p.yMax, p.atX, p.atZ, p.export,
                plugin.scans().worker(), false, false));
    }

    private void launchOffline(
            CommandSender sender,
            Config cfg,
            String mode,
            List<Material> mats,
            EntityType entityFilter,
            List<World> worlds,
            int radius,
            Parsed p) {
        int cx;
        int cz;
        double ox;
        double oy;
        double oz;
        if (p.atX != null && p.atZ != null) {
            cx = Math.floorDiv(p.atX, 16);
            cz = Math.floorDiv(p.atZ, 16);
            ox = p.atX;
            oy = 64.0;
            oz = p.atZ;
        } else if (sender instanceof Player pl) {
            var loc = pl.getLocation();
            cx = Math.floorDiv(loc.getBlockX(), 16);
            cz = Math.floorDiv(loc.getBlockZ(), 16);
            ox = loc.getX();
            oy = loc.getY();
            oz = loc.getZ();
        } else {
            var spawn = worlds.get(0).getSpawnLocation();
            cx = Math.floorDiv(spawn.getBlockX(), 16);
            cz = Math.floorDiv(spawn.getBlockZ(), 16);
            ox = spawn.getX();
            oy = spawn.getY();
            oz = spawn.getZ();
        }

        int yMin = p.yMin != null ? p.yMin : cfg.blockYMin;
        int yMax = p.yMax != null ? p.yMax : cfg.blockYMax;
        if (yMin > yMax) {
            int tmp = yMin;
            yMin = yMax;
            yMax = tmp;
        }
        if (mode.equals("blocks") && p.yMin != null && p.yMax != null) {
            boolean anyOverlap = false;
            for (World w : worlds) {
                int wMin = w.getMinHeight();
                int wMax = w.getMaxHeight() - 1;
                if (wMax >= wMin && yMax >= wMin && yMin <= wMax) {
                    anyOverlap = true;
                    break;
                }
            }
            if (!anyOverlap) {
                sender.sendMessage("§c[AnvilEye] No hay mundos con un rango Y válido.");
                return;
            }
        }
        String targets = mats.stream().map(m -> m.getKey().toString()).reduce((a, b) -> a + "," + b).orElse("");
        String label = switch (mode) {
            case "blocks", "items", "players" -> targets;
            case "entities" -> entityFilter != null ? entityFilter.name() : "all";
            case "health" -> "health";
            case "audit" -> "audit";
            default -> "lag";
        };

        StringBuilder sb = new StringBuilder(256);
        sb.append("mode\t").append(mode).append('\n');
        if (!targets.isEmpty()) sb.append("targets\t").append(targets).append('\n');
        sb.append("target_label\t").append(label).append('\n');
        if (entityFilter != null) sb.append("entity_filter\t").append(entityFilter.name()).append('\n');
        sb.append("radius\t").append(radius).append('\n');
        sb.append("center\t").append(cx).append('\t').append(cz).append('\n');
        sb.append("origin\t").append(ox).append('\t').append(oy).append('\t').append(oz).append('\n');
        sb.append("y_range\t").append(yMin).append('\t').append(yMax).append('\n');
        if (p.minCount != null) sb.append("min_count\t").append(Math.max(1, p.minCount)).append('\n');
        if (p.bloatKb != null) sb.append("bloat_kb\t").append(Math.max(1, p.bloatKb)).append('\n');
        if (p.includePlayers) sb.append("include_players\ttrue\n");
        var container = Bukkit.getWorldContainer();
        if (container != null) {
            String sPath = container.toPath().toAbsolutePath().toString()
                    .replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
            sb.append("server_dir\t").append(sPath).append('\n');
        }
        sb.append("auto_export\t").append(p.export).append('\n');
        for (World w : worlds) {
            var folder = w.getWorldFolder();
            if (folder == null) continue;
            String wName = w.getName().replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
            String wPath = folder.toPath().toAbsolutePath().toString()
                    .replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
            sb.append("world\t").append(wName).append('\t').append(wPath).append('\n');
        }

        String scope = mode.equals("players")
                ? "playerdata/*.dat"
                : (radius < 0 ? "todas las regiones .mca" : "radio " + radius + " chunks");
        String worldDesc = worlds.size() == 1 ? worlds.get(0).getName() : worlds.size() + " mundos";
        String startMsg = "§b[AnvilEye] §7Escaneo offline (.mca) §f" + mode
                + ((mode.equals("blocks") || mode.equals("items") || mode.equals("players")) ? " §e" + targets : "")
                + " §7en §f" + worldDesc + " §7(" + scope + ", " + cfg.offlineThreads + " hilos Rust)...";
        List<World> toSave = (p.save || cfg.offlineSaveBeforeScan) ? worlds : List.of();
        if (!plugin.scans().startOffline(sender, sb.toString(), toSave, startMsg)) {
            sender.sendMessage("§c[AnvilEye] Ya hay un escaneo en curso. Usa §f/rscan cancel§c o espera.");
        }
    }

    private void launch(CommandSender sender, ScanSession session) {
        if (ScanManager.isFolia()) {
            sender.sendMessage("§e[AnvilEye] En Folia usa el modo offline (ej. §f/rscan offline ...§e o §f--offline§e) para escanear sin violar hilos de región.");
            return;
        }
        if (!plugin.scans().start(session)) {
            sender.sendMessage("§c[AnvilEye] Ya hay un escaneo en curso. Usa §f/rscan cancel§c o espera.");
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
                    case "--offline" -> p.offline = true;
                    case "--save" -> p.save = true;
                    case "--players" -> p.includePlayers = true;
                    case "--no-players" -> p.noPlayers = true;
                    case "--min" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --min."; return p; }
                        p.minCount = Integer.parseInt(args[i]);
                    }
                    case "--bloat-kb" -> {
                        if (++i >= args.length) { p.error = "Falta el valor de --bloat-kb."; return p; }
                        p.bloatKb = Integer.parseInt(args[i]);
                    }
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
                        p.atX = Math.max(-30_000_000, Math.min(30_000_000, Integer.parseInt(c[0].trim())));
                        p.atZ = Math.max(-30_000_000, Math.min(30_000_000, Integer.parseInt(c[1].trim())));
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
            if (m == null || m.isLegacy() || !isBlockPredicate.test(m)) { sender.sendMessage("§cMaterial inválido: " + t); return null; }
            if (!mats.contains(m)) mats.add(m);
        }
        if (mats.isEmpty()) { sender.sendMessage("§cMaterial inválido: " + raw); return null; }
        return mats;
    }

    private List<Material> parseItemMaterials(CommandSender sender, String raw) {
        List<Material> mats = new ArrayList<>();
        for (String tok : raw.split(",")) {
            String t = tok.trim();
            if (t.isEmpty()) continue;
            Material m = Material.matchMaterial(t);
            if (m == null || m.isLegacy() || !isItemPredicate.test(m)) {
                sender.sendMessage("§cÍtem inválido: " + t);
                return null;
            }
            if (!mats.contains(m)) mats.add(m);
        }
        if (mats.isEmpty()) { sender.sendMessage("§cÍtem inválido: " + raw); return null; }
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

    private static int parseOfflineRadius(CommandSender sender, String arg, int max) {
        if (arg == null || arg.equalsIgnoreCase("all")) {
            return -1;
        }
        int val;
        try { val = Integer.parseInt(arg); }
        catch (NumberFormatException e) { sender.sendMessage("§cRadio inválido: " + arg); return -2; }
        if (val < 0) val = 0;
        if (max > 0 && val > max) {
            sender.sendMessage("§7Radio máximo offline permitido: " + max + ". Se usará " + max + ".");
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
        try {
            EntityType t = EntityType.valueOf(n.toUpperCase(Locale.ROOT));
            return t == EntityType.UNKNOWN ? null : t;
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    private static boolean require(CommandSender sender, String perm) {
        if (!sender.hasPermission(perm)) { sender.sendMessage("§cNo tienes permiso: " + perm); return false; }
        return true;
    }

    private static void usage(CommandSender sender) {
        sender.sendMessage("§bAnvilEye §7- comandos:");
        sender.sendMessage("§f/rscan blocks <mat[,mat]> [radio] [--offline] [--save] [--y min:max] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan entities [radio] [--offline] [--save] [--type <tipo>] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan lag [radio] [--offline] [--save] [--at x,z] [--world <w>|--all-worlds] [--export]");
        sender.sendMessage("§f/rscan items <item[,item]> [all|radio] [--players] [--min N] [--save] [--export]");
        sender.sendMessage("§f/rscan players <item[,item]> [--min N] [--export] §7| §f/rscan audit [all|radio] [--no-players] [--save]");
        sender.sendMessage("§f/rscan health [all|radio] [--bloat-kb N] [--save] §7| §f/rscan web");
        sender.sendMessage("§f/rscan offline <blocks|entities|lag|items|players|health|audit> ... [all|radio]");
        sender.sendMessage("§f/rscan clusters [id] §7| §f/rscan heatmap [id] [--world <w>]");
        sender.sendMessage("§f/rscan history [n] §7| §f/rscan diff [idA] [idB] §7| §f/rscan export [json|csv]");
        sender.sendMessage("§f/rscan watch <status|on|off|now> §7| §f/rscan metrics §7| §f/rscan reload");
        sender.sendMessage("§f/rscan status §7| §f/rscan cancel");
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command cmd, String alias, String[] args) {
        if (!sender.hasPermission("anvileye.use")) {
            return List.of();
        }
        if (args.length == 1) {
            List<String> subs = new ArrayList<>();
            if (sender.hasPermission("anvileye.scan")) {
                subs.addAll(List.of("blocks", "entities", "lag", "items", "players", "health", "audit", "offline"));
            }
            subs.addAll(List.of("clusters", "heatmap", "status", "history", "diff", "metrics", "web", "help"));
            if (sender.hasPermission("anvileye.cancel")) subs.add("cancel");
            if (sender.hasPermission("anvileye.export")) subs.add("export");
            if (sender.hasPermission("anvileye.admin")) subs.addAll(List.of("watch", "reload"));
            return filter(subs, args[0]);
        }
        String sub = args[0].toLowerCase(Locale.ROOT);
        String last = args[args.length - 1];

        String prev = args[args.length - 2];
        if (prev.equals("--world")) return commaSuggestions(worldNames(), last);
        if (prev.equals("--type")) return filter(entityNames(), last);
        if (last.startsWith("-")) {
            String effective = sub.equals("offline") && args.length >= 2
                    ? args[1].toLowerCase(Locale.ROOT)
                    : sub;
            List<String> flags = new ArrayList<>(List.of("--world", "--all-worlds", "--export", "--at", "--offline", "--save"));
            if (effective.equals("blocks")) flags.add("--y");
            if (effective.equals("entities")) flags.add("--type");
            if (effective.equals("items")) { flags.add("--min"); flags.add("--players"); }
            if (effective.equals("players")) flags.add("--min");
            if (effective.equals("health")) flags.add("--bloat-kb");
            if (effective.equals("audit")) flags.add("--no-players");
            return filter(flags, last);
        }

        if (args.length == 2) {
            return switch (sub) {
                case "blocks" -> sender.hasPermission("anvileye.scan") ? commaSuggestions(materialSupplier.get(), last) : List.of();
                case "items", "players" -> sender.hasPermission("anvileye.scan") ? commaSuggestions(itemSupplier.get(), last) : List.of();
                case "health", "audit" -> sender.hasPermission("anvileye.scan") ? filter(List.of("all"), last) : List.of();
                case "entities" -> List.of();
                case "offline" -> sender.hasPermission("anvileye.scan")
                        ? filter(List.of("audit", "blocks", "entities", "health", "items", "lag", "players"), last)
                        : List.of();
                case "export" -> sender.hasPermission("anvileye.export") ? filter(List.of("json", "csv"), last) : List.of();
                case "diff", "clusters", "heatmap" -> filter(plugin.scans().historyIds(), last);
                case "watch" -> sender.hasPermission("anvileye.admin") ? filter(List.of("status", "on", "off", "now"), last) : List.of();
                default -> List.of();
            };
        }
        if (args.length == 3 && sub.equals("offline")) {
            if (!sender.hasPermission("anvileye.scan")) return List.of();
            return switch (args[1].toLowerCase(Locale.ROOT)) {
                case "blocks" -> commaSuggestions(materialSupplier.get(), last);
                case "items", "players" -> commaSuggestions(itemSupplier.get(), last);
                case "entities", "lag", "health", "audit" -> filter(List.of("all"), last);
                default -> List.of();
            };
        }
        if (args.length == 3 && sub.equals("diff")) {
            return filter(plugin.scans().historyIds(), last);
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

    private static List<String> itemNames() {
        List<String> out = new ArrayList<>();
        for (Material m : Material.values()) {
            if (m.isItem() && !m.isLegacy()) out.add(m.getKey().toString());
        }
        return out;
    }

    private static List<String> entityNames() {
        List<String> out = new ArrayList<>();
        for (EntityType t : EntityType.values()) {
            if (t != EntityType.UNKNOWN) out.add(t.name().toLowerCase(Locale.ROOT));
        }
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
        Integer yMin, yMax, atX, atZ, minCount, bloatKb;
        boolean export, allWorlds, offline, save, includePlayers, noPlayers;
        String entityType, error;
    }
}
