package com.example.rustscan;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/**
 * Puente JNI con el núcleo Rust. La librería viaja dentro del JAR y se extrae
 * a plugins/RustScan/native/ antes de cargarla con System.load().
 */
public final class NativeBridge {

    private static boolean loaded = false;
    private static String loadedPath = "";

    private NativeBridge() {
    }

    public static synchronized void load() {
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
            throw new IllegalStateException(
                    "Plataforma no soportada por esta build: " + os + "/" + arch);
        }

        try (InputStream in = NativeBridge.class.getResourceAsStream(resource)) {
            if (in == null) {
                throw new IllegalStateException(
                        "La librería nativa no está empaquetada en el JAR: " + resource);
            }

            Path dir = Path.of("plugins", "RustScan", "native");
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

    /**
     * Cuenta las coincidencias de uno o más targetIds en un chunk o sección.
     * Layout del array: indice = (y - minY) * 256 + z * 16 + x.
     *
     * @return "OK\tcount\tx\ty\tz\tdistance" o "ERR\tcode\tmessage"
     */
    public static native String scanChunk(
            int[] blockIds,
            int[] targetIds,
            int chunkX,
            int chunkZ,
            int minY,
            int height,
            double originX,
            double originY,
            double originZ);

    /**
     * Analiza un lote de chunks en formato TSV.
     */
    public static native String analyzeChunks(String input);

    /**
     * Procesa un lote de tile entities ya localizadas por Bukkit.
     * Entrada: CHUNK target cx cz ox oy oz, seguido de TILE x y z.
     * Salida: OK total nearestTarget nx ny nz distance + líneas CHUNK target cx cz count.
     */
    public static native String scanTiles(String input);

    /**
     * Compara dos escaneos (A vs B) en formato TSV y calcula deltas por tipo y chunk.
     */
    public static native String diffScans(String input);

    /**
     * Agrupa chunks activos adyacentes en clusters espaciales (granjas multi-chunk).
     */
    public static native String findClusters(String input);

    /**
     * Genera un mapa de calor 2D de los chunks escaneados de un mundo.
     */
    public static native String renderHeatmap(String input);
}
