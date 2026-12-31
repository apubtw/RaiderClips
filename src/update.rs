use crate::http;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Mutex;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "apubtw/RaiderClips";

static PENDING_URL: Mutex<Option<String>> = Mutex::new(None);

pub fn check() -> Value {
    match check_inner() {
        Ok(value) => value,
        Err(message) => serde_json::json!({
            "status": "error",
            "local": VERSION,
            "message": message,
            "can_install": false,
        }),
    }
}

pub fn install() -> Result<(), String> {
    let url = PENDING_URL
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "No hay una actualización lista para instalar.".to_string())?;
    let (status, bytes) = http::get(&url, "application/octet-stream")?;
    if status != 200 || bytes.len() < 64 {
        return Err("No se pudo descargar la actualización.".into());
    }
    let dir = crate::config::data_dir().join("update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let setup = url.to_ascii_lowercase().contains("setup");
    let downloaded = dir.join(if setup { "RaiderClips-Setup.exe" } else { "RaiderClips.exe" });
    std::fs::write(&downloaded, bytes).map_err(|e| e.to_string())?;
    apply(&downloaded, setup)
}

fn check_inner() -> Result<Value, String> {
    *PENDING_URL.lock().unwrap() = None;
    let release = latest_release()?;
    let repo_version = repo_version().ok();
    let remote = release
        .as_ref()
        .map(|item| item.version.clone())
        .or(repo_version.clone())
        .unwrap_or_else(|| VERSION.to_string());
    if !newer(&remote, VERSION) {
        return Ok(serde_json::json!({
            "status": "current",
            "local": VERSION,
            "remote": remote,
            "message": "RaiderClips está al día.",
            "can_install": false,
        }));
    }
    if let Some(release) = release.filter(|item| item.download.is_some()) {
        *PENDING_URL.lock().unwrap() = release.download.clone();
        return Ok(serde_json::json!({
            "status": "available",
            "local": VERSION,
            "remote": release.version,
            "message": format!("Hay una versión nueva: {}.", release.version),
            "can_install": true,
        }));
    }
    Ok(serde_json::json!({
        "status": "repo_ahead",
        "local": VERSION,
        "remote": remote,
        "message": format!("El repo tiene la versión {remote}, pero todavía no hay un instalador publicado."),
        "can_install": false,
    }))
}

struct Release {
    version: String,
    download: Option<String>,
}

fn latest_release() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let (status, body) = http::get(&url, "application/vnd.github+json")?;
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err("No se pudo consultar el repo.".into());
    }
    let value: Value = serde_json::from_slice(&body).map_err(|_| "La respuesta del repo no es válida.".to_string())?;
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    if tag.is_empty() {
        return Ok(None);
    }
    let download = value.get("assets").and_then(Value::as_array).and_then(|assets| {
        let named = |want: &str| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name").and_then(Value::as_str)?;
                if name.eq_ignore_ascii_case(want) {
                    asset.get("browser_download_url").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                }
            })
        };
        named("RaiderClips.exe").or_else(|| named("RaiderClips-Setup.exe"))
    });
    Ok(Some(Release { version: tag, download }))
}

fn repo_version() -> Result<String, String> {
    let url = format!("https://raw.githubusercontent.com/{REPO}/master/Cargo.toml");
    let (status, body) = http::get(&url, "text/plain")?;
    if status != 200 {
        return Err("No se pudo leer la versión del repo.".into());
    }
    let text = String::from_utf8(body).map_err(|_| "La versión del repo no es válida.".to_string())?;
    package_version(&text).ok_or_else(|| "No se encontró la versión en el repo.".to_string())
}

fn package_version(text: &str) -> Option<String> {
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package {
            if let Some(value) = line.strip_prefix("version") {
                let value = value.trim().trim_start_matches('=').trim().trim_matches('"');
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn newer(remote: &str, local: &str) -> bool {
    parse_version(remote) > parse_version(local)
}

fn parse_version(text: &str) -> (u32, u32, u32) {
    let mut parts = text.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn apply(downloaded: &PathBuf, setup: bool) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = crate::config::data_dir().join("apply-update.ps1");
    let pid = std::process::id();
    let body = if setup {
        format!(
            "$pidToWait = {pid}\r\n\
             while (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue) {{ Start-Sleep -Seconds 1 }}\r\n\
             Start-Process -FilePath '{}' -ArgumentList '/S' -Wait\r\n\
             Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force\r\n",
            downloaded.display()
        )
    } else {
        format!(
            "$pidToWait = {pid}\r\n\
             while (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue) {{ Start-Sleep -Seconds 1 }}\r\n\
             Copy-Item -LiteralPath '{}' -Destination '{}' -Force\r\n\
             Start-Process -FilePath '{}'\r\n\
             Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force\r\n",
            downloaded.display(),
            current.display(),
            current.display()
        )
    };
    std::fs::write(&script, body).map_err(|e| e.to_string())?;
    std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
            &script.to_string_lossy(),
        ])
        .spawn()
        .map_err(|e| e.to_string())?;
    std::process::exit(0);
}
