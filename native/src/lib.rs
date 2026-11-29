mod analysis;
mod anvil;
mod exporter;
mod history;
mod metrics;
mod model;
mod nbt;
mod scanner;
mod state;
mod watch;
mod web;
mod webhook;

use jni::objects::{JClass, JIntArray, JString};
use jni::sys::{jboolean, jdouble, jint, jlong, jstring};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn to_java_string(env: &mut JNIEnv, s: String) -> jstring {
    // Especificación JNI: nunca invocar NewStringUTF con una excepción Java pendiente.
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn read_str(env: &mut JNIEnv, s: &JString) -> Result<String, String> {
    if s.is_null() {
        return Ok(String::new());
    }
    env.get_string(s)
        .map(|js| js.to_string_lossy().into_owned())
        .map_err(|e| format!("string JNI: {e}"))
}

fn err_line(msg: impl Into<String>) -> String {
    format!(
        "ERR\t1\t{}",
        msg.into().replace(['\t', '\n', '\r'], " ")
    )
}

fn guarded<F>(env: &mut JNIEnv, label: &str, f: F) -> jstring
where
    F: FnOnce(&mut JNIEnv) -> Result<String, String>,
{
    let out = match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => err_line(e),
        Err(_) => err_line(format!("panic en {label}")),
    };
    to_java_string(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_version(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    to_java_string(&mut env, env!("CARGO_PKG_VERSION").to_string())
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_init(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    config_tsv: JString,
) -> jstring {
    guarded(&mut env, "init", |env| {
        let dir = read_str(env, &data_dir)?;
        let cfg = read_str(env, &config_tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.init(&dir, &cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_configure(
    mut env: JNIEnv,
    _class: JClass,
    config_tsv: JString,
) -> jstring {
    guarded(&mut env, "configure", |env| {
        let cfg = read_str(env, &config_tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.reconfigure(&cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_shutdown(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "shutdown", |_| {
        anvil::cancel_active();
        let mut eng = state::engine().lock().unwrap_or_else(|e| e.into_inner());
        eng.shutdown();
        Ok("OK\n".to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_beginScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_type: JString,
    target_label: JString,
    worlds_csv: JString,
    radius: jint,
    total_chunks: jint,
) -> jstring {
    guarded(&mut env, "beginScan", |env| {
        let st = read_str(env, &scan_type)?;
        let tl = read_str(env, &target_label)?;
        let wc = read_str(env, &worlds_csv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.begin_scan(st, tl, &wc, radius, total_chunks))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_recordEmptyChunks(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "recordEmptyChunks", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let n = eng.record_empty_chunks(&id, &text)?;
        Ok(format!("OK\t{n}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedBlockSection(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    world: JString,
    chunk_x: jint,
    chunk_z: jint,
    ids: JIntArray,
    targets: JIntArray,
    min_y: jint,
    height: jint,
    ox: jdouble,
    oy: jdouble,
    oz: jdouble,
    mark_done: jboolean,
    empty_sections: jlong,
) -> jstring {
    guarded(&mut env, "feedBlockSection", |env| {
        let id = read_str(env, &scan_id)?;
        let w = read_str(env, &world)?;

        let id_buf = if ids.is_null() {
            Vec::new()
        } else {
            let raw_len = env
                .get_array_length(&ids)
                .map_err(|e| format!("array len: {e}"))?;
            let len = usize::try_from(raw_len)
                .map_err(|_| format!("array len inválido: {raw_len}"))?;
            if len == 0 {
                Vec::new()
            } else {
                if height <= 0 || height > 4096 {
                    return Err(format!("height inválido: {height}"));
                }
                let expected_len = 256usize
                    .checked_mul(height as usize)
                    .ok_or_else(|| "overflow en tamaño de sección".to_string())?;
                if len != expected_len {
                    return Err(format!(
                        "longitud de sección ({len}) no coincide con 256*height ({expected_len})"
                    ));
                }
                let mut b = Vec::new();
                b.try_reserve_exact(len)
                    .map_err(|_| format!("sin memoria para sección de {len} bloques"))?;
                b.resize(len, 0i32);
                env.get_int_array_region(&ids, 0, &mut b)
                    .map_err(|e| format!("array read: {e}"))?;
                b
            }
        };

        let target_buf = if targets.is_null() {
            Vec::new()
        } else {
            let raw_tlen = env
                .get_array_length(&targets)
                .map_err(|e| format!("targets len: {e}"))?;
            let tlen = usize::try_from(raw_tlen)
                .map_err(|_| format!("targets len inválido: {raw_tlen}"))?;
            if tlen > 4096 {
                return Err(format!("demasiados targets: {tlen}"));
            }
            let mut tb = Vec::new();
            tb.try_reserve_exact(tlen)
                .map_err(|_| "sin memoria para targets".to_string())?;
            tb.resize(tlen, 0i32);
            if tlen > 0 {
                env.get_int_array_region(&targets, 0, &mut tb)
                    .map_err(|e| format!("targets read: {e}"))?;
            }
            tb
        };

        // Escaneo CPU puro fuera del mutex ENGINE para no bloquear al hilo principal.
        let matched = if id_buf.is_empty() {
            scanner::BlockMatch {
                count: 0,
                nearest: None,
            }
        } else {
            scanner::scan_block_ids(
                &id_buf,
                &target_buf,
                chunk_x,
                chunk_z,
                min_y,
                height,
                ox,
                oy,
                oz,
            )?
        };

        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.apply_block_section_match(
            &id,
            &w,
            chunk_x,
            chunk_z,
            matched,
            mark_done != 0,
            empty_sections,
        )?;
        Ok("OK".to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedTiles(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "feedTiles", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let scanned = eng.feed_tiles(&id, &text)?;
        Ok(format!("OK\t{scanned}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_feedStats(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    tsv: JString,
) -> jstring {
    guarded(&mut env, "feedStats", |env| {
        let id = read_str(env, &scan_id)?;
        let text = read_str(env, &tsv)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let scanned = eng.feed_stats(&id, &text)?;
        Ok(format!("OK\t{scanned}"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_finishScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    duration_ms: jlong,
    skipped_chunks: jint,
    palette_skipped: jint,
    cancelled: jboolean,
    auto_export: jboolean,
    is_watch: jboolean,
    manual_watch: jboolean,
) -> jstring {
    guarded(&mut env, "finishScan", |env| {
        let id = read_str(env, &scan_id)?;
        let (mut out, pending_http) = {
            let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
            eng.finish_scan_deferred(
                &id,
                duration_ms,
                skipped_chunks,
                palette_skipped,
                cancelled != 0,
                auto_export != 0,
                is_watch != 0,
                manual_watch != 0,
            )?
        };
        // I/O HTTP del webhook fuera del mutex global ENGINE (nunca bloquea el tick de Paper).
        if let Some((url, payload)) = pending_http {
            out.push_str(&webhook::format_http_delivery(&url, &payload));
        }
        Ok(out)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_exportScan(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    format: JString,
) -> jstring {
    guarded(&mut env, "exportScan", |env| {
        let id = read_str(env, &scan_id)?;
        let fmt = read_str(env, &format)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.export_scan(&id, &fmt)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHistory(
    mut env: JNIEnv,
    _class: JClass,
    limit: jint,
) -> jstring {
    guarded(&mut env, "getHistory", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.history.format_history_lines(limit.max(1) as usize))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHistoryIds(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "getHistoryIds", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.history.ids().join("\n"))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_diffScans(
    mut env: JNIEnv,
    _class: JClass,
    id_a: JString,
    id_b: JString,
) -> jstring {
    guarded(&mut env, "diffScans", |env| {
        let a = read_str(env, &id_a)?;
        let b = read_str(env, &id_b)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.diff_scans(&a, &b)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getClusters(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
) -> jstring {
    guarded(&mut env, "getClusters", |env| {
        let id = read_str(env, &scan_id)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.get_clusters(&id)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_getHeatmap(
    mut env: JNIEnv,
    _class: JClass,
    scan_id: JString,
    world: JString,
) -> jstring {
    guarded(&mut env, "getHeatmap", |env| {
        let id = read_str(env, &scan_id)?;
        let w = read_str(env, &world)?;
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        eng.get_heatmap(&id, &w)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_watchStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "watchStatus", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.watch.format_status(&eng.config))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_watchSetEnabled(
    mut env: JNIEnv,
    _class: JClass,
    enabled: jboolean,
) -> jstring {
    guarded(&mut env, "watchSetEnabled", |_| {
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        let cfg = eng.config.clone();
        Ok(eng.watch.set_enabled(enabled != 0, &cfg))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_metricsStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "metricsStatus", |_| {
        let eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.metrics.format_status())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_updateServerMetrics(
    _env: JNIEnv,
    _class: JClass,
    tps: jdouble,
    mspt: jdouble,
) {
    // Lock-free sobre atómicos globales: el main thread de Paper jamás se bloquea esperando ENGINE.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        metrics::store_live_server_sample(tps, mspt);
        if let Ok(eng) = state::engine().try_lock() {
            eng.metrics.update_server(tps, mspt);
        }
    }));
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_runOfflineScan(
    mut env: JNIEnv,
    _class: JClass,
    request_tsv: JString,
) -> jstring {
    guarded(&mut env, "runOfflineScan", |env| {
        let req_str = read_str(env, &request_tsv)?;
        let req = anvil::OfflineRequest::parse_tsv(&req_str)?;
        let (cfg, scan_id) = {
            let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
            (eng.config.clone(), eng.next_scan_id())
        };
        let outcome = anvil::run_offline_scan(&req, &cfg, scan_id)?;
        let mut eng = state::engine().lock().map_err(|_| "lock envenenado")?;
        Ok(eng.finish_offline(outcome))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_offlineProgress(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "offlineProgress", |_| {
        Ok(anvil::progress_text().unwrap_or_default())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_example_rustscan_NativeBridge_cancelOfflineScan(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, "cancelOfflineScan", |_| {
        Ok(if anvil::cancel_active() {
            "OK\t1".to_string()
        } else {
            "OK\t0".to_string()
        })
    })
}

#[cfg(test)]
mod tests;
