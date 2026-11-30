package com.agustin.rustscan;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Locale;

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
        String os = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
        String arch = System.getProperty("os.arch", "").toLowerCase(Locale.ROOT);

        String baseName;
        String ext;
        String resource;
        if (os.contains("linux") && (arch.equals("amd64") || arch.equals("x86_64"))) {
            baseName = "libscancore";
            ext = ".so";
            resource = "/native/linux-x86_64/libscancore.so";
        } else if (os.contains("linux") && (arch.equals("aarch64") || arch.equals("arm64"))) {
            baseName = "libscancore";
            ext = ".so";
            resource = "/native/linux-aarch64/libscancore.so";
        } else if (os.contains("windows") && (arch.equals("amd64") || arch.equals("x86_64"))) {
            baseName = "scancore";
            ext = ".dll";
            resource = "/native/windows-x86_64/scancore.dll";
        } else if (os.contains("mac") && (arch.equals("aarch64") || arch.equals("arm64"))) {
            baseName = "libscancore";
            ext = ".dylib";
            resource = "/native/macos-aarch64/libscancore.dylib";
        } else if (os.contains("mac")) {
            baseName = "libscancore";
            ext = ".dylib";
            resource = "/native/macos-x86_64/libscancore.dylib";
        } else {
            throw new IllegalStateException("Plataforma no soportada: " + os + "/" + arch);
        }

        try (InputStream in = NativeBridge.class.getResourceAsStream(resource)) {
            if (in == null) {
                throw new IllegalStateException("Librería nativa no empaquetada: " + resource);
            }
            byte[] libBytes = in.readAllBytes();
            String hash8 = shortSha256(libBytes);
            Path dir = nativeDir != null ? nativeDir : Path.of("plugins", "RustScan", "native");
            Files.createDirectories(dir);
            // Nombre versionado por hash evita AccessDeniedException en Windows cuando la DLL está cargada.
            Path target = dir.resolve(baseName + "-" + hash8 + ext);
            if (!Files.isRegularFile(target) || Files.size(target) != libBytes.length) {
                Path tmp = Files.createTempFile(dir, baseName + "-", ext + ".tmp");
                try {
                    Files.write(tmp, libBytes);
                    Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING);
                } catch (IOException moveErr) {
                    Files.deleteIfExists(tmp);
                    if (!Files.isRegularFile(target)) throw moveErr;
                }
            }
            // Limpiar versiones antiguas de la librería nativa (ej. tras actualizar el plugin)
            try (var stream = Files.list(dir)) {
                stream.filter(p -> !p.equals(target))
                        .filter(p -> {
                            String fn = p.getFileName().toString();
                            return fn.startsWith(baseName + "-") && fn.endsWith(ext);
                        })
                        .forEach(old -> {
                            try { Files.deleteIfExists(old); } catch (IOException ignored) {}
                        });
            } catch (IOException ignored) {}
            loadedPath = target.toAbsolutePath().toString();
            try {
                System.load(loadedPath);
            } catch (UnsatisfiedLinkError ule) {
                if (os.contains("linux") && isMuslLinux()) {
                    throw new IllegalStateException(
                            "Alpine/musl Linux no está soportado por la librería nativa RustScan (requiere glibc 2.34+, p. ej. Debian/Ubuntu).",
                            ule);
                }
                throw ule;
            }
            loaded = true;
        } catch (IOException e) {
            throw new IllegalStateException("No se pudo extraer la librería Rust", e);
        }
    }

    private static boolean isMuslLinux() {
        try (var stream = Files.list(Path.of("/lib"))) {
            return stream.anyMatch(p -> p.getFileName().toString().startsWith("ld-musl-"));
        } catch (IOException | RuntimeException e) {
            return false;
        }
    }

    private static String shortSha256(byte[] data) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(data);
            StringBuilder sb = new StringBuilder(8);
            for (int i = 0; i < 4; i++) {
                sb.append(String.format(Locale.ROOT, "%02x", digest[i]));
            }
            return sb.toString();
        } catch (NoSuchAlgorithmException e) {
            return Integer.toHexString(data.length);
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
