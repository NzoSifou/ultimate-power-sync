#![windows_subsystem = "windows"]
//! Ultimate Power Sync — allume / éteint les écrans en DDC/CI au démarrage et à
//! l'arrêt du PC, et notifie Home Assistant.
//!
//! Usage :
//!   ultimate-power-sync.exe                 interface de configuration
//!   ultimate-power-sync.exe --on | --off    action immédiate (écrans + Home Assistant)
//!       [--no-ha]                           sans Home Assistant
//!       [--all]                             tous les écrans configurés, cochés ou non
//!   ultimate-power-sync.exe --list          liste les écrans détectés
//!   ultimate-power-sync.exe --install       installe le service (admin)
//!   ultimate-power-sync.exe --uninstall     désinstalle le service (admin)
//!
//! Usage interne : --service (lancé par Windows), --helper on|off (lancé par le service).

mod config;
mod ddc;
mod gui;
mod identify;
mod ui;
mod ha;
mod log;
mod service;
mod system;

use std::time::{Duration, Instant};

use config::{Action, Config};
use log::log;

fn attach_console() {
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);

    if args.is_empty() {
        if let Err(e) = gui::run() {
            log(&format!("Erreur de l'interface : {e}"));
        }
        return;
    }

    if has("--service") {
        if let Err(e) = service::run_dispatcher() {
            log(&format!("Impossible de démarrer en tant que service : {e}"));
        }
        return;
    }

    attach_console();

    let code = if has("--helper") {
        // Lancé par le service dans la session console.
        let action = if has("on") { Action::On } else { Action::Off };
        let cfg = Config::load();
        let t0 = Instant::now();
        let failures = ddc::run_action(&cfg, action, action == Action::On, true);
        log(&format!("Assistant {} terminé en {} ms ({failures} échec(s))", action.as_str(), t0.elapsed().as_millis()));
        failures as i32
    } else if has("--on") || has("--off") {
        let action = if has("--on") { Action::On } else { Action::Off };
        let cfg = Config::load();
        let t0 = Instant::now();
        let ha_cfg = cfg.home_assistant.clone();
        let ha = (!has("--no-ha")).then(|| {
            std::thread::spawn(move || ha::send(&ha_cfg, action, "manual", Duration::from_secs(3), 1, Duration::ZERO))
        });
        let failures = ddc::run_action(&cfg, action, false, !has("--all"));
        if let Some(h) = ha {
            let _ = h.join();
        }
        log(&format!("{} terminé en {} ms ({failures} échec(s))", action.as_str(), t0.elapsed().as_millis()));
        failures as i32
    } else if has("--list") {
        for (id, name) in ddc::list() {
            println!("{name}\t{id}");
        }
        0
    } else if has("--install") {
        report(service::install())
    } else if has("--uninstall") {
        report(service::uninstall())
    } else if has("--disable-fast-startup") {
        report(system::disable_fast_startup())
    } else {
        println!("Arguments inconnus : {args:?}. Voir --on, --off, --list, --install, --uninstall.");
        2
    };
    std::process::exit(code);
}

fn report(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            log(&format!("Erreur : {e}"));
            1
        }
    }
}
