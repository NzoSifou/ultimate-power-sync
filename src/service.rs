//! Service Windows « UltimatePowerSync ».
//!
//! - Démarrage automatique (non différé) : allume les écrans le plus tôt possible.
//! - PRESHUTDOWN : notifié uniquement à l'arrêt / redémarrage du PC (jamais à la
//!   fermeture de session) -> éteint les écrans.
//! - Veille / reprise (et « démarrage rapide ») : optionnel.
//!
//! Le service tourne dans la session 0, isolée de l'affichage. Les commandes
//! DDC/CI sont donc exécutées par une copie de l'exe lancée en SYSTEM dans la
//! session console (écran de connexion ou session ouverte).

use std::ffi::OsString;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID, WAIT_OBJECT_0};
use windows::Win32::Security::{
    AdjustTokenPrivileges, DuplicateTokenEx, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES,
    SE_PRIVILEGE_ENABLED, SE_TCB_NAME, SecurityImpersonation, SetTokenInformation,
    TOKEN_ALL_ACCESS, TOKEN_PRIVILEGES, TokenPrimary, TokenSessionId,
};
use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess,
    OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};
use windows_service::service::{
    PowerEventParam, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use crate::config::{Action, Config};
use crate::log::log;

pub const SERVICE_NAME: &str = "UltimatePowerSync";
const DISPLAY_NAME: &str = "Ultimate Power Sync";
const DESCRIPTION: &str = "Allume les écrans (DDC/CI) au démarrage du PC et les éteint à l'arrêt, et notifie Home Assistant.";
/// Argument passé au démarrage manuel (installation) : pas d'allumage dans ce cas.
const ARG_NO_BOOT: &str = "--no-boot-action";

define_windows_service!(ffi_service_main, service_main);

pub fn run_dispatcher() -> windows_service::Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

enum Event {
    Shutdown,
    Suspend(mpsc::Sender<()>),
    Resume,
    Stop,
}

fn service_main(args: Vec<OsString>) {
    if let Err(e) = run_service(args) {
        log(&format!("Erreur du service : {e}"));
    }
}

fn run_service(args: Vec<OsString>) -> windows_service::Result<()> {
    let (tx, rx) = mpsc::channel::<Event>();

    let handler = move |control| -> ServiceControlHandlerResult {
        match control {
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            ServiceControl::Preshutdown => {
                let _ = tx.send(Event::Shutdown);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Stop => {
                let _ = tx.send(Event::Stop);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(PowerEventParam::Suspend) => {
                // Windows n'attend que ~2 s : on bloque le temps de l'action, avec une limite.
                let (ack_tx, ack_rx) = mpsc::channel();
                if tx.send(Event::Suspend(ack_tx)).is_ok() {
                    let _ = ack_rx.recv_timeout(Duration::from_millis(1900));
                }
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(PowerEventParam::ResumeAutomatic) => {
                let _ = tx.send(Event::Resume);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(_) => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let status = service_control_handler::register(SERVICE_NAME, handler)?;
    let running = ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP
            | ServiceControlAccept::PRESHUTDOWN
            | ServiceControlAccept::POWER_EVENT,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    };
    status.set_service_status(running.clone())?;

    let skip_boot = args.iter().any(|a| a == ARG_NO_BOOT);
    if skip_boot {
        log("Service démarré manuellement (pas d'allumage).");
    } else {
        log("Service démarré (boot) : allumage des écrans.");
        std::thread::spawn(|| perform(Action::On, "boot"));
    }

    loop {
        match rx.recv() {
            Ok(Event::Resume) => {
                if Config::load().options.handle_sleep {
                    log("Reprise après veille / hibernation : allumage.");
                    std::thread::spawn(|| perform(Action::On, "resume"));
                }
            }
            Ok(Event::Suspend(ack)) => {
                if Config::load().options.handle_sleep {
                    log("Mise en veille / hibernation : extinction.");
                    perform(Action::Off, "suspend");
                }
                let _ = ack.send(());
            }
            Ok(Event::Shutdown) => {
                status.set_service_status(ServiceStatus {
                    current_state: ServiceState::StopPending,
                    controls_accepted: ServiceControlAccept::empty(),
                    wait_hint: Duration::from_secs(15),
                    ..running.clone()
                })?;
                log("Arrêt du PC : extinction des écrans.");
                perform(Action::Off, "shutdown");
                break;
            }
            Ok(Event::Stop) | Err(_) => {
                log("Service arrêté.");
                break;
            }
        }
    }

    status.set_service_status(ServiceStatus {
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        ..running
    })?;
    Ok(())
}

/// Écrans + Home Assistant, en parallèle.
fn perform(action: Action, source: &'static str) {
    let t0 = Instant::now();
    let cfg = Config::load();
    let ha_cfg = cfg.home_assistant.clone();
    let (per_try, attempts, interval) = match action {
        // Au boot le réseau peut mettre du temps à arriver : essais configurables.
        Action::On => (
            Duration::from_secs(3),
            cfg.options.webhook_attempts,
            Duration::from_secs(cfg.options.webhook_retry_interval_s),
        ),
        // À l'arrêt / en veille, on ne doit pas retarder Windows : 1 ou 2 essais rapides.
        Action::Off if source == "suspend" => (Duration::from_millis(1500), 1, Duration::ZERO),
        Action::Off => (Duration::from_secs(3), 2, Duration::from_millis(500)),
    };
    let ha = std::thread::spawn(move || crate::ha::send(&ha_cfg, action, source, per_try, attempts, interval));

    let timeout = match action {
        Action::On => Duration::from_secs(cfg.options.wait_monitors_s + 10),
        Action::Off if source == "suspend" => Duration::from_millis(1700),
        Action::Off => Duration::from_secs(10),
    };
    let args = format!("--helper {}", action.as_str());
    match spawn_in_console_session(&args, timeout) {
        Ok(Some(code)) => log(&format!("Écrans {} : code {code} en {} ms", action.as_str(), t0.elapsed().as_millis())),
        Ok(None) => log("Écrans : délai dépassé pour l'assistant."),
        Err(e) => {
            log(&format!("Lancement dans la session console impossible ({e}), essai direct."));
            let f = crate::ddc::run_action(&cfg, action, action == Action::On, true);
            log(&format!("Écrans {} (direct) : {f} échec(s)", action.as_str()));
        }
    }
    if source != "suspend" {
        let _ = ha.join();
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn enable_privilege(token: HANDLE, name: PCWSTR) -> windows::core::Result<()> {
    unsafe {
        let mut luid = LUID::default();
        LookupPrivilegeValueW(PCWSTR::null(), name, &mut luid)?;
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None)
    }
}

/// Lance `exe <args>` en SYSTEM dans la session console active et attend sa fin.
/// Retourne `Ok(None)` si le délai est dépassé.
fn spawn_in_console_session(args: &str, timeout: Duration) -> windows::core::Result<Option<u32>> {
    // La session console peut ne pas encore exister au tout début du boot.
    let deadline = Instant::now() + Duration::from_secs(20);
    let session = loop {
        let s = unsafe { WTSGetActiveConsoleSessionId() };
        if s != u32::MAX || Instant::now() >= deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if session == u32::MAX {
        return Err(windows::core::Error::new(windows::core::HRESULT(-1), "aucune session console"));
    }

    let exe = std::env::current_exe().unwrap_or_default();
    let exe_s = exe.to_string_lossy().to_string();
    let exe_w = wide(&exe_s);
    let mut cmd = wide(&format!("\"{exe_s}\" {args}"));
    let mut desktop = wide("winsta0\\default");

    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut tok)?;
        let _ = enable_privilege(tok, SE_TCB_NAME);
        let mut dup = HANDLE::default();
        let r = DuplicateTokenEx(tok, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut dup);
        let _ = CloseHandle(tok);
        r?;

        let result = (|| {
            SetTokenInformation(dup, TokenSessionId, &session as *const u32 as *const _, 4)?;
            let si = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop.as_mut_ptr()),
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            CreateProcessAsUserW(
                Some(dup),
                PCWSTR(exe_w.as_ptr()),
                Some(PWSTR(cmd.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            )?;
            let waited = WaitForSingleObject(pi.hProcess, timeout.as_millis() as u32);
            let code = if waited == WAIT_OBJECT_0 {
                let mut c = 0u32;
                let _ = GetExitCodeProcess(pi.hProcess, &mut c);
                Some(c)
            } else {
                None
            };
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
            Ok(code)
        })();
        let _ = CloseHandle(dup);
        result
    }
}

// ---------------------------------------------------------------------------
// Installation / désinstallation (nécessite les droits administrateur)
// ---------------------------------------------------------------------------

pub fn install_dir() -> std::path::PathBuf {
    let base = std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files"));
    base.join(crate::config::APP_DIR_NAME)
}

fn stop_and_wait(service: &windows_service::service::Service) {
    if let Ok(s) = service.query_status() {
        if s.current_state != ServiceState::Stopped {
            let _ = service.stop();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                match service.query_status() {
                    Ok(s) if s.current_state == ServiceState::Stopped => break,
                    _ => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        }
    }
}

pub fn install() -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
        .map_err(|e| format!("Gestionnaire de services : {e}"))?;
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::START | ServiceAccess::CHANGE_CONFIG;
    let existing = manager.open_service(SERVICE_NAME, access).ok();
    if let Some(s) = &existing {
        stop_and_wait(s);
    }

    // Copie de l'exe dans Program Files (dossier non modifiable par un utilisateur standard).
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join("ultimate-power-sync.exe");
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let same = std::fs::canonicalize(&current).ok() == std::fs::canonicalize(&target).ok();
    if !same {
        std::fs::copy(&current, &target).map_err(|e| format!("Copie vers {} : {e}", target.display()))?;
    }

    // Dossier de config modifiable par les utilisateurs (l'interface n'est pas élevée).
    let data = crate::config::data_dir();
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let _ = std::process::Command::new("icacls")
        .arg(&data)
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)M", "/T", "/Q"])
        .output();

    let info = ServiceInfo {
        name: SERVICE_NAME.into(),
        display_name: DISPLAY_NAME.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: target.clone(),
        launch_arguments: vec!["--service".into()],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let service = match existing {
        Some(s) => {
            s.change_config(&info).map_err(|e| e.to_string())?;
            s
        }
        None => manager.create_service(&info, access).map_err(|e| format!("Création du service : {e}"))?,
    };
    let _ = service.set_description(DESCRIPTION);
    let _ = service.set_delayed_auto_start(false);
    let _ = service.set_preshutdown_timeout(Duration::from_secs(20));
    service.start(&[ARG_NO_BOOT]).map_err(|e| format!("Démarrage du service : {e}"))?;
    log(&format!("Service installé ({}).", target.display()));
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| e.to_string())?;
    let service = manager
        .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)
        .map_err(|e| format!("Service introuvable : {e}"))?;
    stop_and_wait(&service);
    service.delete().map_err(|e| e.to_string())?;
    log("Service désinstallé.");
    Ok(())
}

/// État du service pour l'interface (ne nécessite pas d'élévation).
pub fn status_text() -> String {
    let Ok(manager) = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT) else {
        return "inconnu".into();
    };
    match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
        Err(_) => "non installé".into(),
        Ok(s) => match s.query_status().map(|s| s.current_state) {
            Ok(ServiceState::Running) => "installé, en cours d'exécution".into(),
            Ok(ServiceState::Stopped) => "installé, arrêté".into(),
            Ok(other) => format!("installé ({other:?})"),
            Err(e) => format!("erreur : {e}"),
        },
    }
}

pub fn is_installed() -> bool {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|m| m.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS))
        .is_ok()
}
