//! Pilotage DDC/CI direct via `dxva2.dll` (VCP 0xD6 = alimentation).
//!
//! Contrairement à ControlMyMonitor, on ne lit jamais les « capabilities » de
//! l'écran (opération qui prend plusieurs secondes) : on envoie directement la
//! commande, et tous les écrans sont pilotés en parallèle (un thread chacun).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DestroyPhysicalMonitors, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    SetVCPFeature,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors,
    GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::{EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY};
use windows::core::{BOOL, PCWSTR};

use crate::config::{Action, Config};
use crate::log::log;

const VCP_POWER: u8 = 0xD6;

/// Écran physique détecté, avec son handle DDC/CI.
pub struct DetectedMonitor {
    pub id: String,
    pub name: String,
    /// Position et taille dans le bureau Windows (pixels physiques).
    pub rect: [i32; 4],
    pub primary: bool,
    handle: usize, // HANDLE n'est pas Send : on le stocke en entier.
}

/// Ensemble des écrans détectés. Les handles sont libérés au Drop.
pub struct MonitorSet {
    pub monitors: Vec<DetectedMonitor>,
    raw: Vec<Vec<PHYSICAL_MONITOR>>,
}

impl Drop for MonitorSet {
    fn drop(&mut self) {
        for arr in &self.raw {
            unsafe {
                let _ = DestroyPhysicalMonitors(arr);
            }
        }
    }
}

fn wstr(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// `\\?\DISPLAY#DEL4123#5&2a1b&0&UID4352#{guid}` -> `DISPLAY\DEL4123\5&2a1b&0&UID4352`
fn id_from_interface_path(path: &str) -> String {
    let p = path.trim_start_matches(r"\\?\");
    let p = match p.rfind("#{") {
        Some(i) => &p[..i],
        None => p,
    };
    p.replace('#', "\\").to_uppercase()
}

/// Noms « commerciaux » des écrans (issus de l'EDID) indexés par chemin d'interface.
fn friendly_names() -> HashMap<String, String> {
    let mut map = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return map;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return map;
        }
        paths.truncate(np as usize);
        for p in &paths {
            let mut tn = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tn.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tn.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tn.header.adapterId = p.targetInfo.adapterId;
            tn.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tn.header) == 0 {
                let path = id_from_interface_path(&wstr(&tn.monitorDevicePath));
                let name = wstr(&tn.monitorFriendlyDeviceName);
                if !name.is_empty() {
                    map.insert(path, name);
                }
            }
        }
    }
    map
}

unsafe extern "system" fn enum_proc(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let v = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    v.push(h);
    BOOL(1)
}

/// Énumère les écrans connectés et ouvre leurs handles DDC/CI.
pub fn enumerate() -> MonitorSet {
    let names = friendly_names();
    let mut hmons: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(&mut hmons as *mut _ as isize));
    }

    let mut set = MonitorSet { monitors: Vec::new(), raw: Vec::new() };
    let mut seen: HashMap<String, usize> = HashMap::new();

    for hmon in hmons {
        unsafe {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(hmon, &mut info as *mut _ as *mut MONITORINFO).as_bool() {
                continue;
            }
            let device = info.szDevice; // ex. \\.\DISPLAY1
            let rc = info.monitorInfo.rcMonitor;
            let rect = [rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top];
            let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;

            // Écrans (enfants) actifs rattachés à cette sortie, dans l'ordre.
            let mut children: Vec<(String, String)> = Vec::new();
            let mut i = 0;
            loop {
                let mut dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
                if !EnumDisplayDevicesW(PCWSTR(device.as_ptr()), i, &mut dd, EDD_GET_DEVICE_INTERFACE_NAME).as_bool() {
                    break;
                }
                i += 1;
                if dd.StateFlags & DISPLAY_DEVICE_ACTIVE == DISPLAY_DEVICE_ACTIVE {
                    children.push((wstr(&dd.DeviceID), wstr(&dd.DeviceString)));
                }
            }

            let mut count = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
                continue;
            }
            let mut arr = vec![PHYSICAL_MONITOR::default(); count as usize];
            if GetPhysicalMonitorsFromHMONITOR(hmon, &mut arr).is_err() {
                continue;
            }

            for (idx, pm) in arr.iter().enumerate() {
                // PHYSICAL_MONITOR est « packed » : copie des champs avant usage.
                let desc = pm.szPhysicalMonitorDescription;
                let hphys = pm.hPhysicalMonitor;
                let (iface, devstring) = children.get(idx).cloned().unwrap_or_default();
                let mut id = if iface.is_empty() {
                    format!("{}#{}", wstr(&device), idx)
                } else {
                    id_from_interface_path(&iface)
                };
                // Garantit l'unicité (cas improbable de doublon).
                let n = seen.entry(id.clone()).or_insert(0);
                *n += 1;
                if *n > 1 {
                    id = format!("{id}#{n}");
                }
                let name = names
                    .get(&id)
                    .cloned()
                    .or_else(|| Some(wstr(&desc)).filter(|s| !s.is_empty()))
                    .or_else(|| Some(devstring).filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| "Écran".into());
                set.monitors.push(DetectedMonitor { id, name, rect, primary, handle: hphys.0 as usize });
            }
            set.raw.push(arr);
        }
    }
    set
}

/// Séquence de valeurs VCP 0xD6 à envoyer pour un écran donné.
fn sequence(mc: &crate::config::MonitorConfig, action: Action) -> Vec<u32> {
    match action {
        Action::On => vec![mc.on_value],
        Action::Off => mc.off_mode.values().to_vec(),
    }
}

fn send(handle: usize, values: &[u32], delay: Duration) -> Result<(), String> {
    let h = HANDLE(handle as *mut _);
    for (i, &v) in values.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(delay);
        }
        let mut ok = false;
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(60));
            }
            if unsafe { SetVCPFeature(h, VCP_POWER, v) } != 0 {
                ok = true;
                break;
            }
        }
        if !ok {
            return Err(format!("échec de l'envoi de la valeur {v}"));
        }
    }
    Ok(())
}

/// Envoie la commande à tous les écrans ciblés, en parallèle.
/// `targets` : (index dans `set.monitors`, séquence de valeurs).
fn apply_targets(set: &MonitorSet, targets: &[(usize, Vec<u32>)], delay: Duration) -> usize {
    let failures = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for (idx, values) in targets {
            let m = &set.monitors[*idx];
            let failures = &failures;
            s.spawn(move || {
                let t0 = Instant::now();
                match send(m.handle, values, delay) {
                    Ok(()) => log(&format!("{} : {} OK ({} ms) {:?}", m.name, action_word(values), t0.elapsed().as_millis(), values)),
                    Err(e) => {
                        failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        log(&format!("{} : {e}", m.name));
                    }
                }
            });
        }
    });
    failures.into_inner()
}

/// Exécute une action sur les écrans configurés.
/// `wait` : attend (jusqu'à `wait_monitors_s`) que tous les écrans ciblés soient détectés.
/// `only_flag` : si vrai, ne cible que les écrans cochés pour le démarrage / l'arrêt.
/// Retourne le nombre d'échecs (écrans manquants inclus).
pub fn run_action(cfg: &Config, action: Action, wait: bool, only_flag: bool) -> usize {
    let wanted: Vec<&crate::config::MonitorConfig> = cfg
        .monitors
        .iter()
        .filter(|m| {
            !only_flag
                || match action {
                    Action::On => m.on_boot,
                    Action::Off => m.on_shutdown,
                }
        })
        .collect();
    if wanted.is_empty() {
        log("Aucun écran configuré pour cette action.");
        return 0;
    }

    let deadline = Instant::now() + Duration::from_secs(if wait { cfg.options.wait_monitors_s } else { 0 });
    let delay = Duration::from_millis(cfg.options.command_delay_ms);
    let mut remaining: Vec<&crate::config::MonitorConfig> = wanted;
    let mut failures = 0;

    let t_detect = Instant::now();
    let mut first = true;
    loop {
        let set = enumerate();
        if first {
            log(&format!("{} écran(s) détecté(s) en {} ms", set.monitors.len(), t_detect.elapsed().as_millis()));
            first = false;
        }
        let mut targets = Vec::new();
        let mut still_missing = Vec::new();
        for mc in remaining {
            match set.monitors.iter().position(|m| m.id.eq_ignore_ascii_case(&mc.id)) {
                Some(i) => targets.push((i, sequence(mc, action))),
                None => still_missing.push(mc),
            }
        }
        if !targets.is_empty() {
            failures += apply_targets(&set, &targets, delay);
        }
        remaining = still_missing;
        if remaining.is_empty() || Instant::now() >= deadline {
            break;
        }
        drop(set);
        std::thread::sleep(Duration::from_millis(250));
    }

    for mc in &remaining {
        log(&format!("{} : non détecté, ignoré", mc.name));
    }
    failures + remaining.len()
}

/// Test d'un seul écran (bouton de l'interface).
pub fn test_single(cfg_monitor: &crate::config::MonitorConfig, action: Action, delay_ms: u64) -> Result<(), String> {
    let set = enumerate();
    let m = set
        .monitors
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(&cfg_monitor.id))
        .ok_or("écran non détecté")?;
    send(m.handle, &sequence(cfg_monitor, action), Duration::from_millis(delay_ms))
}

fn action_word(values: &[u32]) -> &'static str {
    if values.first() == Some(&1) { "on" } else { "off" }
}

/// Liste (id, nom) des écrans présents.
pub fn list() -> Vec<(String, String)> {
    enumerate().monitors.iter().map(|m| (m.id.clone(), m.name.clone())).collect()
}

/// Écran présent, pour l'interface.
#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub rect: [i32; 4],
    pub primary: bool,
}

pub fn list_info() -> Vec<MonitorInfo> {
    enumerate()
        .monitors
        .iter()
        .map(|m| MonitorInfo { id: m.id.clone(), name: m.name.clone(), rect: m.rect, primary: m.primary })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerState {
    On,
    Standby,
    Off,
}

/// Lit l'état d'alimentation (VCP 0xD6) de chaque écran présent, en parallèle.
/// Un écran qui ne répond pas est absent du résultat.
pub fn read_power_states() -> HashMap<String, PowerState> {
    let set = enumerate();
    let out = std::sync::Mutex::new(HashMap::new());
    std::thread::scope(|s| {
        for m in &set.monitors {
            let out = &out;
            s.spawn(move || {
                let (mut cur, mut max) = (0u32, 0u32);
                let ok = unsafe { GetVCPFeatureAndVCPFeatureReply(HANDLE(m.handle as *mut _), VCP_POWER, None, &mut cur, Some(&mut max)) } != 0;
                if ok {
                    let st = match cur {
                        1 => PowerState::On,
                        2 | 3 | 4 => PowerState::Standby,
                        _ => PowerState::Off,
                    };
                    out.lock().unwrap().insert(m.id.clone(), st);
                }
            });
        }
    });
    out.into_inner().unwrap()
}
