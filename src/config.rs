use std::path::{Path, PathBuf};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, RegCloseKey, RegCreateKeyW, RegDeleteKeyValueW, RegSetValueExW,
};
use windows::core::{PCWSTR, w};

#[derive(Clone, Debug)]
pub struct Hotkey {
    pub text: String,
    pub modifiers: u32,
    pub vk: u32,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub replay_seconds: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub mic: bool,
    pub mic_volume: u32,
    pub save_key: Hotkey,
    pub record_key: Hotkey,
    pub discord_key: Hotkey,
    pub toggle_key: Hotkey,
    pub start_with_windows: bool,
    pub beep_volume: u32,
    pub output: PathBuf,
}

impl Config {
    pub fn defaults(base: &Path) -> Self {
        Self {
            replay_seconds: 60,
            fps: 60,
            bitrate_mbps: 20,
            mic: false,
            mic_volume: 100,
            save_key: parse_hotkey("Ctrl+F10").unwrap(),
            record_key: parse_hotkey("Ctrl+F9").unwrap(),
            discord_key: parse_hotkey("Ctrl+F7").unwrap(),
            toggle_key: parse_hotkey("Ctrl+F8").unwrap(),
            start_with_windows: false,
            beep_volume: 25,
            output: base.join("Clips"),
        }
    }
}

pub fn data_dir() -> PathBuf {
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

pub fn load() -> Result<Config, String> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("config.txt");
    if !path.exists() {
        let cfg = Config::defaults(&dir);
        save(&cfg)?;
        return Ok(cfg);
    }
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let cfg = parse(&text, &dir)?;
    if cfg.start_with_windows {
        set_autostart(true);
    }
    Ok(cfg)
}

pub fn save(cfg: &Config) -> Result<(), String> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let output = cfg
        .output
        .strip_prefix(&dir)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| cfg.output.display().to_string());
    let text = format!(
        "# RaiderClips\n\
         replay_seconds = {}\n\
         fps = {}\n\
         bitrate_mbps = {}\n\
         mic = {}\n\
         mic_volume = {}\n\
         save_key = {}\n\
         record_key = {}\n\
         discord_key = {}\n\
         toggle_key = {}\n\
         start_with_windows = {}\n\
         beep_volume = {}\n\
         output_folder = {}\n",
        cfg.replay_seconds,
        cfg.fps,
        cfg.bitrate_mbps,
        if cfg.mic { "on" } else { "off" },
        cfg.mic_volume,
        cfg.save_key.text,
        cfg.record_key.text,
        cfg.discord_key.text,
        cfg.toggle_key.text,
        if cfg.start_with_windows { "on" } else { "off" },
        cfg.beep_volume,
        output
    );
    std::fs::write(dir.join("config.txt"), text).map_err(|e| e.to_string())?;
    set_autostart(cfg.start_with_windows);
    Ok(())
}

fn parse(text: &str, base: &Path) -> Result<Config, String> {
    let mut cfg = Config::defaults(base);
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("Línea inválida en config.txt: {line}"))?;
        let key = key.trim();
        let value = value.trim();
        match key {
            "replay_seconds" => {
                cfg.replay_seconds = value
                    .parse()
                    .ok()
                    .filter(|n| (5..=1200).contains(n))
                    .ok_or("replay_seconds debe estar entre 5 y 1200")?
            }
            "fps" => {
                cfg.fps = value
                    .parse()
                    .ok()
                    .filter(|n| (15..=144).contains(n))
                    .ok_or("fps debe estar entre 15 y 144")?
            }
            "bitrate_mbps" => {
                cfg.bitrate_mbps = value
                    .parse()
                    .ok()
                    .filter(|n| (2..=80).contains(n))
                    .ok_or("bitrate_mbps debe estar entre 2 y 80")?
            }
            "mic" => cfg.mic = value == "on",
            "mic_volume" => {
                cfg.mic_volume = value
                    .parse()
                    .ok()
                    .filter(|n| (0..=100).contains(n))
                    .ok_or("mic_volume debe estar entre 0 y 100")?
            }
            "save_key" => cfg.save_key = parse_hotkey(value)?,
            "record_key" => cfg.record_key = parse_hotkey(value)?,
            "discord_key" => cfg.discord_key = parse_hotkey(value)?,
            "toggle_key" => cfg.toggle_key = parse_hotkey(value)?,
            "start_with_windows" => cfg.start_with_windows = value == "on",
            "beep_volume" => {
                cfg.beep_volume = value
                    .parse()
                    .ok()
                    .filter(|n| (0..=100).contains(n))
                    .ok_or("beep_volume debe estar entre 0 y 100")?
            }
            "output_folder" if !value.is_empty() => {
                let path = PathBuf::from(value);
                cfg.output = if path.is_absolute() {
                    path
                } else {
                    base.join(path)
                };
            }
            _ => {}
        }
    }
    Ok(cfg)
}

pub fn parse_hotkey(text: &str) -> Result<Hotkey, String> {
    let mut modifiers = 0u32;
    let mut vk = None;
    for part in text.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "ALT" => modifiers |= 1,
            "CTRL" => modifiers |= 2,
            "SHIFT" => modifiers |= 4,
            _ if vk.is_some() => return Err(format!("Atajo inválido: {text}")),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => {
                vk = Some(p.as_bytes()[0] as u32);
            }
            p => {
                let n = p
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<u32>().ok())
                    .filter(|n| (1..=24).contains(n))
                    .ok_or_else(|| format!("Atajo inválido: {text}"))?;
                vk = Some(0x6F + n);
            }
        }
    }
    let vk = vk.ok_or_else(|| format!("Atajo inválido: {text}"))?;
    hotkey_from(modifiers, vk)
}

pub fn hotkey_from(modifiers: u32, vk: u32) -> Result<Hotkey, String> {
    let name = match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        _ => return Err("El atajo admite letras, números y F1 a F24.".into()),
    };
    if vk < 0x70 && modifiers & 3 == 0 {
        return Err("Hace falta Ctrl o Alt para no bloquear esa tecla al escribir.".into());
    }
    let mut text = String::new();
    if modifiers & 2 != 0 {
        text.push_str("Ctrl+");
    }
    if modifiers & 1 != 0 {
        text.push_str("Alt+");
    }
    if modifiers & 4 != 0 {
        text.push_str("Shift+");
    }
    Ok(Hotkey {
        text: text + &name,
        modifiers,
        vk,
    })
}

fn set_autostart(on: bool) {
    unsafe {
        let key_path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key_path, w!("RaiderClips"));
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key_path, w!("ClipLocal"));
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let mut key = Default::default();
        if RegCreateKeyW(HKEY_CURRENT_USER, key_path, &mut key).is_err() {
            return;
        }
        let value = format!("\"{}\" --tray", exe.display());
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key_path, w!("ClipLocal"));
        let _ = RegSetValueExW(key, w!("RaiderClips"), Some(0), REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        let _ = KEY_WRITE;
        let _: PCWSTR = PCWSTR::null();
    }
}
