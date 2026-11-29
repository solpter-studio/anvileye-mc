package com.example.rustscan;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;
import java.util.Map;

/** Exporta el último resultado a JSON o CSV. */
public final class Exporter {

    private Exporter() {
    }

    public static Path export(ScanResult result, String format, RustScanPlugin plugin) throws IOException {
        String fmt = format == null ? "json" : format.toLowerCase(Locale.ROOT);
        Path dir = plugin.getDataFolder().toPath()
                .resolve(plugin.getConfig().getString("export.directory", "exports"));
        Files.createDirectories(dir);

        String extension = fmt.equals("csv") ? "csv" : "json";
        Path file = dir.resolve(result.scanId + "-" + result.type + "." + extension);

        if (extension.equals("csv")) {
            Files.writeString(file, toCsv(result));
        } else {
            Files.writeString(file, toJson(result));
        }
        return file;
    }

    private static String toJson(ScanResult r) {
        StringBuilder sb = new StringBuilder(512);
        sb.append('{');
        sb.append("\"scanId\":\"").append(escape(r.scanId)).append("\",");
        sb.append("\"type\":\"").append(escape(r.type)).append("\",");
        sb.append("\"target\":\"").append(escape(r.targetLabel)).append("\",");
        sb.append("\"timestampMs\":").append(r.timestampMs).append(',');
        sb.append("\"world\":\"").append(escape(r.world)).append("\",");
        sb.append("\"worlds\":[");
        for (int i = 0; i < r.worlds.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            sb.append('"').append(escape(r.worlds.get(i))).append('"');
        }
        sb.append("],");
        sb.append("\"radius\":").append(r.radius).append(',');
        sb.append("\"chunksScanned\":").append(r.chunksScanned).append(',');
        sb.append("\"chunksSkipped\":").append(r.chunksSkipped).append(',');
        sb.append("\"durationMs\":").append(r.durationMs).append(',');
        sb.append("\"total\":").append(r.total).append(',');

        sb.append("\"nearest\":");
        if (r.nearest == null) {
            sb.append("null");
        } else {
            sb.append("{\"x\":").append(r.nearest.getBlockX())
                    .append(",\"y\":").append(r.nearest.getBlockY())
                    .append(",\"z\":").append(r.nearest.getBlockZ())
                    .append('}');
        }
        sb.append(',');

        appendMap(sb, "entityTotals", r.entityTotals);
        sb.append(',');
        appendMap(sb, "tileTotals", r.tileTotals);
        sb.append(',');

        sb.append("\"chunks\":[");
        for (int i = 0; i < r.chunks.size(); i++) {
            ChunkResult c = r.chunks.get(i);
            if (i > 0) {
                sb.append(',');
            }
            sb.append("{\"world\":\"").append(escape(c.world)).append('"')
                    .append(",\"chunkX\":").append(c.x)
                    .append(",\"chunkZ\":").append(c.z)
                    .append(",\"count\":").append(c.count)
                    .append(",\"score\":").append(String.format(Locale.ROOT, "%.2f", c.score))
                    .append(",\"entities\":").append(c.entities)
                    .append(",\"tiles\":").append(c.tiles)
                    .append(",\"hoppers\":").append(c.hoppers)
                    .append(",\"spawners\":").append(c.spawners)
                    .append('}');
        }
        sb.append("]}");
        return sb.toString();
    }

    private static void appendMap(StringBuilder sb, String name, Map<String, Long> map) {
        sb.append('"').append(name).append("\":{");
        boolean first = true;
        for (Map.Entry<String, Long> e : map.entrySet()) {
            if (!first) {
                sb.append(',');
            }
            first = false;
            sb.append('"').append(escape(e.getKey())).append("\":").append(e.getValue());
        }
        sb.append('}');
    }

    private static String toCsv(ScanResult r) {
        StringBuilder sb = new StringBuilder(256);
        sb.append("world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners\n");
        for (ChunkResult c : r.chunks) {
            sb.append(csv(c.world)).append(',')
                    .append(c.x).append(',')
                    .append(c.z).append(',')
                    .append(c.count).append(',')
                    .append(String.format(Locale.ROOT, "%.2f", c.score)).append(',')
                    .append(c.entities).append(',')
                    .append(c.tiles).append(',')
                    .append(c.hoppers).append(',')
                    .append(c.spawners).append('\n');
        }
        return sb.toString();
    }

    private static String csv(String s) {
        if (s.indexOf(',') >= 0 || s.indexOf('"') >= 0
                || s.indexOf('\n') >= 0 || s.indexOf('\r') >= 0) {
            return '"' + s.replace("\"", "\"\"") + '"';
        }
        return s;
    }

    private static String escape(String s) {
        StringBuilder out = new StringBuilder(s.length() + 8);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\"");
                case '\\' -> out.append("\\\\");
                case '\n' -> out.append("\\n");
                case '\r' -> out.append("\\r");
                case '\t' -> out.append("\\t");
                default -> out.append(c);
            }
        }
        return out.toString();
    }
}
