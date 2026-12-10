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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub home_assistant: HomeAssistant,
    pub options: Options,
    pub monitors: Vec<MonitorConfig>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeAssistant {
    pub enabled: bool,
    /// Ex. `http://homeassistant.local:8123`
    pub url: String,
    pub webhook_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Réagir aussi à la mise en veille / reprise (et donc au « démarrage rapide »).
    pub handle_sleep: bool,
    /// Pause entre le 4 et le 5 envoyés à un même écran (mode d'extinction « 4 puis 5 »).
    pub command_delay_ms: u64,
    /// Temps maximal pendant lequel on attend que les écrans soient détectés au boot.
    pub wait_monitors_s: u64,
    /// Nombre maximal d'essais du webhook à l'allumage (réseau pas encore prêt au boot).
    pub webhook_attempts: u32,
    /// Pause entre deux essais du webhook (s).
    pub webhook_retry_interval_s: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorConfig {
    /// Identifiant matériel stable (instance PnP de l'écran).
    pub id: String,
    /// Nom lisible (informatif).
    pub name: String,
    pub on_boot: bool,
    pub on_shutdown: bool,
    /// Comment éteindre l'écran.
    pub off_mode: OffMode,
    /// Valeur VCP 0xD6 pour allumer (1 = On selon le standard MCCS).
    pub on_value: u32,
    /// Ancien réglage (case « compatibilité ») : lu pour migrer, jamais réécrit.
    #[serde(skip_serializing, rename = "compat")]
    pub legacy_compat: bool,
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
            off_mode: OffMode::Standard,
            on_value: 1,
            legacy_compat: false,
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
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(mut c) => {
                    // Migration : ancienne case « compatibilité » -> mode « 4 puis 5 ».
                    for m in &mut c.monitors {
                        if m.legacy_compat && m.off_mode == OffMode::Standard {
                            m.off_mode = OffMode::FourThenFive;
                        }
                        m.legacy_compat = false;
                    }
                    c
                }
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

/// Séquence envoyée (VCP 0xD6) pour éteindre un écran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffMode {
    /// Standard : 5 (extinction complète).
    #[default]
    Standard,
    /// Compatibilité 1 : 4 puis 5.
    FourThenFive,
    /// Compatibilité 2 : 4 seul (écrans pour lesquels 5 est dangereux).
    FourOnly,
}

impl OffMode {
    pub const ALL: [OffMode; 3] = [OffMode::Standard, OffMode::FourThenFive, OffMode::FourOnly];

    pub fn label(self) -> &'static str {
        match self {
            OffMode::Standard => "Extinction (5)",
            OffMode::FourThenFive => "Veille (4), puis extinction (5)",
            OffMode::FourOnly => "Veille (4) uniquement",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            OffMode::Standard => "Recommandé. Coupe l'écran entièrement.",
            OffMode::FourThenFive => "Pour les écrans qui ignorent l'extinction directe.",
            OffMode::FourOnly => "Pour les écrans que l'extinction (5) bloque.",
        }
    }

    pub fn values(self) -> &'static [u32] {
        match self {
            OffMode::Standard => &[5],
            OffMode::FourThenFive => &[4, 5],
            OffMode::FourOnly => &[4],
        }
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
