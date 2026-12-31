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

const APP_BYTES: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/payload/ClipLocal.exe"));

fn main() {
    let uninstall = std::env::args().any(|a| a.eq_ignore_ascii_case("/uninstall"));
    let silent = std::env::args().any(|a| a.eq_ignore_ascii_case("/S") || a.eq_ignore_ascii_case("/silent"));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if uninstall {
            if silent || confirm("¿Desinstalar ClipLocal de este equipo?") {
                if let Err(e) = do_uninstall() {
                    if !silent {
                        message(&format!("No se pudo desinstalar: {e}"));
                    }
                } else if !silent {
                    message("ClipLocal se desinstaló.");
                }
            }
        } else if silent
            || confirm(
                "Se instalará ClipLocal en este equipo.\n\n\
                 La app queda en el usuario actual, sin cuenta y sin conexión a internet.\n\n\
                 ¿Continuar?",
            )
        {
            match do_install() {
                Ok(path) => {
                    if !silent {
                        message(&format!(
                            "ClipLocal quedó instalado.\n\n{}\n\nLos clips se guardan en:\n{}",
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
    local.join("Programs").join("ClipLocal")
}

fn data_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    local.join("ClipLocal")
}

fn do_install() -> Result<PathBuf, String> {
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data_dir().join("Clips")).map_err(|e| e.to_string())?;
    let exe = dir.join("ClipLocal.exe");
    std::fs::write(&exe, APP_BYTES).map_err(|e| e.to_string())?;
    let setup_src = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup_dst = dir.join("ClipLocal-Setup.exe");
    if setup_src != setup_dst {
        std::fs::copy(&setup_src, &setup_dst).map_err(|e| e.to_string())?;
    }
    let start = start_menu();
    let desk = desktop();
    let _ = std::fs::create_dir_all(&start);
    let _ = std::fs::create_dir_all(&desk);
    create_shortcut(&start.join("ClipLocal.lnk"), &exe, "ClipLocal")?;
    create_shortcut(&desk.join("ClipLocal.lnk"), &exe, "ClipLocal")?;
    write_uninstall_key(&setup_dst)?;
    let _ = std::process::Command::new(&exe).spawn();
    Ok(exe)
}

fn do_uninstall() -> Result<(), String> {
    let exe = install_dir().join("ClipLocal.exe");
    let _ = std::process::Command::new("taskkill")
        .args(["/IM", "ClipLocal.exe", "/F"])
        .status();
    let _ = std::fs::remove_file(start_menu().join("ClipLocal.lnk"));
    let _ = std::fs::remove_file(desktop().join("ClipLocal.lnk"));
    let _ = std::fs::remove_file(&exe);
    let _ = std::fs::remove_file(install_dir().join("ClipLocal-Setup.exe"));
    let _ = std::fs::remove_dir(install_dir());
    delete_uninstall_key();
    Ok(())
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
        let file: IPersistFile = shell.cast().map_err(|e| e.message().to_string())?;
        let wide: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();
        file.Save(PCWSTR(wide.as_ptr()), true)
            .map_err(|e| e.message().to_string())?;
        Ok(())
    }
}

fn write_uninstall_key(setup: &Path) -> Result<(), String> {
    unsafe {
        let mut key = Default::default();
        let created = RegCreateKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ClipLocal"),
            &mut key,
        );
        if created.is_err() {
            return Err(format!("No se pudo registrar el desinstalador ({})", created.0));
        }
        set_sz(key, w!("DisplayName"), "ClipLocal")?;
        set_sz(key, w!("Publisher"), "ClipLocal")?;
        set_sz(key, w!("DisplayVersion"), "1.0.0")?;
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
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ClipLocal"),
        );
    }
}

fn confirm(text: &str) -> bool {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("ClipLocal"),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn message(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("ClipLocal"), MB_OK | MB_ICONINFORMATION);
    }
}

#[allow(dead_code)]
fn _keep() {
    let _ = KEY_WRITE;
}
