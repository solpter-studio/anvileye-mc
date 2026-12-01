package com.agustin.anvileye;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.nio.file.Path;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Smoke test real del puente JNI (sin mocks): carga la librería nativa compilada
 * (`libscancore.so` / `scancore.dll` / `libscancore.dylib`), verifica la versión
 * y ejecuta un ciclo completo init -> beginScan -> feedStats -> finishScan ->
 * history -> clusters -> heatmap -> export -> updateServerMetrics -> shutdown.
 */
class NativeBridgeSmokeTest {

    @Test
    void loadsRealNativeLibraryAndRunsFullJniLifecycle(@TempDir Path tempDir) {
        NativeBridge.load(tempDir.resolve("native"));
        assertFalse(NativeBridge.loadedPath().isEmpty());
        assertEquals("1.0.0", NativeBridge.version());

        Path dataDir = tempDir.resolve("data");
        String initOut = NativeBridge.init(
                dataDir.toAbsolutePath().toString(),
                "metrics_enabled\tfalse\nhistory_max_entries\t5\n");
        assertTrue(initOut.startsWith("OK"), initOut);

        try {
            String scanId = NativeBridge.beginScan("lag", "all", "world", 1, 2);
            assertNotNull(scanId);
            assertEquals(8, scanId.length(), "scanId=" + scanId);

            String feedOut = NativeBridge.feedStats(scanId,
                    "CHUNK\tworld\t0\t0\t12\t3\n"
                            + "ENTITY\tworld\t0\t0\tZOMBIE\t12\n"
                            + "TILE\tworld\t0\t0\tHOPPER\t3\n"
                            + "CHUNK\tworld\t1\t0\t4\t1\n");
            assertTrue(feedOut.startsWith("OK\t2"), feedOut);

            String finishOut = NativeBridge.finishScan(scanId, 42L, 0, 0, false, false, false, false);
            assertTrue(finishOut.startsWith("OK"), finishOut);
            assertTrue(finishOut.contains("Top chunks por lag"), finishOut);

            String histIds = NativeBridge.getHistoryIds();
            assertTrue(histIds.contains(scanId), histIds);

            String clusters = NativeBridge.getClusters(scanId);
            assertTrue(clusters.startsWith("OK"), clusters);

            String heatmap = NativeBridge.getHeatmap(scanId, "world");
            assertTrue(heatmap.startsWith("OK"), heatmap);
            assertTrue(heatmap.contains("HEADER\tworld\t"), heatmap);

            String exp = NativeBridge.exportScan(scanId, "json");
            assertTrue(exp.startsWith("OK"), exp);

            // Lock-free TPS/MSPT update no lanza excepción
            NativeBridge.updateServerMetrics(19.95, 4.2);

            // Validación de defensa JNI: array mismatch rechazado limpiamente sin panic/abort
            String badFeed = NativeBridge.feedBlockSection(
                    scanId, "world", 0, 0, new int[]{1, 2, 3}, new int[]{1},
                    0, 16, 0, 64, 0, true, 0L);
            assertTrue(badFeed.startsWith("ERR\t"), badFeed);
        } finally {
            String shut = NativeBridge.shutdown();
            assertTrue(shut.startsWith("OK"), shut);
        }
    }
}
