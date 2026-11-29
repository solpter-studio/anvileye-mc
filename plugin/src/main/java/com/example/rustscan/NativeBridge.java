package com.example.rustscan;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/** Puente JNI con el motor principal de RustScan escrito en Rust. */
public final class NativeBridge {

    private static boolean loaded = false;
    private static String loadedPath = "";

    private NativeBridge() {
    }

    public static synchronized void load() {
        load(Path.of("plugins", "RustScan", "native"));
    }

    public static synchronized void load(Path nativeDir) {
        if (loaded) {
            return;
        }
        String os = System.getProperty("os.name").toLowerCase();
        String arch = System.getProperty("os.arch").toLowerCase();

        String libName;
        String resource;
        if (os.contains("linux") && (arch.equals("amd64") || arch.equals("x86_64"))) {
            libName = "libscancore.so";
            resource = "/native/linux-x86_64/libscancore.so";
        } else if (os.contains("linux") && (arch.equals("aarch64") || arch.equals("arm64"))) {
            libName = "libscancore.so";
            resource = "/native/linux-aarch64/libscancore.so";
        } else if (os.contains("windows") && (arch.equals("amd64") || arch.equals("x86_64"))) {
            libName = "scancore.dll";
            resource = "/native/windows-x86_64/scancore.dll";
        } else if (os.contains("mac") && (arch.equals("aarch64") || arch.equals("arm64"))) {
            libName = "libscancore.dylib";
            resource = "/native/macos-aarch64/libscancore.dylib";
        } else if (os.contains("mac")) {
            libName = "libscancore.dylib";
            resource = "/native/macos-x86_64/libscancore.dylib";
        } else {
            throw new IllegalStateException("Plataforma no soportada: " + os + "/" + arch);
        }

        try (InputStream in = NativeBridge.class.getResourceAsStream(resource)) {
            if (in == null) {
                throw new IllegalStateException("Librería nativa no empaquetada: " + resource);
            }
            Path dir = nativeDir != null ? nativeDir : Path.of("plugins", "RustScan", "native");
            Files.createDirectories(dir);
            Path target = dir.resolve(libName);
            Files.copy(in, target, StandardCopyOption.REPLACE_EXISTING);
            loadedPath = target.toAbsolutePath().toString();
            System.load(loadedPath);
            loaded = true;
        } catch (IOException e) {
            throw new IllegalStateException("No se pudo extraer la librería Rust", e);
        }
    }

    public static String loadedPath() {
        return loadedPath;
    }

    public static native String version();
    public static native String init(String dataDir, String configTsv);
    public static native String configure(String configTsv);
    public static native String shutdown();

    public static native String beginScan(String type, String targetLabel, String worldsCsv, int radius, int totalChunks);
    public static native String recordEmptyChunks(String scanId, String tsv);
    public static native String feedBlockSection(
            String scanId, String world, int chunkX, int chunkZ,
            int[] blockIds, int[] targetIds, int minY, int height,
            double originX, double originY, double originZ,
            boolean markChunkDone, long emptySectionsSkipped);
    public static native String feedTiles(String scanId, String tsv);
    public static native String feedStats(String scanId, String tsv);
    public static native String finishScan(
            String scanId, long durationMs, int skippedChunks, int paletteSkipped,
            boolean cancelled, boolean autoExport, boolean isWatch, boolean manualWatch);

    public static native String exportScan(String scanId, String format);
    public static native String getHistory(int limit);
    public static native String getHistoryIds();
    public static native String diffScans(String idA, String idB);
    public static native String getClusters(String scanId);
    public static native String getHeatmap(String scanId, String world);
    public static native String watchStatus();
    public static native String watchSetEnabled(boolean enabled);
    public static native String metricsStatus();
    public static native void updateServerMetrics(double tps, double mspt);
    public static native String runOfflineScan(String requestTsv);
    public static native String offlineProgress();
    public static native String cancelOfflineScan();

    /** Interfaz interna para desacoplar las llamadas nativas en tests unitarios Java. */
    interface Backend {
        String beginScan(String type, String targetLabel, String worldsCsv, int radius, int totalChunks);
        String recordEmptyChunks(String scanId, String tsv);
        String feedBlockSection(
                String scanId, String world, int chunkX, int chunkZ,
                int[] blockIds, int[] targetIds, int minY, int height,
                double originX, double originY, double originZ,
                boolean markChunkDone, long emptySectionsSkipped);
        String feedTiles(String scanId, String tsv);
        String feedStats(String scanId, String tsv);
        String finishScan(
                String scanId, long durationMs, int skippedChunks, int paletteSkipped,
                boolean cancelled, boolean autoExport, boolean isWatch, boolean manualWatch);
        String getHistoryIds();
        String watchSetEnabled(boolean enabled);
        String runOfflineScan(String requestTsv);
        String offlineProgress();
        String cancelOfflineScan();
    }

    static final Backend DEFAULT = new Backend() {
        @Override public String beginScan(String t, String l, String w, int r, int tc) {
            return NativeBridge.beginScan(t, l, w, r, tc);
        }
        @Override public String recordEmptyChunks(String id, String tsv) {
            return NativeBridge.recordEmptyChunks(id, tsv);
        }
        @Override public String feedBlockSection(
                String id, String w, int cx, int cz, int[] ids, int[] targets,
                int minY, int h, double ox, double oy, double oz, boolean done, long empty) {
            return NativeBridge.feedBlockSection(id, w, cx, cz, ids, targets, minY, h, ox, oy, oz, done, empty);
        }
        @Override public String feedTiles(String id, String tsv) { return NativeBridge.feedTiles(id, tsv); }
        @Override public String feedStats(String id, String tsv) { return NativeBridge.feedStats(id, tsv); }
        @Override public String finishScan(String id, long d, int sk, int ps, boolean c, boolean ae, boolean w, boolean mw) {
            return NativeBridge.finishScan(id, d, sk, ps, c, ae, w, mw);
        }
        @Override public String getHistoryIds() { return NativeBridge.getHistoryIds(); }
        @Override public String watchSetEnabled(boolean enabled) { return NativeBridge.watchSetEnabled(enabled); }
        @Override public String runOfflineScan(String requestTsv) { return NativeBridge.runOfflineScan(requestTsv); }
        @Override public String offlineProgress() { return NativeBridge.offlineProgress(); }
        @Override public String cancelOfflineScan() { return NativeBridge.cancelOfflineScan(); }
    };
}
