//! Configuration persistée dans `C:\ProgramData\UltimatePowerSync\config.toml`.
//!
//! Le service tourne en compte SYSTEM : la config ne peut donc pas vivre dans le
//! profil utilisateur.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_DIR_NAME: &str = "UltimatePowerSync";

/// Dossier de données partagé (config + log).
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join(APP_DIR_NAME)
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub home_assistant: HomeAssistant,
    pub options: Options,
    pub monitors: Vec<MonitorConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeAssistant {
    pub enabled: bool,
    /// Ex. `http://homeassistant.local:8123`
    pub url: String,
    pub webhook_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Réagir aussi à la mise en veille / reprise (et donc au « démarrage rapide »).
    pub handle_sleep: bool,
    /// Délai entre deux commandes successives envoyées au même écran (mode compatibilité).
    pub command_delay_ms: u64,
    /// Temps maximal pendant lequel on attend que les écrans soient détectés au boot.
    pub wait_monitors_s: u64,
    /// Nombre maximal d'essais du webhook à l'allumage (réseau pas encore prêt au boot).
    pub webhook_attempts: u32,
    /// Pause entre deux essais du webhook (s).
    pub webhook_retry_interval_s: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorConfig {
    /// Identifiant matériel stable (instance PnP de l'écran).
    pub id: String,
    /// Nom lisible (informatif).
    pub name: String,
    pub on_boot: bool,
    pub on_shutdown: bool,
    /// Envoie 4 puis la valeur d'extinction (nécessaire sur certains écrans).
    pub compat: bool,
    /// Valeur VCP 0xD6 pour allumer (1 = On selon le standard MCCS).
    pub on_value: u32,
    /// Valeur VCP 0xD6 pour éteindre (5 = extinction complète, 4 = DPM off).
    pub off_value: u32,
}

impl Default for HomeAssistant {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "http://homeassistant.local:8123".into(),
            webhook_id: "pc-power".into(),
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            handle_sleep: true,
            command_delay_ms: 100,
            wait_monitors_s: 30,
            webhook_attempts: 10,
            webhook_retry_interval_s: 5,
        }
    }
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            on_boot: true,
            on_shutdown: true,
            compat: false,
            on_value: 1,
            off_value: 5,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            home_assistant: HomeAssistant::default(),
            options: Options::default(),
            monitors: Vec::new(),
        }
    }
}

impl Config {
    pub fn load() -> Config {
        match std::fs::read_to_string(config_path()) {
            Ok(s) => match toml::from_str(&s) {
                Ok(c) => c,
                Err(e) => {
                    crate::log::log(&format!("Config invalide, valeurs par défaut utilisées : {e}"));
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Écriture atomique : fichier temporaire puis renommage.
        let tmp = config_path().with_extension("toml.tmp");
        std::fs::write(&tmp, s).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, config_path()).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    On,
    Off,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::On => "on",
            Action::Off => "off",
        }
    }
}
