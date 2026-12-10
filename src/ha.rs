//! Notification de Home Assistant via webhook.
//!
//! POST `{url}/api/webhook/{webhook_id}` avec `{"state":"on|off","source":"...","host":"..."}`.

use std::time::{Duration, Instant};

use crate::config::{Action, HomeAssistant};
use crate::log::log;

fn webhook_url(ha: &HomeAssistant) -> String {
    format!("{}/api/webhook/{}", ha.url.trim().trim_end_matches('/'), ha.webhook_id.trim())
}

fn agent(timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .tls_config(tls)
        .build()
        .into()
}

/// Un seul essai.
pub fn send_once(ha: &HomeAssistant, action: Action, source: &str, timeout: Duration) -> Result<(), String> {
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let body = serde_json::json!({ "state": action.as_str(), "source": source, "host": host }).to_string();
    agent(timeout)
        .post(&webhook_url(ha))
        .content_type("application/json")
        .send(body.as_str())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Envoie le webhook avec au plus `attempts` essais, espacés de `interval`
/// (utile au boot quand le réseau n'est pas encore prêt).
pub fn send(ha: &HomeAssistant, action: Action, source: &str, per_try: Duration, attempts: u32, interval: Duration) -> bool {
    if !ha.enabled || ha.url.trim().is_empty() || ha.webhook_id.trim().is_empty() {
        return true;
    }
    let attempts = attempts.max(1);
    let t0 = Instant::now();
    for attempt in 1..=attempts {
        match send_once(ha, action, source, per_try) {
            Ok(()) => {
                log(&format!(
                    "Home Assistant : « {} » envoyé (source {source}), essai {attempt}/{attempts}, {} ms",
                    action.as_str(),
                    t0.elapsed().as_millis()
                ));
                return true;
            }
            Err(e) if attempt == attempts => {
                log(&format!("Home Assistant injoignable après {attempts} essai(s), abandon : {e}"));
            }
            Err(_) => {
                log("Home Assistant : réseau indisponible, nouvel essai…");
                std::thread::sleep(interval)
            }
        }
    }
    false
}
