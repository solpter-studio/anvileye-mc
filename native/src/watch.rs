use crate::analysis;
use crate::metrics::MetricsRuntime;
use crate::model::{clean_tsv, now_millis, ChunkRecord, EngineConfig, ScanRecord};
use crate::webhook;

/// Estado y lógica de evaluación del monitor de lag, ejecutado en Rust.
#[derive(Default)]
pub struct WatchEngine {
    pub enabled: bool,
    pub previous_watch: Option<ScanRecord>,
    pub last_alert_ms: u64,
    pub runs_completed: u64,
    pub alerts_fired: u64,
}

impl WatchEngine {
    pub fn apply_config(&mut self, cfg: &EngineConfig) {
        self.enabled = cfg.watch_enabled;
    }

    pub fn set_enabled(&mut self, enabled: bool, cfg: &EngineConfig) -> String {
        self.enabled = enabled;
        if enabled {
            format!(
                "OK\nLINE\t§a[RustScan] Watch activado §7(cada {}s, umbral lag {:.1}, delta +{:.1})\n",
                cfg.watch_interval_seconds, cfg.watch_lag_threshold, cfg.watch_delta_threshold
            )
        } else {
            "OK\nLINE\t§e[RustScan] Watch desactivado.\n".to_string()
        }
    }

    pub fn format_status(&self, cfg: &EngineConfig) -> String {
        let mut out = String::from("OK\n");
        let state_str = if self.enabled {
            "§aACTIVO"
        } else {
            "§7inactivo"
        };
        out.push_str(&format!(
            "LINE\t§b[RustScan] §fWatch: {} §7· cada {}s · radio {}\n",
            state_str, cfg.watch_interval_seconds, cfg.watch_radius
        ));
        out.push_str(&format!(
            "LINE\t§7Umbrales: lag >= §f{:.1} §7· delta >= §f+{:.1} §7· cooldown {}s · webhook: {}\n",
            cfg.watch_lag_threshold,
            cfg.watch_delta_threshold,
            cfg.watch_cooldown_seconds,
            if cfg.watch_webhook_url.is_empty() {
                "no"
            } else {
                "sí"
            }
        ));
        let last_id = self
            .previous_watch
            .as_ref()
            .map(|r| format!(" §7· último id: §f{}", r.scan_id))
            .unwrap_or_default();
        out.push_str(&format!(
            "LINE\t§7Rondas: §f{} §7· alertas: §f{}{}\n",
            self.runs_completed, self.alerts_fired, last_id
        ));
        out
    }

    /// Evalúa una ronda de watch contra umbrales + diff en Rust, actualiza
    /// métricas y dispara webhook HTTP (o entrega payload HTTPS si corresponde).
    pub fn evaluate(
        &mut self,
        result: &ScanRecord,
        cfg: &EngineConfig,
        metrics: &MetricsRuntime,
        manual: bool,
    ) -> String {
        self.runs_completed += 1;

        let previous = self.previous_watch.replace(result.clone());
        let hotspot = result
            .chunks
            .iter()
            .filter(|c| c.score > 0.0)
            .max_by(|a, b| {
                a.score
                    .partial_cmp(&b.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .cloned();

        let spike = previous.as_ref().and_then(|prev| {
            let diff = analysis::diff_records(prev, result).ok()?;
            diff.chunk_deltas
                .into_iter()
                .filter(|d| d.delta > 0.0)
                .max_by(|a, b| {
                    a.delta
                        .partial_cmp(&b.delta)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });

        let threshold_hit = hotspot
            .as_ref()
            .is_some_and(|h| h.score >= cfg.watch_lag_threshold);
        let delta_hit = spike
            .as_ref()
            .is_some_and(|s| s.delta >= cfg.watch_delta_threshold);

        if !threshold_hit && !delta_hit {
            metrics.record_watch(result, false);
            if manual {
                let info = match hotspot {
                    None => "sin actividad".to_string(),
                    Some(h) => format!("máx {:.1} en {} [{},{}]", h.score, h.world, h.x, h.z),
                };
                return format!(
                    "OK\nLINE\t§a[RustScan] Watch OK §7({}, id {})\n",
                    info, result.scan_id
                );
            }
            return "OK\n".to_string();
        }

        let now = now_millis();
        if !manual
            && cfg.watch_cooldown_seconds > 0
            && now.saturating_sub(self.last_alert_ms)
                < (cfg.watch_cooldown_seconds as u64).saturating_mul(1000)
        {
            metrics.record_watch(result, false);
            return "OK\n".to_string();
        }

        self.last_alert_ms = now;
        self.alerts_fired += 1;
        metrics.record_watch(result, true);

        let (alert_type, headline, focus, delta_score): (&str, String, Option<ChunkRecord>, Option<f64>) =
            if delta_hit {
                let s = spike.unwrap();
                let at = if threshold_hit {
                    "lag_threshold_and_spike"
                } else {
                    "lag_spike"
                };
                let chunk_focus = result
                    .chunks
                    .iter()
                    .find(|c| c.world == s.world && c.x == s.x && c.z == s.z)
                    .cloned()
                    .or(hotspot);
                let prev_id = previous.as_ref().map(|p| p.scan_id.as_str()).unwrap_or("-");
                let msg = format!(
                    "[RustScan ALERTA] Pico de lag +{:.1} en {} [{},{}] ({:.1} -> {:.1}, diff {} -> {})",
                    s.delta, s.world, s.x, s.z, s.before, s.after, prev_id, result.scan_id
                );
                (at, msg, chunk_focus, Some(s.delta))
            } else {
                let h = hotspot.unwrap();
                let msg = format!(
                    "[RustScan ALERTA] Umbral de lag superado en {} [{},{}]: {:.1} >= {:.1} (ent {}, tiles {}, hoppers {}, spawners {})",
                    h.world,
                    h.x,
                    h.z,
                    h.score,
                    cfg.watch_lag_threshold,
                    h.entities,
                    h.tiles,
                    h.hoppers,
                    h.spawners
                );
                ("lag_threshold", msg, Some(h), None)
            };

        let mut out = String::from("OK\n");
        let clean_headline = clean_tsv(&headline);
        match &focus {
            Some(f) => out.push_str(&format!(
                "ALERT\t{}\t{}\t{}\t{}\n",
                clean_tsv(&f.world),
                f.x,
                f.z,
                clean_headline
            )),
            None => out.push_str(&format!("ALERT\t\t0\t0\t{}\n", clean_headline)),
        }

        if !cfg.watch_webhook_url.is_empty() {
            let payload = webhook::build_alert_payload(
                alert_type,
                &clean_headline,
                result,
                focus.as_ref(),
                delta_score,
            );
            if cfg.watch_webhook_url.starts_with("http://") {
                match webhook::send_http_post(&cfg.watch_webhook_url, &payload) {
                    Ok(code) if (200..300).contains(&code) => {
                        out.push_str(&format!("INFO\tWebhook enviado (HTTP {code})\n"));
                    }
                    Ok(code) => {
                        out.push_str(&format!("WARN\tWebhook respondió HTTP {code}\n"));
                    }
                    Err(e) => {
                        out.push_str(&format!("WARN\tWebhook falló: {}\n", clean_tsv(&e)));
                    }
                }
            } else if cfg.watch_webhook_url.starts_with("https://") {
                out.push_str(&format!(
                    "HTTPS_WEBHOOK\t{}\t{}\n",
                    clean_tsv(&cfg.watch_webhook_url),
                    clean_tsv(&payload)
                ));
            } else {
                out.push_str("WARN\twatch.webhook-url debe comenzar con http:// o https://\n");
            }
        }

        out
    }
}
