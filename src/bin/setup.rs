#![windows_subsystem = "windows"]

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyW,
    RegDeleteKeyW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, w};

const APP_BYTES: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/payload/RaiderClips.exe"));

fn main() {
    let uninstall = std::env::args().any(|a| a.eq_ignore_ascii_case("/uninstall"));
    let silent = std::env::args().any(|a| a.eq_ignore_ascii_case("/S") || a.eq_ignore_ascii_case("/silent"));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if uninstall {
            if silent || confirm("¿Desinstalar RaiderClips de este equipo?") {
                if let Err(e) = do_uninstall() {
                    if !silent {
                        message(&format!("No se pudo desinstalar: {e}"));
                    }
                } else if !silent {
                    message("RaiderClips se desinstaló.");
                }
            }
        } else if silent
            || confirm(
                "Se instalará RaiderClips en este equipo.\n\n\
                 La app queda en el usuario actual, sin cuenta. Las actualizaciones se buscan a mano.\n\n\
                 ¿Continuar?",
            )
        {
            match do_install() {
                Ok(path) => {
                    if !silent {
                        message(&format!(
                            "RaiderClips quedó instalado.\n\n{}\n\nLos clips se guardan en:\n{}",
                            path.display(),
                            data_dir().join("Clips").display()
                        ));
                    }
                }
                Err(e) => {
                    if !silent {
                        message(&format!("No se pudo instalar: {e}"));
                    }
                }
            }
        }
    }
}

fn install_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    local.join("Programs").join("RaiderClips")
}

fn data_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = local.join("RaiderClips");
    let legacy = local.join("ClipLocal");
    if !dir.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &dir);
    }
    dir
}

fn do_install() -> Result<PathBuf, String> {
    remove_legacy_install();
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data_dir().join("Clips")).map_err(|e| e.to_string())?;
    let exe = dir.join("RaiderClips.exe");
    std::fs::write(&exe, APP_BYTES).map_err(|e| e.to_string())?;
    let setup_src = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup_dst = dir.join("RaiderClips-Setup.exe");
    if setup_src != setup_dst {
        std::fs::copy(&setup_src, &setup_dst).map_err(|e| e.to_string())?;
    }
    let start = start_menu();
    let desk = desktop();
    let _ = std::fs::create_dir_all(&start);
    let _ = std::fs::create_dir_all(&desk);
    create_shortcut(&start.join("RaiderClips.lnk"), &exe, "RaiderClips")?;
    create_shortcut(&desk.join("RaiderClips.lnk"), &exe, "RaiderClips")?;
    write_uninstall_key(&setup_dst, &exe)?;
    let _ = std::process::Command::new(&exe).spawn();
    Ok(exe)
}

fn do_uninstall() -> Result<(), String> {
    stop_app("RaiderClips.exe");
    let exe = install_dir().join("RaiderClips.exe");
    let _ = std::fs::remove_file(start_menu().join("RaiderClips.lnk"));
    let _ = std::fs::remove_file(desktop().join("RaiderClips.lnk"));
    let _ = std::fs::remove_file(&exe);
    let _ = std::fs::remove_file(install_dir().join("RaiderClips-Setup.exe"));
    let _ = std::fs::remove_dir(install_dir());
    delete_uninstall_key();
    Ok(())
}

fn remove_legacy_install() {
    stop_app("ClipLocal.exe");
    stop_app("RaiderClips.exe");
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let legacy_dir = local.join("Programs").join("ClipLocal");
    let _ = std::fs::remove_file(start_menu().join("ClipLocal.lnk"));
    let _ = std::fs::remove_file(desktop().join("ClipLocal.lnk"));
    let _ = std::fs::remove_dir_all(&legacy_dir);
    unsafe {
        let _ = RegDeleteKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ClipLocal"),
        );
    }
}

fn stop_app(name: &str) {
    let _ = std::process::Command::new("taskkill")
        .args(["/IM", name, "/F"])
        .status();
}

fn start_menu() -> PathBuf {
    known_folder("Programs").unwrap_or_else(|| {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Microsoft\\Windows\\Start Menu\\Programs")
    })
}

fn desktop() -> PathBuf {
    known_folder("Desktop").unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Desktop")
    })
}

fn known_folder(name: &str) -> Option<PathBuf> {
    let mut text = [0u16; 512];
    let mut size = (text.len() * 2) as u32;
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders");
    let value = HSTRING::from(name);
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr() as _),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let raw = String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(0)]);
    Some(PathBuf::from(expand_env(&raw)))
}

fn expand_env(value: &str) -> String {
    let mut out = value.to_string();
    for (key, val) in std::env::vars() {
        out = out.replace(&format!("%{key}%"), &val);
        out = out.replace(&format!("%{}%", key.to_ascii_uppercase()), &val);
    }
    out
}

fn create_shortcut(link: &Path, target: &Path, name: &str) -> Result<(), String> {
    unsafe {
        let shell: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message().to_string())?;
        shell
            .SetPath(&HSTRING::from(target))
            .map_err(|e| e.message().to_string())?;
        shell
            .SetWorkingDirectory(&HSTRING::from(target.parent().unwrap_or(target)))
            .map_err(|e| e.message().to_string())?;
        shell
            .SetDescription(&HSTRING::from(name))
            .map_err(|e| e.message().to_string())?;
        shell
            .SetIconLocation(&HSTRING::from(target), 0)
            .map_err(|e| e.message().to_string())?;
        let file: IPersistFile = shell.cast().map_err(|e| e.message().to_string())?;
        let wide: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();
        file.Save(PCWSTR(wide.as_ptr()), true)
            .map_err(|e| e.message().to_string())?;
        Ok(())
    }
}

fn write_uninstall_key(setup: &Path, exe: &Path) -> Result<(), String> {
    unsafe {
        let mut key = Default::default();
        let created = RegCreateKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RaiderClips"),
            &mut key,
        );
        if created.is_err() {
            return Err(format!("No se pudo registrar el desinstalador ({})", created.0));
        }
        set_sz(key, w!("DisplayName"), "RaiderClips")?;
        set_sz(key, w!("Publisher"), "RaiderClips")?;
        set_sz(key, w!("DisplayVersion"), "1.0.0")?;
        set_sz(key, w!("DisplayIcon"), &exe.display().to_string())?;
        let uninstall = format!("\"{}\" /uninstall", setup.display());
        set_sz(key, w!("UninstallString"), &uninstall)?;
        let _ = RegCloseKey(key);
        Ok(())
    }
}

fn set_sz(key: windows::Win32::System::Registry::HKEY, name: PCWSTR, value: &str) -> Result<(), String> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let status = unsafe { RegSetValueExW(key, name, Some(0), REG_SZ, Some(bytes)) };
    if status.is_err() {
        Err(format!("No se pudo escribir el registro ({})", status.0))
    } else {
        Ok(())
    }
}

fn delete_uninstall_key() {
    unsafe {
        let _ = RegDeleteKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RaiderClips"),
        );
    }
}

fn confirm(text: &str) -> bool {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("RaiderClips"),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn message(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("RaiderClips"), MB_OK | MB_ICONINFORMATION);
    }
}

#[allow(dead_code)]
fn _keep() {
    let _ = KEY_WRITE;
}
