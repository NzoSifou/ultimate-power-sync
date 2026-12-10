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

/// Réessaie jusqu'à `retry_for` (utile au boot quand le réseau n'est pas prêt).
pub fn send(ha: &HomeAssistant, action: Action, source: &str, per_try: Duration, retry_for: Duration) -> bool {
    if !ha.enabled || ha.url.trim().is_empty() || ha.webhook_id.trim().is_empty() {
        return true;
    }
    let deadline = Instant::now() + retry_for;
    let mut attempt = 0;
    loop {
        attempt += 1;
        match send_once(ha, action, source, per_try) {
            Ok(()) => {
                log(&format!("Home Assistant notifié ({} / {source}), essai {attempt}", action.as_str()));
                return true;
            }
            Err(e) => {
                if Instant::now() >= deadline {
                    log(&format!("Home Assistant injoignable après {attempt} essai(s) : {e}"));
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1000));
            }
        }
    }
}
