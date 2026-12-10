//! Utilitaires système : élévation UAC, démarrage rapide de Windows.

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{PCWSTR, w};

const POWER_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Relance l'exe avec `args` en administrateur (fenêtre UAC) et attend la fin.
/// Retourne le code de sortie.
pub fn run_elevated(args: &str) -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = wide(&exe.to_string_lossy());
    let params = wide(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| format!("Élévation refusée ou impossible : {e}"))?;
        if info.hProcess.is_invalid() {
            return Err("processus introuvable".into());
        }
        let mut code = 1u32;
        if WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// `Some(true)` si le démarrage rapide (HiberbootEnabled) est actif.
pub fn fast_startup_enabled() -> Option<bool> {
    let key = wide(POWER_KEY);
    let mut value = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            w!("HiberbootEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if r.is_ok() { Some(value != 0) } else { None }
}

/// Désactive le démarrage rapide (doit être exécuté en administrateur).
pub fn disable_fast_startup() -> Result<(), String> {
    let out = std::process::Command::new("reg")
        .args(["add", &format!(r"HKLM\{POWER_KEY}"), "/v", "HiberbootEnabled", "/t", "REG_DWORD", "/d", "0", "/f"])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).to_string())
    }
}
