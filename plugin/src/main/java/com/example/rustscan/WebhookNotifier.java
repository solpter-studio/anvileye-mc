package com.example.rustscan;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
import java.util.Locale;

/** Envía alertas JSON de forma asíncrona a un webhook HTTP (Discord, Slack o genérico). */
public final class WebhookNotifier {

    private final RustScanPlugin plugin;
    private final HttpClient client;

    public WebhookNotifier(RustScanPlugin plugin) {
        this.plugin = plugin;
        this.client = HttpClient.newBuilder()
                .connectTimeout(Duration.ofSeconds(4))
                .build();
    }

    public void sendAlert(
            String url,
            String alertType,
            String summary,
            ScanResult result,
            ChunkResult hotspot,
            Double deltaScore) {
        if (url == null || url.isBlank()) {
            return;
        }

        URI uri;
        try {
            uri = URI.create(url.trim());
        } catch (IllegalArgumentException e) {
            plugin.getLogger().warning("watch.webhook-url inválida: " + e.getMessage());
            return;
        }

        String json = buildPayload(alertType, summary, result, hotspot, deltaScore);
        HttpRequest request = HttpRequest.newBuilder(uri)
                .timeout(Duration.ofSeconds(5))
                .header("Content-Type", "application/json")
                .header("User-Agent", "RustScan/0.4.0")
                .POST(HttpRequest.BodyPublishers.ofString(json))
                .build();

        client.sendAsync(request, HttpResponse.BodyHandlers.discarding())
                .whenComplete((resp, err) -> {
                    if (err != null) {
                        plugin.getLogger().warning("Webhook falló: " + err.getMessage());
                    } else if (resp.statusCode() < 200 || resp.statusCode() >= 300) {
                        plugin.getLogger().warning("Webhook respondió HTTP " + resp.statusCode());
                    } else {
                        plugin.getLogger().info("Webhook enviado (HTTP " + resp.statusCode() + ")");
                    }
                });
    }

    static String buildPayload(
            String alertType,
            String summary,
            ScanResult result,
            ChunkResult hotspot,
            Double deltaScore) {
        StringBuilder sb = new StringBuilder(384);
        sb.append('{');
        sb.append("\"content\":\"").append(escape(summary)).append("\",");
        sb.append("\"source\":\"RustScan\",");
        sb.append("\"alertType\":\"").append(escape(alertType)).append("\",");
        sb.append("\"scanId\":\"").append(escape(result.scanId)).append("\",");
        sb.append("\"worlds\":[");
        for (int i = 0; i < result.worlds.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            sb.append('"').append(escape(result.worlds.get(i))).append('"');
        }
        sb.append("],");
        sb.append("\"totalEntities\":").append(result.total).append(',');
        sb.append("\"chunksScanned\":").append(result.chunksScanned).append(',');
        if (deltaScore != null) {
            sb.append("\"deltaScore\":").append(String.format(Locale.ROOT, "%.2f", deltaScore)).append(',');
        }
        sb.append("\"hotspot\":");
        if (hotspot == null) {
            sb.append("null");
        } else {
            sb.append("{\"world\":\"").append(escape(hotspot.world))
                    .append("\",\"chunkX\":").append(hotspot.x)
                    .append(",\"chunkZ\":").append(hotspot.z)
                    .append(",\"score\":").append(String.format(Locale.ROOT, "%.2f", hotspot.score))
                    .append(",\"entities\":").append(hotspot.entities)
                    .append(",\"tiles\":").append(hotspot.tiles)
                    .append(",\"hoppers\":").append(hotspot.hoppers)
                    .append(",\"spawners\":").append(hotspot.spawners)
                    .append('}');
        }
        sb.append('}');
        return sb.toString();
    }

    private static String escape(String s) {
        if (s == null) {
            return "";
        }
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
